//! The one dispatcher. `Controller::apply` is the only place `AppState` and
//! view state change; GPUI views read it and send `AppEvent`s or call the
//! named view methods below. No GPUI types here, so it is unit-tested.

use crate::logic::{color_hex, color_rgb, menu_rows, Chip, MenuRow};
use clipdeck_core::{ClipFilter, ClipItem, ItemPage, ItemType, Settings, ViewCounts, PAGE_SIZE};
use clipdeck_daemon::events::{AppEvent, EventLoopProxy, WritePayload, WritePurpose};
use clipdeck_daemon::page_loader::PageRequest;
use clipdeck_daemon::state::{AppState, Effects};
use clipdeck_daemon::worker::WorkerCmd;
use std::sync::mpsc::{Sender, SyncSender, TrySendError};

/// Sidebar selection.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub enum View {
    #[default]
    History,
    Pinned,
    Stack,
    Board(String),
}

/// Modal dialogs (Figma frames "Dialogs").
#[derive(Debug, Clone, PartialEq)]
pub enum Dialog {
    DeleteClip { id: String, preview: String, skip_next: bool },
    RemoveFromBoard { id: String, also_delete: bool },
    DeleteBoard { id: String, name: String },
    NewBoard { name: String, then_move: Option<String> },
    RenameBoard { id: String, name: String },
    Editor { id: String, content: String },
    SavePlaintextImage { id: String },
}

/// Open card context menu.
#[derive(Debug, Clone, PartialEq)]
pub struct Menu {
    pub id: String,
    pub rows: Vec<MenuRow>,
    pub highlighted: Option<usize>,
    pub submenu: bool,
    pub sub_highlighted: Option<usize>,
    /// Window position in logical pixels.
    pub position: (f32, f32),
}

/// Requests for the GPUI layer, drained after each dispatch.
#[derive(Debug, Clone, PartialEq)]
pub enum Command {
    ShowOverlay,
    HideOverlay,
    OpenSettings,
    Quit,
    OpenUrl(String),
    /// Ask for a destination path, then write the clip's original PNG.
    SaveImage { id: String },
    /// Re-apply `showInScreenShare` to the open windows.
    WindowPrivacy,
    Redraw,
}

/// Worker channels; `None` in unit tests (pages then load synchronously).
#[derive(Default)]
pub struct Ports {
    pub events: Option<EventLoopProxy<AppEvent>>,
    pub worker: Option<Sender<WorkerCmd>>,
    pub accel: Option<Sender<String>>,
    pub pages: Option<SyncSender<PageRequest>>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct PageKey {
    query: String,
    filter: ClipFilter,
    chip: Chip,
    offset: usize,
    generation: u64,
}

pub struct Controller {
    pub app: AppState,
    ports: Ports,
    pub commands: Vec<Command>,
    pub visible: bool,
    pub privacy_prompt: bool,
    pub privacy_busy: bool,
    pub privacy_error: Option<String>,
    privacy_target: Option<bool>,
    pub query: String,
    pub chip: Chip,
    pub view: View,
    /// Global index of the selected card.
    pub selected: usize,
    /// First visible card, reported by the strip on scroll.
    anchor: usize,
    pub items: Vec<ClipItem>,
    pub page_offset: usize,
    pub total: usize,
    pub page_error: Option<String>,
    page_key: Option<PageKey>,
    page_token: u64,
    page_inflight: Option<u64>,
    pending_page: Option<PageRequest>,
    pub counts: ViewCounts,
    pub dialog: Option<Dialog>,
    pub menu: Option<Menu>,
    /// Settings window draft (None until opened).
    pub draft: Option<Settings>,
    pub notice: Option<String>,
    /// "Don't ask again this session" for delete confirmation (never saved).
    pub skip_delete_confirm: bool,
    /// Paste-stack side panel visibility.
    pub stack_panel: bool,
    /// Frame-dump staging waiting for the first page.
    pub pending_stage: Option<String>,
    /// Link-card site icons by origin (`generateLinkPreviews`).
    pub favicons: clipdeck_daemon::favicon::FaviconCache,
}

impl Controller {
    pub fn new(app: AppState, ports: Ports) -> Self {
        let privacy_prompt = !app.privacy.configured;
        let mut controller = Controller {
            app,
            ports,
            commands: vec![],
            visible: false,
            privacy_prompt,
            privacy_busy: false,
            privacy_error: None,
            privacy_target: None,
            query: String::new(),
            chip: Chip::All,
            view: View::History,
            selected: 0,
            anchor: 0,
            items: vec![],
            page_offset: 0,
            total: 0,
            page_error: None,
            page_key: None,
            page_token: 0,
            page_inflight: None,
            pending_page: None,
            counts: ViewCounts::default(),
            dialog: None,
            menu: None,
            draft: None,
            notice: None,
            skip_delete_confirm: false,
            stack_panel: false,
            pending_stage: None,
            favicons: Default::default(),
        };
        controller.refresh();
        controller
    }

    pub fn watching(&self) -> bool {
        self.app.settings().watch_enabled && self.app.privacy.configured
    }

    fn emit(&self, event: AppEvent) -> Result<(), AppEvent> {
        match &self.ports.events {
            Some(events) => events.send_event(event),
            None => Err(event),
        }
    }

    /* ===================== dispatcher ===================== */

    /// The single point of truth: every state mutation and side effect.
    pub fn apply(&mut self, event: AppEvent) {
        if let AppEvent::PageLoaded { token, page } = event {
            self.finish_page(token, page);
            return;
        }
        let effects = match event {
            AppEvent::PageLoaded { .. } => unreachable!(),
            AppEvent::Captured { item, source_app, image, transient } => {
                let mut effects = self.app.record_captured_image(item, source_app, image, transient);
                effects.capture_completed = true;
                effects
            }
            AppEvent::ConfigureEncryption { enabled } => self.configure_encryption(enabled),
            AppEvent::EncryptionPrepared { enabled, result } => {
                if self.privacy_target != Some(enabled) {
                    return;
                }
                self.privacy_target = None;
                let mut effects = Effects::none();
                match result {
                    Ok(()) => effects.restart_for_encryption = true,
                    Err(error) => {
                        self.privacy_busy = false;
                        self.privacy_error = Some(error);
                    }
                }
                effects
            }
            AppEvent::Favicon { origin, icon } => {
                self.favicons.finish(origin, icon);
                self.commands.push(Command::Redraw);
                return;
            }
            AppEvent::Written { purpose } => {
                let mut effects = Effects::none();
                if purpose == WritePurpose::StackPaste && self.app.settings().sound_paste {
                    effects.sound = Some("paste");
                }
                effects
            }
            AppEvent::Show => {
                self.show();
                Effects::none()
            }
            AppEvent::Hide => {
                self.hide();
                Effects::none()
            }
            AppEvent::Toggle => {
                if self.visible { self.hide() } else { self.show() }
                Effects::none()
            }
            AppEvent::OpenSettings => {
                if self.privacy_prompt {
                    self.show();
                } else {
                    self.open_settings();
                }
                Effects::none()
            }
            AppEvent::OpenKeyboardSettings => {
                let mut effects = Effects::none();
                effects.open_keyboard_settings = true;
                effects
            }
            AppEvent::CopyShortcutCommand => {
                let mut effects = Effects::none();
                let command = clipdeck_daemon::platform::shortcut_command();
                effects.writes.push((WritePayload::Text(command), WritePurpose::Copy));
                self.notice = Some("Paste this into the custom shortcut's Command field.".into());
                effects
            }
            AppEvent::Quit => {
                self.app.save();
                self.commands.push(Command::Quit);
                return;
            }
            AppEvent::ToggleWatch => self.app.toggle_watch(),
            AppEvent::Copy { id, purpose } => self.app.copy(&id, purpose),
            AppEvent::Activate { id, plain } => self.app.activate(&id, plain),
            AppEvent::StackPush { id } => self.app.stack_push(&id),
            AppEvent::StackPop => self.app.stack_pop(),
            AppEvent::StackClear => self.app.stack_clear(),
            AppEvent::StackUnstack { id } => self.app.stack_unstack(&id),
            AppEvent::Delete { id } => {
                self.dialog = None;
                self.app.delete(&id)
            }
            AppEvent::Pin { id, pinned } => self.app.pin(&id, pinned),
            AppEvent::NewPinboard => {
                let effects = self.app.add_pinboard();
                if let Some(board) = self.app.store.pinboards.last() {
                    self.set_view(View::Board(board.id.clone()));
                }
                effects
            }
            AppEvent::AddPinboard { name } => {
                let then_move = match self.dialog.take() {
                    Some(Dialog::NewBoard { then_move, .. }) => then_move,
                    other => {
                        self.dialog = other;
                        None
                    }
                };
                let before = self.app.store.pinboards.len();
                let mut effects = self.app.add_named_pinboard(&name);
                if self.app.store.pinboards.len() > before {
                    let board = self.app.store.pinboards.last().expect("new board").id.clone();
                    if let Some(id) = then_move {
                        effects = self.app.move_to_pinboard(&id, Some(&board));
                    }
                }
                effects
            }
            AppEvent::DeletePinboard { id } => {
                self.dialog = None;
                let effects = self.app.delete_pinboard(&id);
                if self.view == View::Board(id) {
                    self.set_view(View::History);
                }
                effects
            }
            AppEvent::RenamePinboard { id, name } => {
                self.dialog = None;
                self.app.rename_pinboard(&id, &name)
            }
            AppEvent::MoveToPinboard { id, pinboard_id } => {
                self.dialog = None;
                self.menu = None;
                self.app.move_to_pinboard(&id, pinboard_id.as_deref())
            }
            AppEvent::SaveEdit { id, content } => {
                self.dialog = None;
                self.app.save_edit(&id, &content)
            }
            AppEvent::SetShortcut { accel } => {
                let mut settings = self.app.settings().clone();
                settings.shortcut = accel;
                self.app.apply_settings(settings)
            }
            AppEvent::ToggleSetting { key } => self.app.toggle_setting(key),
            AppEvent::ApplySettings { settings } => {
                let effects = self.app.apply_settings(*settings);
                self.draft = Some(self.app.settings().clone());
                self.commands.push(Command::WindowPrivacy);
                effects
            }
        };
        self.app.save();
        self.run_effects(effects);
    }

    fn configure_encryption(&mut self, enabled: bool) -> Effects {
        if self.privacy_busy {
            return Effects::none();
        }
        self.privacy_error = None;
        let mut effects = Effects::none();
        if !enabled && !self.app.privacy.configured {
            match clipdeck_daemon::security::choose_plaintext(self.app.profile_path()) {
                Ok(config) => {
                    self.app.privacy = config;
                    self.privacy_prompt = false;
                    effects.watching = Some(self.app.settings().watch_enabled);
                }
                Err(error) => self.privacy_error = Some(error),
            }
        } else if !(enabled == self.app.privacy.encrypted && self.app.privacy.configured) {
            self.privacy_busy = true;
            self.privacy_target = Some(enabled);
            effects.configure_encryption = Some(enabled);
        }
        effects
    }

    /// Executes one Effects bundle: the only place side effects happen.
    fn run_effects(&mut self, fx: Effects) {
        let worker_tx = self.ports.worker.clone();
        let worker = |cmd: WorkerCmd| {
            if let Some(tx) = &worker_tx {
                tx.send(cmd).ok();
            }
        };
        if fx.capture_completed {
            worker(WorkerCmd::CaptureHandled);
        }
        if let Some(watching) = fx.watching {
            worker(WorkerCmd::SetWatching(watching && self.app.privacy.configured));
        }
        if let Some(accel) = fx.shortcut {
            if let Some(tx) = &self.ports.accel {
                tx.send(accel).ok();
            }
        }
        if let Some(enabled) = fx.configure_encryption {
            match &self.ports.events {
                Some(events) => clipdeck_daemon::security::prepare_change(
                    self.app.profile_path().to_path_buf(), enabled, events.clone()),
                None => {
                    self.privacy_busy = false;
                    self.privacy_target = None;
                    self.privacy_error = Some("Encryption setup requires the running application".into());
                }
            }
        }
        if fx.restart_for_encryption {
            self.app.save();
            match clipdeck_daemon::security::restart(self.app.profile_path()) {
                Ok(()) => self.commands.push(Command::Quit),
                Err(error) => {
                    self.privacy_busy = false;
                    self.privacy_error = Some(format!("Could not restart ClipDeck: {error}"));
                }
            }
        }
        if fx.open_keyboard_settings {
            self.notice = match clipdeck_daemon::platform::open_keyboard_settings() {
                Ok(()) => {
                    self.hide();
                    None
                }
                Err(error) => Some(format!("Could not open keyboard settings: {error}")),
            };
        }
        for (payload, purpose) in fx.writes {
            worker(WorkerCmd::Write { payload, purpose });
        }
        for (event, content) in fx.hooks {
            self.app.run_hooks_for(event, &content);
        }
        if let Some(kind) = fx.sound {
            clipdeck_daemon::sounds::play(kind);
        }
        if fx.hidden {
            self.hide();
        }
        self.refresh();
        self.commands.push(Command::Redraw);
    }

    /// While Settings records a shortcut, the global grab is released so the
    /// recorder sees every combination (an X11 grab would swallow the current
    /// one). Releasing sends an empty accelerator, which registers nothing;
    /// restoring re-registers the saved shortcut.
    pub fn suspend_shortcut(&mut self, suspended: bool) {
        if let Some(tx) = &self.ports.accel {
            let accel = if suspended { String::new() } else { self.app.settings().shortcut.clone() };
            tx.send(accel).ok();
        }
    }

    /* ===================== windows ===================== */

    pub fn show(&mut self) {
        if !self.visible {
            // Taken before the overlay has focus: the app the user pastes into.
            self.app.set_paste_target(clipdeck_daemon::desktop::frontmost_app());
            // §13.2: the active chip resets when the overlay is shown.
            self.chip = Chip::All;
            self.menu = None;
        }
        self.visible = true;
        self.commands.push(Command::ShowOverlay);
        self.refresh();
    }

    pub fn hide(&mut self) {
        if !self.visible {
            return;
        }
        self.visible = false;
        self.menu = None;
        self.dialog = None;
        self.commands.push(Command::HideOverlay);
        self.refresh();
    }

    pub fn open_settings(&mut self) {
        if self.draft.is_none() {
            self.draft = Some(self.app.settings().clone());
        }
        self.commands.push(Command::OpenSettings);
    }

    /// Back keeps the draft and returns to the overlay.
    pub fn settings_back(&mut self) {
        self.show();
    }

    pub fn settings_revert(&mut self) {
        self.draft = Some(self.app.settings().clone());
    }

    pub fn draft_dirty(&self) -> bool {
        self.draft.as_ref().is_some_and(|draft| draft != self.app.settings())
    }

    pub fn settings_save(&mut self) {
        if let Some(draft) = self.draft.clone() {
            self.apply(AppEvent::ApplySettings { settings: Box::new(draft) });
        }
    }

    /* ===================== view state ===================== */

    pub fn set_view(&mut self, view: View) {
        if self.view != view {
            self.view = view;
            self.reset_position();
        }
    }

    pub fn set_chip(&mut self, chip: Chip) {
        if self.chip != chip {
            self.chip = chip;
            self.reset_position();
        }
    }

    pub fn set_query(&mut self, query: String) {
        if self.query != query {
            self.query = query;
            self.reset_position();
        }
    }

    pub fn clear_search(&mut self) {
        self.chip = Chip::All;
        self.set_query(String::new());
        self.reset_position();
    }

    fn reset_position(&mut self) {
        self.selected = 0;
        self.anchor = 0;
        self.menu = None;
        self.refresh();
    }

    /// The strip reports its first visible card after scrolling.
    pub fn set_anchor(&mut self, first_visible: usize) {
        if self.anchor != first_visible {
            self.anchor = first_visible;
            self.refresh();
        }
    }

    pub fn select(&mut self, index: usize) {
        if self.total == 0 {
            return;
        }
        self.selected = index.min(self.total - 1);
        let page_start = self.page_offset;
        let page_end = self.page_offset + self.items.len();
        if self.selected < page_start || self.selected >= page_end {
            self.anchor = self.selected;
            self.refresh();
        }
    }

    pub fn select_prev(&mut self) {
        self.select(self.selected.saturating_sub(1));
    }

    pub fn select_next(&mut self) {
        self.select(self.selected + 1);
    }

    pub fn item_at(&self, index: usize) -> Option<&ClipItem> {
        self.items.get(index.checked_sub(self.page_offset)?)
    }

    pub fn selected_item(&self) -> Option<&ClipItem> {
        self.item_at(self.selected)
    }

    fn filter(&self) -> Option<ClipFilter> {
        Some(match &self.view {
            View::History => ClipFilter::All,
            View::Pinned => ClipFilter::Pinned,
            View::Board(id) => ClipFilter::Board(id.clone()),
            View::Stack => return None,
        })
    }

    pub fn current_board(&self) -> Option<&str> {
        match &self.view {
            View::Board(id) => Some(id),
            _ => None,
        }
    }

    /* ===================== paging ===================== */

    pub fn refresh(&mut self) {
        self.counts = self.app.store.counts();
        if self.privacy_prompt || !self.visible {
            self.page_key = None;
            return;
        }
        let Some(filter) = self.filter() else {
            self.load_stack();
            return;
        };
        if self.total > 0 {
            self.anchor = self.anchor.min(self.total - 1);
        }
        // Half-page strides leave a prefetched margin around page boundaries.
        let half = PAGE_SIZE / 2;
        let offset = self.anchor.saturating_sub(half / 2) / half * half;
        let key = PageKey {
            query: self.query.clone(),
            filter: filter.clone(),
            chip: self.chip,
            offset,
            generation: self.app.generation,
        };
        if self.page_key.as_ref() == Some(&key) {
            return;
        }
        self.page_key = Some(key);
        self.page_token = self.page_token.wrapping_add(1);
        self.page_error = None;
        let request = PageRequest {
            token: self.page_token,
            query: self.query.clone(),
            filter,
            offset,
            kinds: self.chip.kinds(),
        };
        if self.ports.pages.is_none() {
            let page = self.app.store.page_kinds(&request.query, &request.filter, &request.kinds, request.offset, PAGE_SIZE);
            self.finish_page(request.token, Ok(page));
        } else if self.page_inflight.is_some() {
            self.pending_page = Some(request);
        } else {
            self.send_page(request);
        }
    }

    /// The stack view lists stacked items in pop order (§13.3).
    fn load_stack(&mut self) {
        self.page_key = None;
        let mut items = self.app.store.stack_items();
        if self.app.settings().stack_direction == "lifo" {
            items.reverse();
        }
        let kinds = self.chip.kinds();
        let query = self.query.to_lowercase();
        items.retain(|item| {
            (kinds.is_empty() || kinds.contains(&item.item_type))
                && (query.is_empty() || item.content.to_lowercase().contains(&query) || item.title.to_lowercase().contains(&query))
        });
        self.page_offset = 0;
        self.total = items.len();
        self.items = items;
        self.selected = self.selected.min(self.total.saturating_sub(1));
    }

    fn send_page(&mut self, request: PageRequest) {
        let Some(tx) = &self.ports.pages else { return };
        let token = request.token;
        match tx.try_send(request) {
            Ok(()) => self.page_inflight = Some(token),
            Err(TrySendError::Full(request)) => self.pending_page = Some(request),
            Err(TrySendError::Disconnected(_)) => self.page_error = Some("Clipboard storage reader stopped".into()),
        }
    }

    /// Starts site-icon fetches for the link cards on the current page.
    /// Nothing is fetched while link previews are off.
    fn request_favicons(&mut self) {
        if !self.app.settings().generate_link_previews {
            return;
        }
        let Some(events) = self.ports.events.clone() else { return };
        let origins: Vec<String> = self.items.iter()
            .filter(|item| item.item_type == clipdeck_core::ItemType::Link)
            .filter_map(|item| clipdeck_daemon::favicon::origin(&item.content))
            .collect();
        for origin in origins {
            if self.favicons.begin(&origin) {
                clipdeck_daemon::favicon::spawn_fetch(origin, events.clone());
            }
        }
    }

    fn finish_page(&mut self, token: u64, page: Result<ItemPage, String>) {
        if self.page_inflight == Some(token) {
            self.page_inflight = None;
        }
        if token == self.page_token {
            match page {
                Ok(page) => {
                    self.page_offset = page.offset;
                    self.total = page.total;
                    self.items = page.items;
                    self.request_favicons();
                    if self.total == 0 {
                        self.selected = 0;
                        self.anchor = 0;
                    } else {
                        self.selected = self.selected.min(self.total - 1);
                        if self.page_offset >= self.total {
                            self.anchor = self.total - 1;
                            self.page_key = None;
                            self.refresh();
                        }
                    }
                }
                Err(error) => self.page_error = Some(error),
            }
            if let Some(spec) = self.pending_stage.take() {
                self.stage_for_dump(&spec);
            }
            self.commands.push(Command::Redraw);
        }
        if self.page_inflight.is_none() {
            if let Some(request) = self.pending_page.take() {
                self.send_page(request);
            }
        }
    }

    /* ===================== card actions ===================== */

    fn dispatch(&mut self, event: AppEvent) {
        // Through the channel when running, so producers and the UI share one
        // ordered queue; directly in tests.
        if let Err(event) = self.emit(event) {
            self.apply(event);
        }
    }

    pub fn copy_close(&mut self, plain: bool) {
        if let Some(id) = self.selected_item().map(|i| i.id.clone()) {
            self.dispatch(AppEvent::Activate { id, plain });
        }
    }

    pub fn copy_selected(&mut self) {
        if let Some(id) = self.selected_item().map(|i| i.id.clone()) {
            self.dispatch(AppEvent::Copy { id, purpose: WritePurpose::Copy });
        }
    }

    pub fn toggle_pin(&mut self) {
        if let Some(item) = self.selected_item() {
            let (id, pinned) = (item.id.clone(), !item.pinned);
            self.dispatch(AppEvent::Pin { id, pinned });
        }
    }

    pub fn toggle_stack(&mut self) {
        if let Some(item) = self.selected_item() {
            let id = item.id.clone();
            let event = if item.stack_order.is_some() { AppEvent::StackUnstack { id } } else { AppEvent::StackPush { id } };
            self.dispatch(event);
        }
    }

    pub fn begin_edit(&mut self) {
        let Some(item) = self.selected_item() else { return };
        if matches!(item.item_type, ItemType::Image | ItemType::File) {
            return;
        }
        if let Some(full) = self.app.store.find(&item.id) {
            self.menu = None;
            self.dialog = Some(Dialog::Editor { id: full.id, content: full.content });
        }
    }

    pub fn request_delete(&mut self) {
        let Some(item) = self.selected_item() else { return };
        let id = item.id.clone();
        let preview = if item.title.is_empty() { item.preview.clone() } else { item.title.clone() };
        self.menu = None;
        if self.skip_delete_confirm {
            self.dispatch(AppEvent::Delete { id });
        } else {
            self.dialog = Some(Dialog::DeleteClip { id, preview: preview.chars().take(80).collect(), skip_next: false });
        }
    }

    /* ===================== dialogs ===================== */

    pub fn dialog_cancel(&mut self) {
        self.dialog = None;
    }

    pub fn dialog_confirm(&mut self) {
        let Some(dialog) = self.dialog.clone() else { return };
        match dialog {
            Dialog::DeleteClip { id, skip_next, .. } => {
                if skip_next {
                    self.skip_delete_confirm = true;
                }
                self.dispatch(AppEvent::Delete { id });
            }
            Dialog::RemoveFromBoard { id, also_delete } => {
                self.dialog = None;
                if also_delete {
                    self.dispatch(AppEvent::Delete { id });
                } else {
                    self.dispatch(AppEvent::MoveToPinboard { id, pinboard_id: None });
                }
            }
            Dialog::DeleteBoard { id, .. } => self.dispatch(AppEvent::DeletePinboard { id }),
            Dialog::NewBoard { name, .. } => {
                if !name.trim().is_empty() {
                    self.dispatch(AppEvent::AddPinboard { name });
                }
            }
            Dialog::RenameBoard { id, name } => {
                if !name.trim().is_empty() {
                    self.dispatch(AppEvent::RenamePinboard { id, name });
                }
            }
            Dialog::Editor { id, content } => self.dispatch(AppEvent::SaveEdit { id, content }),
            Dialog::SavePlaintextImage { id } => {
                self.dialog = None;
                self.commands.push(Command::SaveImage { id });
            }
        }
    }

    /// Text of the dialog's input, if it has one.
    pub fn dialog_text_mut(&mut self) -> Option<&mut String> {
        match self.dialog.as_mut()? {
            Dialog::NewBoard { name, .. } | Dialog::RenameBoard { name, .. } => Some(name),
            Dialog::Editor { content, .. } => Some(content),
            _ => None,
        }
    }

    /* ===================== context menu ===================== */

    pub fn open_menu(&mut self, index: usize, position: (f32, f32)) {
        self.select(index);
        let Some(item) = self.item_at(index) else { return };
        let rows = menu_rows(item.item_type, item.pinned, item.stack_order.is_some(), self.current_board().is_some());
        self.menu = Some(Menu { id: item.id.clone(), rows, highlighted: None, submenu: false, sub_highlighted: None, position });
    }

    pub fn close_menu(&mut self) {
        self.menu = None;
    }

    pub fn menu_move(&mut self, forward: bool) {
        let boards = self.app.store.pinboards.len() + 1;
        let Some(menu) = self.menu.as_mut() else { return };
        if menu.submenu {
            let next = match menu.sub_highlighted {
                None => 0,
                Some(i) if forward => (i + 1) % boards,
                Some(i) => (i + boards - 1) % boards,
            };
            menu.sub_highlighted = Some(next);
            return;
        }
        let selectable: Vec<usize> = (0..menu.rows.len()).filter(|&i| menu.rows[i] != MenuRow::Sep).collect();
        let current = menu.highlighted.and_then(|h| selectable.iter().position(|&i| i == h));
        let next = match current {
            None => if forward { 0 } else { selectable.len() - 1 },
            Some(p) if forward => (p + 1) % selectable.len(),
            Some(p) => (p + selectable.len() - 1) % selectable.len(),
        };
        menu.highlighted = Some(selectable[next]);
    }

    pub fn submenu(&mut self, open: bool) {
        if let Some(menu) = self.menu.as_mut() {
            let on_move = menu.highlighted.map(|h| menu.rows[h]) == Some(MenuRow::MoveToBoard);
            menu.submenu = open && on_move;
            menu.sub_highlighted = if menu.submenu { Some(0) } else { None };
        }
    }

    pub fn menu_activate(&mut self) {
        let Some(menu) = self.menu.clone() else { return };
        if menu.submenu {
            if let Some(i) = menu.sub_highlighted {
                self.activate_board_choice(i);
            }
        } else if let Some(h) = menu.highlighted {
            self.activate_row(menu.rows[h]);
        }
    }

    /// Submenu index `i`: boards in order, then "New board…".
    pub fn activate_board_choice(&mut self, i: usize) {
        let Some(menu) = self.menu.take() else { return };
        match self.app.store.pinboards.get(i) {
            Some(board) => {
                let pinboard_id = Some(board.id.clone());
                self.dispatch(AppEvent::MoveToPinboard { id: menu.id, pinboard_id });
            }
            None => self.dialog = Some(Dialog::NewBoard { name: String::new(), then_move: Some(menu.id) }),
        }
    }

    pub fn activate_row(&mut self, row: MenuRow) {
        let Some(menu) = self.menu.clone() else { return };
        let id = menu.id.clone();
        if row == MenuRow::MoveToBoard {
            if let Some(menu) = self.menu.as_mut() {
                menu.submenu = true;
                menu.highlighted = menu.rows.iter().position(|r| *r == MenuRow::MoveToBoard);
            }
            return;
        }
        self.menu = None;
        let full = || self.app.store.find(&id);
        match row {
            MenuRow::CopyClose => self.dispatch(AppEvent::Activate { id, plain: false }),
            MenuRow::Copy => self.dispatch(AppEvent::Copy { id, purpose: WritePurpose::Copy }),
            MenuRow::CopyPlain => self.dispatch(AppEvent::Activate { id, plain: true }),
            MenuRow::Edit => self.begin_edit(),
            MenuRow::Pin | MenuRow::Unpin => self.dispatch(AppEvent::Pin { id, pinned: row == MenuRow::Pin }),
            MenuRow::Stack => self.dispatch(AppEvent::StackPush { id }),
            MenuRow::Unstack => self.dispatch(AppEvent::StackUnstack { id }),
            MenuRow::OpenLink => {
                if let Some(item) = full() {
                    self.commands.push(Command::OpenUrl(item.content.trim().to_owned()));
                }
            }
            MenuRow::SaveImage => {
                if self.app.privacy.encrypted {
                    self.dialog = Some(Dialog::SavePlaintextImage { id });
                } else {
                    self.commands.push(Command::SaveImage { id });
                }
            }
            MenuRow::CopyHex | MenuRow::CopyRgb => {
                let converted = full().and_then(|item| {
                    if row == MenuRow::CopyHex { color_hex(&item.content) } else { color_rgb(&item.content) }
                });
                if let Some(text) = converted {
                    self.run_effects(text_write(text));
                }
            }
            MenuRow::RemoveFromBoard => self.dialog = Some(Dialog::RemoveFromBoard { id, also_delete: false }),
            MenuRow::Delete => self.request_delete(),
            MenuRow::Sep | MenuRow::MoveToBoard => {}
        }
    }

    /// Copies selected text (behavior.md §13.4): clipboard only, overlay stays.
    pub fn copy_text(&mut self, text: String) {
        if !text.is_empty() {
            self.run_effects(text_write(text));
        }
    }

    /// Settings → Storage export (plaintext JSON, behavior.md §9).
    pub fn export_to(&mut self, path: &std::path::Path) {
        self.notice = Some(match clipdeck_daemon::profile::export_state(&self.app, path) {
            Ok(()) => format!("Exported to {}", path.display()),
            Err(error) => format!("Export failed: {error}"),
        });
        self.commands.push(Command::Redraw);
    }

    /// Settings → Storage import.
    pub fn import_from(&mut self, path: &std::path::Path) {
        self.notice = Some(match self.app.import_file(path) {
            Ok(counts) => format!("Imported {}, skipped {}", counts.imported, counts.skipped),
            Err(error) => format!("Import failed: {error}"),
        });
        self.app.save();
        self.refresh();
        self.commands.push(Command::Redraw);
    }

    /// Frame-dump QA staging (`CLIPDECK_DUMP_STATE`, honored only together
    /// with `CLIPDECK_DUMP_UI`). Comma-separated steps; unknown steps are ignored.
    pub fn stage_for_dump(&mut self, spec: &str) {
        for step in spec.split(',').map(str::trim) {
            let (name, arg) = step.split_once(':').unwrap_or((step, ""));
            match name {
                "query" => self.set_query(arg.to_owned()),
                "chip" => {
                    if let Some(chip) = Chip::ALL.into_iter().find(|c| c.id() == arg) {
                        self.set_chip(chip);
                    }
                }
                "select" => self.select(arg.parse().unwrap_or(0)),
                "stack" => self.stack_panel = true,
                "view" => self.set_view(match arg {
                    "pinned" => View::Pinned,
                    "stack" => View::Stack,
                    _ => self.app.store.pinboards.first().map(|b| View::Board(b.id.clone())).unwrap_or(View::History),
                }),
                "menu" => {
                    self.open_menu(self.selected, (420.0, 160.0));
                    if arg == "submenu" {
                        if let Some(menu) = self.menu.as_mut() {
                            menu.highlighted = menu.rows.iter().position(|r| *r == MenuRow::MoveToBoard);
                        }
                        self.submenu(true);
                    }
                }
                "delete" => self.request_delete(),
                "edit" => self.begin_edit(),
                "newboard" => self.dialog = Some(Dialog::NewBoard { name: arg.to_owned(), then_move: None }),
                "settings" => self.open_settings(),
                _ => {}
            }
        }
    }

    pub fn drain_commands(&mut self) -> Vec<Command> {
        std::mem::take(&mut self.commands)
    }
}

fn text_write(text: String) -> Effects {
    let mut effects = Effects::none();
    effects.writes.push((WritePayload::Text(text), WritePurpose::Copy));
    effects
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::mpsc::channel;

    fn fixture() -> (Controller, std::sync::mpsc::Receiver<WorkerCmd>, std::path::PathBuf) {
        let root = std::env::temp_dir().join(format!("clipdeck-ctl-{}", clipdeck_core::store::uuid_v4ish()));
        let mut app = AppState::try_open(&root).unwrap();
        app.privacy = clipdeck_daemon::security::choose_plaintext(&root).unwrap();
        for (id, kind, content) in [("t", "text", "hello"), ("l", "link", "https://example.com"),
            ("c", "color", "#fa0"), ("h", "html", "<b>x</b>"), ("i", "image", "")] {
            let item = ClipItem::from_import(&serde_json::json!({"id": id, "type": kind, "content": content})).unwrap();
            app.store.add_item(item);
        }
        let (tx, rx) = channel();
        let mut controller = Controller::new(app, Ports { worker: Some(tx), ..Ports::default() });
        controller.show();
        (controller, rx, root)
    }

    fn ids(c: &Controller) -> Vec<&str> {
        c.items.iter().map(|i| i.id.as_str()).collect()
    }

    #[test]
    fn chip_filters_and_resets_on_show() {
        let (mut c, _rx, root) = fixture();
        assert_eq!(c.total, 5);
        c.set_chip(Chip::Text);
        let mut shown = ids(&c);
        shown.sort();
        assert_eq!(shown, ["h", "t"]);
        c.hide();
        c.show();
        assert_eq!(c.chip, Chip::All);
        assert_eq!(c.total, 5);
        drop(c); // Windows cannot delete a profile whose database is open.
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn delete_needs_confirmation_unless_skipped_for_the_session() {
        let (mut c, _rx, root) = fixture();
        c.select(0);
        c.request_delete();
        assert!(matches!(c.dialog, Some(Dialog::DeleteClip { .. })));
        if let Some(Dialog::DeleteClip { skip_next, .. }) = c.dialog.as_mut() {
            *skip_next = true;
        }
        c.dialog_confirm();
        assert_eq!(c.total, 4);
        assert!(c.skip_delete_confirm);
        c.request_delete();
        assert!(c.dialog.is_none());
        assert_eq!(c.total, 3);
        drop(c); // Windows cannot delete a profile whose database is open.
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn color_menu_copies_normalized_hex() {
        let (mut c, rx, root) = fixture();
        let index = c.items.iter().position(|i| i.id == "c").unwrap();
        c.open_menu(index, (0.0, 0.0));
        c.activate_row(MenuRow::CopyHex);
        let written = rx.try_iter().find_map(|cmd| match cmd {
            WorkerCmd::Write { payload: WritePayload::Text(t), .. } => Some(t),
            _ => None,
        });
        assert_eq!(written.as_deref(), Some("#FFAA00"));
        assert!(c.menu.is_none());
        drop(c); // Windows cannot delete a profile whose database is open.
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn menu_keyboard_skips_separators_and_moves_into_new_board() {
        let (mut c, _rx, root) = fixture();
        let index = c.items.iter().position(|i| i.id == "t").unwrap();
        c.open_menu(index, (0.0, 0.0));
        for _ in 0..4 {
            c.menu_move(true);
        }
        let menu = c.menu.as_ref().unwrap();
        assert_eq!(menu.rows[menu.highlighted.unwrap()], MenuRow::Edit);
        let mv = menu.rows.iter().position(|r| *r == MenuRow::MoveToBoard).unwrap();
        c.menu.as_mut().unwrap().highlighted = Some(mv);
        c.submenu(true);
        c.menu_activate(); // only "New board…" exists
        assert!(matches!(c.dialog, Some(Dialog::NewBoard { then_move: Some(ref id), .. }) if id == "t"));
        if let Some(text) = c.dialog_text_mut() {
            text.push_str("Work");
        }
        c.dialog_confirm();
        let board = c.app.store.pinboards[0].id.clone();
        assert_eq!(c.app.store.find("t").unwrap().pinboard_id.as_deref(), Some(board.as_str()));
        drop(c); // Windows cannot delete a profile whose database is open.
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn settings_draft_save_revert_and_back() {
        let (mut c, _rx, root) = fixture();
        c.open_settings();
        c.draft.as_mut().unwrap().theme = "light".into();
        assert!(c.draft_dirty());
        c.settings_back();
        assert!(c.draft_dirty(), "Back keeps the draft");
        c.settings_revert();
        assert!(!c.draft_dirty());
        c.draft.as_mut().unwrap().theme = "system".into();
        c.settings_save();
        assert_eq!(c.app.settings().theme, "system");
        assert!(!c.draft_dirty());
        drop(c); // Windows cannot delete a profile whose database is open.
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn stack_view_lists_items_in_pop_order() {
        let (mut c, _rx, root) = fixture();
        c.app.stack_push("t");
        c.app.stack_push("l");
        c.set_view(View::Stack);
        assert_eq!(ids(&c), ["t", "l"]);
        let mut settings = c.app.settings().clone();
        settings.stack_direction = "lifo".into();
        c.apply(AppEvent::ApplySettings { settings: Box::new(settings) });
        assert_eq!(ids(&c), ["l", "t"]);
        assert_eq!(c.counts.stacked, 2);
        drop(c); // Windows cannot delete a profile whose database is open.
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn encrypted_profile_confirms_before_saving_plaintext_image() {
        let (mut c, _rx, root) = fixture();
        c.app.privacy.encrypted = true;
        let index = c.items.iter().position(|i| i.id == "i").unwrap();
        c.open_menu(index, (0.0, 0.0));
        c.activate_row(MenuRow::SaveImage);
        assert!(matches!(c.dialog, Some(Dialog::SavePlaintextImage { .. })));
        assert!(!c.commands.contains(&Command::SaveImage { id: "i".into() }));
        c.dialog_confirm();
        assert!(c.commands.contains(&Command::SaveImage { id: "i".into() }));
        drop(c); // Windows cannot delete a profile whose database is open.
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn recording_releases_the_global_shortcut_and_restores_the_saved_one() {
        let (c, _rx, root) = fixture();
        let (tx, accel) = channel();
        let mut c = Controller { ports: Ports { accel: Some(tx), ..Ports::default() }, ..c };
        c.suspend_shortcut(true);
        assert_eq!(accel.try_recv().unwrap(), "", "an empty accelerator registers nothing");
        assert!(clipdeck_daemon::hotkey::parse_hotkey("").is_none());
        c.suspend_shortcut(false);
        assert_eq!(accel.try_recv().unwrap(), c.app.settings().shortcut);
        drop(c);
        std::fs::remove_dir_all(root).unwrap();
    }
}
