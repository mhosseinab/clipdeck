//! The clipboard overlay (Figma "Overlay"): sidebar with counts, toolbar
//! with search and type chips, card strip, hint bar, context menu, paste
//! stack panel and dialogs. All changes go through the controller.

use crate::app::{dispatch, with_ctl, Model};
use crate::controller::{Controller, Dialog, Menu, View};
use crate::logic::{fixture_key_name, route_key, Chip, KeyAction, KeyContext, MenuRow, Mods};
use crate::thumbnails::Key as ThumbKey;
use clipdeck_core::{ClipItem, ItemType};
use clipdeck_daemon::events::AppEvent;
use clipdeck_theme::{colors, Colors};
use clipdeck_ui::surface::{input, label, root_handlers};
use clipdeck_ui::{button, chip, hint, menu_item, menu_separator, ButtonKind, TextHost, TextMenuRow, TextSurface};
use gpui::{
    anchored, deferred, div, img, point, prelude::*, px, AnyElement, App, Context, Entity, FocusHandle, KeyDownEvent,
    MouseButton, MouseDownEvent, ObjectFit, ScrollHandle, ScrollEvent, SharedString, Window,
};

pub const CARD_W: f32 = 232.;
pub const CARD_GAP: f32 = 12.;
pub const STRIDE: f32 = CARD_W + CARD_GAP;
/// Glass panel geometry: inner shapes are concentric with the window curve
/// (inner radius = outer radius − padding).
pub const PANEL_RADIUS: f32 = 26.;
pub const PANEL_PAD: f32 = 12.;
pub const INNER_RADIUS: f32 = PANEL_RADIUS - PANEL_PAD;
const THUMB: (u32, u32) = (464, 300);

pub struct OverlayView {
    model: Entity<Model>,
    focus: FocusHandle,
    strip: ScrollHandle,
    /// Inputs ("search", "dialog") and card text selection (§13.4).
    text: TextSurface,
    /// Selection at the last frame, to scroll a changed selection into view.
    shown_selection: Option<(usize, usize)>,
    /// Frame-dump QA only: `CLIPDECK_DUMP_TEXT=search|card|compose` stages a text
    /// selection with its menu (honored only with CLIPDECK_DUMP_UI).
    text_stage: Option<String>,
    /// Decoded site icons by origin, built once from the controller's cache.
    icons: std::collections::HashMap<String, std::sync::Arc<gpui::Image>>,
    _subscriptions: Vec<gpui::Subscription>,
}

clipdeck_ui::impl_text_input!(OverlayView);

impl clipdeck_ui::TextHostRef for OverlayView {
    fn surface_ref(&self) -> &TextSurface {
        &self.text
    }
}

impl TextHost for OverlayView {
    fn surface(&mut self) -> &mut TextSurface {
        &mut self.text
    }

    fn text_focus(&self) -> FocusHandle {
        self.focus.clone()
    }

    fn field_changed(&mut self, owner: &str, cx: &mut Context<Self>) {
        let Some(text) = self.text.fields.get(owner).map(|f| f.text.clone()) else { return };
        match owner {
            "search" => with_ctl(cx, |c| c.set_query(text)),
            _ => with_ctl(cx, |c| {
                if let Some(target) = c.dialog_text_mut() {
                    *target = text;
                }
            }),
        }
    }

    fn write_clipboard(&mut self, text: String, cx: &mut Context<Self>) {
        with_ctl(cx, |c| c.copy_text(text));
    }
}

impl OverlayView {
    pub fn new(model: Entity<Model>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let subscriptions = vec![
            cx.observe(&model, |_, _, cx| cx.notify()),
            {
                let id = window.window_handle().window_id();
                cx.on_release(move |_, cx| cx.defer(move |cx| crate::app::overlay_closed(id, cx)))
            },
            cx.observe_window_appearance(window, |_, _, cx| crate::app::process_commands(cx)),
        ];
        Self { model, focus: cx.focus_handle(), strip: ScrollHandle::new(), text: TextSurface::default(), shown_selection: None, text_stage: dump_text_stage(), icons: Default::default(), _subscriptions: subscriptions }
    }

    pub fn focus(&self, window: &mut Window, cx: &mut App) {
        window.focus(&self.focus, cx);
    }

    fn ctl<'a>(&self, cx: &'a App) -> &'a Controller {
        &self.model.read(cx).ctl
    }

    /// Mirrors model text into the fields and picks the focused one:
    /// the dialog's input while a dialog with one is open, else the search.
    fn sync_fields(&mut self, cx: &App) {
        let ctl = &self.model.read(cx).ctl;
        let query = ctl.query.clone();
        let dialog = match &ctl.dialog {
            Some(Dialog::NewBoard { name, .. }) | Some(Dialog::RenameBoard { name, .. }) => Some((name.clone(), false)),
            Some(Dialog::Editor { content, .. }) => Some((content.clone(), true)),
            _ => None,
        };
        let has_dialog = ctl.dialog.is_some() || ctl.privacy_prompt;
        self.text.sync_field("search", &query, false);
        match dialog {
            Some((text, multiline)) => {
                let fresh = !self.text.fields.contains_key("dialog");
                self.text.sync_field("dialog", &text, multiline);
                if fresh {
                    self.text.focused = Some("dialog".into());
                }
            }
            None => self.text.remove_field("dialog"),
        }
        if has_dialog {
            if self.text.focused.as_deref() == Some("search") {
                self.text.focused = None;
            }
        } else if self.text.focused.is_none() {
            self.text.focused = Some("search".into());
        }
    }

    fn scroll_to_selected(&self, cx: &App) {
        let ctl = self.ctl(cx);
        if let Some(local) = ctl.selected.checked_sub(ctl.page_offset) {
            // Child 0 is the leading spacer.
            self.strip.scroll_to_item(local + 1);
        }
    }

    /// The `text` key context (§13.4). Returns true when it consumed the key.
    fn text_key(&mut self, key: &str, mods: Mods, keystroke: &gpui::Keystroke, cx: &mut Context<Self>) -> bool {
        if self.text.menu.is_some() && key == "Escape" {
            self.text.menu = None;
            cx.notify();
            return true;
        }
        let field_selected = self.text.focused_field().is_some_and(|(_, f)| f.has_selection());
        let any_selected = field_selected || self.text.readonly_selected().is_some();
        if self.text.active() {
            if let Some(action) = route_key(KeyContext::Text, key, mods) {
                let done = match action {
                    KeyAction::CopySelection if any_selected => clipdeck_ui::surface::apply_action(self, TextMenuRow::Copy, cx),
                    KeyAction::CutSelection if field_selected => clipdeck_ui::surface::apply_action(self, TextMenuRow::Cut, cx),
                    KeyAction::Paste if self.text.focused.is_some() => clipdeck_ui::surface::apply_action(self, TextMenuRow::Paste, cx),
                    KeyAction::SelectAll => clipdeck_ui::surface::apply_action(self, TextMenuRow::SelectAll, cx),
                    KeyAction::ExtendLeft => clipdeck_ui::surface::extend(self, false, cx),
                    KeyAction::ExtendRight => clipdeck_ui::surface::extend(self, true, cx),
                    KeyAction::OpenTextMenu if any_selected || self.text.focused.as_deref() == Some("dialog") => {
                        let editable = !self.text.readonly_selected().is_some();
                        let owner = if editable {
                            self.text.focused.clone().unwrap_or_default()
                        } else {
                            self.text.selection.as_ref().map(|s| s.0.clone()).unwrap_or_default()
                        };
                        self.text.menu = Some(clipdeck_ui::TextMenu { owner, position: point(px(420.), px(160.)), editable });
                        cx.notify();
                        true
                    }
                    _ => false,
                };
                if done {
                    return true;
                }
            }
        }
        // Editing keys for the dialog input. The search field takes only
        // typing and Backspace here; arrows keep selecting cards.
        let owner = self.text.focused.clone();
        let is_edit_key = match owner.as_deref() {
            Some("dialog") => !matches!(key, "Escape") && !(key == "Enter" && (!self.text.fields.get("dialog").is_some_and(|f| f.multiline) || mods.primary)),
            Some("search") => !mods.primary && (key == "Backspace" || keystroke.key_char.as_deref().is_some_and(|c| !c.chars().any(char::is_control))),
            _ => false,
        };
        if !is_edit_key {
            return false;
        }
        let owner = owner.expect("focused field");
        let handled = self.text.fields.get_mut(&owner).is_some_and(|f| f.handle(keystroke));
        if handled {
            self.text.clear_selection();
            self.field_changed(&owner, cx);
            cx.notify();
        }
        handled
    }

    fn key_down(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let keystroke = &event.keystroke;
        let primary = if cfg!(target_os = "macos") { keystroke.modifiers.platform } else { keystroke.modifiers.control };
        let mods = Mods { primary, shift: keystroke.modifiers.shift };
        let key = fixture_key_name(&keystroke.key);
        self.sync_fields(cx);
        if is_text_input_key(&mut self.text, keystroke) {
            // Delivered as text through the platform input handler.
            return;
        }
        cx.stop_propagation();
        if self.text_key(&key, mods, keystroke, cx) {
            window.refresh();
            return;
        }
        let ctl = self.ctl(cx);
        let context = if ctl.privacy_prompt {
            KeyContext::Dialog
        } else if let Some(dialog) = &ctl.dialog {
            if matches!(dialog, Dialog::Editor { .. }) { KeyContext::Editor } else { KeyContext::Dialog }
        } else if ctl.menu.is_some() {
            KeyContext::Menu
        } else {
            KeyContext::Strip
        };
        let Some(action) = route_key(context, &key, mods) else { return };
        use KeyAction::*;
        match action {
            SelectPrev => with_ctl(cx, |c| c.select_prev()),
            SelectNext => with_ctl(cx, |c| c.select_next()),
            CopyClose => with_ctl(cx, |c| c.copy_close(false)),
            CopyPlainClose => with_ctl(cx, |c| c.copy_close(true)),
            Copy => with_ctl(cx, |c| c.copy_selected()),
            Edit => with_ctl(cx, |c| c.begin_edit()),
            ToggleStack => with_ctl(cx, |c| c.toggle_stack()),
            TogglePin => with_ctl(cx, |c| c.toggle_pin()),
            FocusSearch => {
                self.text.clear_selection();
                self.text.focused = Some("search".into());
            }
            SelectQuery => {
                self.text.clear_selection();
                if let Some(f) = self.text.fields.get_mut("search") {
                    f.select_all();
                }
            }
            Delete => with_ctl(cx, |c| c.request_delete()),
            QueryPop | QueryPush => {}
            OpenMenu => {
                let ctl = self.ctl(cx);
                let x = PANEL_PAD + 16. + (ctl.selected.saturating_sub(ctl.page_offset)) as f32 * STRIDE + f32::from(self.strip.offset().x);
                with_ctl(cx, |c| c.open_menu(c.selected, (x.max(PANEL_PAD), 140.)));
            }
            Close => {
                if self.text.readonly_selected().is_some() {
                    self.text.clear_selection();
                } else if self.ctl(cx).query.is_empty() {
                    dispatch(AppEvent::Hide, cx);
                } else {
                    with_ctl(cx, |c| c.clear_search());
                }
            }
            MenuNext => with_ctl(cx, |c| c.menu_move(true)),
            MenuPrev => with_ctl(cx, |c| c.menu_move(false)),
            SubmenuOpen => with_ctl(cx, |c| c.submenu(true)),
            SubmenuClose => with_ctl(cx, |c| c.submenu(false)),
            MenuActivate => with_ctl(cx, |c| c.menu_activate()),
            MenuClose => with_ctl(cx, |c| c.close_menu()),
            DialogCancel | EditorCancel => {
                if self.ctl(cx).privacy_prompt {
                    dispatch(AppEvent::Hide, cx);
                } else {
                    with_ctl(cx, |c| c.dialog_cancel());
                }
            }
            DialogConfirm | EditorSave => with_ctl(cx, |c| c.dialog_confirm()),
            InsertNewline | SettingsBack | RecordCancel => {}
            CopySelection | CutSelection | Paste | SelectAll | ExtendLeft | ExtendRight | OpenTextMenu => {}
        }
        self.sync_fields(cx);
        window.refresh();
    }

    fn on_wheel(&mut self, _: &ScrollEvent, _: &mut Window, cx: &mut Context<Self>) {
        let first = ((-f32::from(self.strip.offset().x)) / STRIDE).max(0.) as usize;
        with_ctl(cx, |c| c.set_anchor(first));
    }
}

impl Render for OverlayView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.sync_fields(cx);
        self.text.begin_frame();
        if self.text_stage.as_deref() == Some("compose") {
            // A Japanese IME mid-conversion: composition underlined, segment selected.
            self.text_stage = None;
            self.text.focused = Some("search".into());
            let field = self.text.field("search", "", false);
            field.replace_utf16(None, "日本");
            field.replace_and_mark_utf16(None, "かんじ", Some(0..3));
            self.field_changed("search", cx);
        }
        if self.text_stage.as_deref() == Some("search") && !self.ctl(cx).query.is_empty() {
            self.text_stage = None;
            self.text.focused = Some("search".into());
            self.text.field("search", "", false).select_all();
            self.text.menu = Some(clipdeck_ui::TextMenu { owner: "search".into(), position: gpui::point(px(330.), px(64.)), editable: true });
        }
        let c = colors(cx);
        let root = div()
            .id("overlay")
            .track_focus(&self.focus)
            .on_key_down(cx.listener(Self::key_down))
            .size_full()
            .rounded(px(PANEL_RADIUS))
            .border_1()
            .border_color(glass_edge(&c))
            .bg(c.canvas.opacity(glass_alpha()))
            .text_color(c.text)
            .font(clipdeck_theme::ui_font())
            .overflow_hidden()
            .relative();
        let root = root_handlers(root, cx);
        if self.ctl(cx).privacy_prompt {
            return root.child(privacy_prompt(self.ctl(cx), &c, cx));
        }
        let selection = (self.ctl(cx).selected, self.ctl(cx).page_offset);
        if self.shown_selection != Some(selection) {
            self.shown_selection = Some(selection);
            self.scroll_to_selected(cx);
        }
        let toolbar = self.toolbar(&c, cx);
        let boards = self.board_row(&c, cx);
        let strip = self.strip_view(&c, window, cx);
        let ctl = self.ctl(cx);
        let mut root = root.flex().flex_col().p(px(PANEL_PAD)).gap(px(10.)).child(toolbar).child(boards).child(
            div().flex_1().min_h_0().flex().gap(px(10.)).child(strip).children(ctl.stack_panel.then(|| stack_panel(ctl, &c, cx))),
        )
        .child(hint_bar(ctl, &c, cx));
        if let Some(menu) = ctl.menu.clone() {
            root = root.child(context_menu(&menu, ctl, &c, cx));
        }
        if let Some(dialog) = ctl.dialog.clone() {
            let view = self.dialog_view(&dialog, &c, cx);
            root = root.child(view);
        }
        if let Some(menu) = clipdeck_ui::surface::menu(self, cx) {
            root = root.child(menu);
        }
        root
    }
}

/* ===================== regions ===================== */

impl OverlayView {
    /// Second header row: views and boards as pills with counts, then
    /// "+" for a new board; capture state and settings sit at the end.
    fn board_row(&self, c: &Colors, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let ctl = self.ctl(cx);
        let counts = ctl.counts.clone();
        let pinboards = ctl.app.store.pinboards.clone();
        let current = ctl.view.clone();
        let watching = ctl.watching();
        let stack_open = ctl.stack_panel;
        let mut row = div().h(px(30.)).flex_none().flex().items_center().gap(px(6.)).overflow_hidden();
        for (id, name, count, view, dot) in [
            ("view-history", "History", counts.all, View::History, None),
            ("view-pinned", "Pinned", counts.pinned, View::Pinned, Some(c.pin)),
            ("view-stack", "Paste Stack", counts.stacked, View::Stack, Some(c.stack)),
        ] {
            let active = current == view;
            row = row.child(pill(id.into(), name.into(), count, active, dot, c).on_click(move |_, _, cx| {
                let view = view.clone();
                with_ctl(cx, |c| c.set_view(view));
            }));
        }
        row = row.child(div().w(px(1.)).h(px(18.)).mx(px(2.)).bg(c.border_subtle));
        for board in pinboards {
            let count = counts.boards.get(&board.id).copied().unwrap_or(0);
            let view = View::Board(board.id.clone());
            let active = current == view;
            let id = SharedString::from(format!("board-{}", board.id));
            row = row.child(pill(id, board.name.clone().into(), count, active, None, c).on_click(move |_, _, cx| {
                let view = view.clone();
                with_ctl(cx, |c| c.set_view(view));
            }));
            if active {
                let (rid, rname, did, dname) = (board.id.clone(), board.name.clone(), board.id.clone(), board.name.clone());
                row = row
                    .child(link("rename-board", "Rename", c.text, c).on_click(move |_, _, cx| {
                        let dialog = Dialog::RenameBoard { id: rid.clone(), name: rname.clone() };
                        with_ctl(cx, |c| c.dialog = Some(dialog));
                    }))
                    .child(link("delete-board", "Delete", c.danger, c).on_click(move |_, _, cx| {
                        let dialog = Dialog::DeleteBoard { id: did.clone(), name: dname.clone() };
                        with_ctl(cx, |c| c.dialog = Some(dialog));
                    }));
            }
        }
        row = row.child(
            div()
                .id("new-board")
                .flex_none()
                .size(px(28.))
                .rounded_full()
                .flex()
                .items_center()
                .justify_center()
                .border_1()
                .border_dashed()
                .border_color(c.border_control)
                .text_color(c.text_secondary)
                .text_size(px(15.))
                .cursor_pointer()
                .hover(|s| s.bg(glass_fill(c, 0.10)).text_color(c.text))
                .child("+")
                .on_click(|_, _, cx| {
                    with_ctl(cx, |c| c.dialog = Some(Dialog::NewBoard { name: String::new(), then_move: None }));
                }),
        );
        let stacked = counts.stacked;
        div()
            .flex_none()
            .flex()
            .items_center()
            .gap(px(8.))
            .child(div().flex_1().min_w_0().child(row))
            .child(
                glass_button("toggle-stack-panel", format!("Stack {stacked}").into(), stack_open, None, c)
                    .on_click(|_, _, cx| with_ctl(cx, |c| c.stack_panel = !c.stack_panel)),
            )
            .child(
                glass_button("watch", if watching { "Capturing".into() } else { "Paused".into() }, false, Some(if watching { c.success } else { c.text_tertiary }), c)
                    .on_click(|_, _, cx| dispatch(AppEvent::ToggleWatch, cx)),
            )
            .child(glass_button("open-settings", "Settings".into(), false, None, c).on_click(|_, _, cx| dispatch(AppEvent::OpenSettings, cx)))
    }

    fn toolbar(&mut self, c: &Colors, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let field = input(self, "search", "Type to search", cx).flex_1().min_w_0().overflow_hidden().whitespace_nowrap();
        let ctl = self.ctl(cx);
        let query = ctl.query.clone();
        let search = div()
            .flex_1()
            .min_w(px(160.))
            .h(px(38.))
            .px(px(12.))
            .flex()
            .items_center()
            .gap(px(8.))
            .rounded(px(INNER_RADIUS))
            .bg(glass_fill(c, 0.06))
            .border_1()
            .border_color(if query.is_empty() { gpui::transparent_black() } else { c.border_focus })
            .text_size(px(13.))
            .child(div().text_color(c.text_tertiary).child("⌕"))
            .child(field);
        let chips = div().flex().gap(px(6.)).children(Chip::ALL.into_iter().map(|ch| {
            chip(SharedString::from(format!("chip-{}", ch.id())), ch.label(), ctl.chip == ch, cx)
                .on_click(move |_, _, cx| with_ctl(cx, |c| c.set_chip(ch)))
        }));
        div().flex_none().flex().items_center().gap(px(10.)).child(search).child(chips).child(close_button(c))
    }

    fn strip_view(&mut self, c: &Colors, _window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let ctl = self.ctl(cx);
        if let Some(error) = &ctl.page_error {
            return empty_state("Cannot read clipboard history", error, false, c).into_any_element();
        }
        if ctl.total == 0 {
            let searching = !ctl.query.is_empty() || ctl.chip != Chip::All;
            let (title, body) = if searching {
                ("No matching clips", "Try another search or type filter.")
            } else {
                match ctl.view {
                    View::Stack => ("Paste stack is empty", "Add clips with primary+S or the card menu."),
                    View::Pinned => ("Nothing pinned yet", "Pin clips with primary+P to keep them."),
                    View::Board(_) => ("This board is empty", "Move clips here from the card menu."),
                    View::History => ("No clips yet", "Copy something and it will appear here."),
                }
            };
            return empty_state(title, body, searching, c).into_any_element();
        }
        let (offset, total, selected) = (ctl.page_offset, ctl.total, ctl.selected);
        let items: Vec<ClipItem> = ctl.items.clone();
        let tail = total.saturating_sub(offset + items.len());
        let mut cards: Vec<AnyElement> = Vec::with_capacity(items.len() + 2);
        cards.push(div().flex_none().w(px((offset as f32 * STRIDE - CARD_GAP).max(0.))).into_any_element());
        for (i, item) in items.into_iter().enumerate() {
            let index = offset + i;
            cards.push(self.card(&item, index, index == selected, c, cx).into_any_element());
        }
        cards.push(div().flex_none().w(px(tail as f32 * STRIDE)).into_any_element());
        div()
            .id("strip")
            .flex_1()
            .min_w_0()
            .h_full()
            .overflow_x_scroll()
            .track_scroll(&self.strip)
            .on_scroll(cx.listener(Self::on_wheel))
            .flex()
            .gap(px(CARD_GAP))
            .children(cards)
            .into_any_element()
    }

    /// A full-bleed preview card: the clip fills the card, source and age
    /// float on top, and the caption fades in over the preview's bottom edge.
    fn card(&mut self, item: &ClipItem, index: usize, selected: bool, c: &Colors, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let accent = c.for_type(item.item_type.as_str());
        let body = self.card_body(item, c, cx);
        let source = label(self, SharedString::from(format!("src-{}", item.id)), item.source_app.clone().unwrap_or_else(|| type_label(item.item_type).to_string()), cx);
        let title = if item.title.trim().is_empty() { type_label(item.item_type).to_string() } else { item.title.clone() };
        let meta = size_label(item);
        let swatch = (item.item_type == ItemType::Color).then(|| crate::logic::parse_color(&item.content)).flatten()
            .map(|rgb| gpui::Rgba { r: rgb.r as f32 / 255., g: rgb.g as f32 / 255., b: rgb.b as f32 / 255., a: rgb.a.unwrap_or(1.) as f32 });
        let menu_index = index;
        let shade = gpui::black();
        let icon = self.site_icon(item, cx);
        div()
            .id(SharedString::from(format!("card-{}", item.id)))
            .flex_none()
            .w(px(CARD_W))
            .h_full()
            .relative()
            .rounded(px(INNER_RADIUS))
            .bg(glass_fill(c, 0.05))
            .when_some(swatch, |d, s| d.bg(s))
            .border_2()
            .border_color(if selected { c.accent } else { glass_edge(c) })
            .overflow_hidden()
            .cursor_pointer()
            .child(div().absolute().top(px(40.)).left_0().right_0().bottom(px(44.)).px(px(12.)).overflow_hidden().child(body))
            .child(
                div()
                    .absolute()
                    .top(px(8.))
                    .left(px(8.))
                    .right(px(8.))
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap(px(6.))
                    .text_size(px(11.))
                    .child(
                        div()
                            .min_w_0()
                            .h(px(22.))
                            .pl(px(6.))
                            .pr(px(8.))
                            .flex()
                            .items_center()
                            .gap(px(6.))
                            .rounded_full()
                            .bg(shade.opacity(0.35))
                            .text_color(gpui::white().opacity(0.92))
                            .child(match icon {
                                Some(icon) => img(icon).flex_none().size(px(14.)).rounded(px(3.)).into_any_element(),
                                None => div().flex_none().size(px(8.)).rounded_full().bg(accent).into_any_element(),
                            })
                            .child(source.overflow_hidden().whitespace_nowrap()),
                    )
                    .child(
                        div()
                            .flex_none()
                            .flex()
                            .gap(px(6.))
                            .text_color(c.text_secondary)
                            .when(item.stack_order.is_some(), |d| d.child(div().text_color(c.stack).child("STACK")))
                            .when(item.pinned, |d| d.child(div().text_color(c.pin).child("PIN")))
                            .child(age(item.created_at)),
                    ),
            )
            .child(
                div()
                    .absolute()
                    .left_0()
                    .right_0()
                    .bottom_0()
                    .pt(px(22.))
                    .pb(px(10.))
                    .px(px(12.))
                    .flex()
                    .flex_col()
                    .gap(px(2.))
                    .bg(gpui::linear_gradient(180., gpui::linear_color_stop(shade.opacity(0.), 0.), gpui::linear_color_stop(shade.opacity(0.72), 1.)))
                    .child(div().text_size(px(12.)).font_weight(gpui::FontWeight::SEMIBOLD).text_color(gpui::white()).overflow_hidden().whitespace_nowrap().text_ellipsis().child(title))
                    .child(div().text_size(px(10.)).text_color(gpui::white().opacity(0.7)).overflow_hidden().whitespace_nowrap().child(meta)),
            )
            .on_click(move |event, _, cx| {
                with_ctl(cx, |c| c.select(index));
                if event.click_count() >= 2 {
                    with_ctl(cx, |c| c.copy_close(false));
                }
            })
            .on_mouse_down(MouseButton::Right, move |event: &MouseDownEvent, _, cx| {
                let p = event.position;
                with_ctl(cx, |c| c.open_menu(menu_index, (f32::from(p.x), f32::from(p.y))));
                cx.stop_propagation();
            })
    }

    /// The fetched favicon of a link card's origin, when link previews found one.
    fn site_icon(&mut self, item: &ClipItem, cx: &App) -> Option<std::sync::Arc<gpui::Image>> {
        if item.item_type != ItemType::Link || !self.ctl(cx).app.settings().generate_link_previews {
            return None;
        }
        let origin = clipdeck_daemon::favicon::origin(&item.content)?;
        if let Some(icon) = self.icons.get(&origin) {
            return Some(icon.clone());
        }
        let bytes = self.ctl(cx).favicons.get(&origin)?;
        let format = if bytes.starts_with(b"\x89PNG") { gpui::ImageFormat::Png } else { gpui::ImageFormat::Ico };
        let icon = std::sync::Arc::new(gpui::Image::from_bytes(format, bytes.to_vec()));
        if self.icons.len() >= clipdeck_daemon::favicon::MAX_ENTRIES {
            self.icons.clear();
        }
        self.icons.insert(origin, icon.clone());
        Some(icon)
    }

    fn card_body(&mut self, item: &ClipItem, c: &Colors, cx: &mut Context<Self>) -> AnyElement {
        match item.item_type {
            ItemType::Image => {
                let Some(name) = item.image_file.clone() else { return div().child("Image").into_any_element() };
                let model = self.model.clone();
                let image = model.update(cx, |m, _| {
                    let path = m.ctl.app.store.image_dir.join(&name);
                    let revision = std::fs::metadata(&path).and_then(|meta| meta.modified()).ok()
                        .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok()).map(|d| d.as_nanos()).unwrap_or(0);
                    let key = ThumbKey { name: name.clone(), width: THUMB.0, height: THUMB.1, revision };
                    let store = &m.ctl.app.store;
                    m.thumbs.get(key, || store.image_bytes(&name))
                });
                match image {
                    Some(image) => img(image).size_full().object_fit(ObjectFit::Contain).into_any_element(),
                    None => div().text_color(c.text_tertiary).text_size(px(12.)).child("Preview unavailable").into_any_element(),
                }
            }
            ItemType::Color => {
                let swatch = crate::logic::parse_color(&item.content)
                    .map(|rgb| gpui::Rgba { r: rgb.r as f32 / 255., g: rgb.g as f32 / 255., b: rgb.b as f32 / 255., a: rgb.a.unwrap_or(1.) as f32 });
                let value = label(self, SharedString::from(format!("body-{}", item.id)), item.content.trim().to_string(), cx);
                div()
                    .flex()
                    .flex_col()
                    .gap(px(10.))
                    .when(swatch.is_none(), |d| d.child(div().text_color(c.text_tertiary).child("Unrecognized color")))
                    .child(value.font_family("monospace").text_size(px(13.)).text_color(on_swatch(swatch)))
                    .into_any_element()
            }
            ItemType::Link => {
                let title = if item.title.is_empty() { item.preview.clone() } else { item.title.clone() };
                let title = label(self, SharedString::from(format!("title-{}", item.id)), title, cx);
                let url = label(self, SharedString::from(format!("body-{}", item.id)), item.content.chars().take(200).collect::<String>(), cx);
                div()
                    .flex()
                    .flex_col()
                    .gap(px(6.))
                    .child(title.text_size(px(13.)).font_weight(gpui::FontWeight::MEDIUM))
                    .child(url.text_size(px(12.)).text_color(c.type_link))
                    .into_any_element()
            }
            ItemType::Code | ItemType::File | ItemType::Text | ItemType::Html => {
                let (text, lines) = match item.item_type {
                    ItemType::Code => (item.content.as_str(), 12),
                    ItemType::File => (item.content.as_str(), 8),
                    _ => (if item.preview.is_empty() { item.content.as_str() } else { item.preview.as_str() }, 10),
                };
                let owner = SharedString::from(format!("body-{}", item.id));
                let shown = clip_lines(text, lines);
                if self.text_stage.as_deref() == Some("card") && self.ctl(cx).items.get(self.ctl(cx).selected).is_some_and(|s| s.id == item.id) {
                    self.text_stage = None;
                    let end = clipdeck_ui::clamp_boundary(&shown, 18);
                    self.text.selection = Some((owner.clone(), shown.clone(), 0, end));
                    self.text.menu = Some(clipdeck_ui::TextMenu { owner: owner.clone(), position: gpui::point(px(420.), px(170.)), editable: false });
                }
                let body = label(self, owner, shown, cx);
                let body = if item.item_type == ItemType::Code { body.font_family("monospace").text_size(px(12.)) } else { body.text_size(px(13.)) };
                body.into_any_element()
            }
        }
    }

    fn dialog_view(&mut self, dialog: &Dialog, c: &Colors, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let placeholder = if matches!(dialog, Dialog::Editor { .. }) { "" } else { "Board name" };
        let mut field = Some(input(self, "dialog", placeholder, cx));
        let mut input = |_placeholder: &str, _cx: &App| {
            div()
                .px(px(10.))
                .py(px(8.))
                .rounded(px(8.))
                .bg(c.editor)
                .border_1()
                .border_color(c.border_focus)
                .text_size(px(13.))
                .children(field.take())
        };
        let (title, body, confirm, kind): (&str, AnyElement, &str, ButtonKind) = match dialog {
            Dialog::DeleteClip { preview, skip_next, .. } => {
                let skip = *skip_next;
                (
                    "Delete this clip?",
                    div()
                        .flex()
                        .flex_col()
                        .gap(px(12.))
                        .child(div().text_color(c.text_secondary).child(format!("“{preview}” will be removed from history.")))
                        .child(
                            div()
                                .id("skip-confirm")
                                .flex()
                                .items_center()
                                .gap(px(8.))
                                .cursor_pointer()
                                .child(div().size(px(14.)).rounded(px(3.)).border_1().border_color(c.border_control).when(skip, |d| d.bg(c.accent)))
                                .child("Don't ask again this session")
                                .on_click(|_, _, cx| {
                                    with_ctl(cx, |c| {
                                        if let Some(Dialog::DeleteClip { skip_next, .. }) = c.dialog.as_mut() {
                                            *skip_next = !*skip_next;
                                        }
                                    })
                                }),
                        )
                        .into_any_element(),
                    "Delete",
                    ButtonKind::Danger,
                )
            }
            Dialog::RemoveFromBoard { also_delete, .. } => {
                let also = *also_delete;
                (
                    "Remove from board?",
                    div()
                        .flex()
                        .flex_col()
                        .gap(px(12.))
                        .child(div().text_color(c.text_secondary).child("The clip stays in History unless you also delete it."))
                        .child(
                            div()
                                .id("also-delete")
                                .flex()
                                .items_center()
                                .gap(px(8.))
                                .cursor_pointer()
                                .child(div().size(px(14.)).rounded(px(3.)).border_1().border_color(c.border_control).when(also, |d| d.bg(c.danger)))
                                .child("Also delete from History")
                                .on_click(|_, _, cx| {
                                    with_ctl(cx, |c| {
                                        if let Some(Dialog::RemoveFromBoard { also_delete, .. }) = c.dialog.as_mut() {
                                            *also_delete = !*also_delete;
                                        }
                                    })
                                }),
                        )
                        .into_any_element(),
                    "Remove",
                    if also { ButtonKind::Danger } else { ButtonKind::Primary },
                )
            }
            Dialog::DeleteBoard { name, .. } => (
                "Delete board?",
                div().text_color(c.text_secondary).child(format!("“{name}” is removed. Its clips stay in History.")).into_any_element(),
                "Delete board",
                ButtonKind::Danger,
            ),
            Dialog::NewBoard { .. } => ("New board", input("Board name", cx).into_any_element(), "Create", ButtonKind::Primary),
            Dialog::RenameBoard { .. } => ("Rename board", input("Board name", cx).into_any_element(), "Rename", ButtonKind::Primary),
            Dialog::Editor { .. } => (
                "Edit clip",
                div().id("editor-scroll").h(px(220.)).overflow_y_scroll().child(input("", cx).font_family("monospace")).into_any_element(),
                "Save",
                ButtonKind::Primary,
            ),
            Dialog::SavePlaintextImage { .. } => (
                "Save unencrypted copy?",
                div()
                    .text_color(c.text_secondary)
                    .child("Your history is encrypted, but the saved PNG file will be plaintext on disk.")
                    .into_any_element(),
                "Save anyway",
                ButtonKind::Danger,
            ),
        };
        let wide = matches!(dialog, Dialog::Editor { .. });
        div()
            .id("scrim")
            .absolute()
            .inset_0()
            .bg(c.scrim.opacity(0.55))
            .flex()
            .items_center()
            .justify_center()
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .child(
                div()
                    .w(px(if wide { 640. } else { 400. }))
                    .p(px(20.))
                    .flex()
                    .flex_col()
                    .gap(px(16.))
                    .rounded(px(14.))
                    .bg(c.elevated)
                    .border_1()
                    .border_color(c.border_subtle)
                    .text_size(px(13.))
                    .child(div().text_size(px(16.)).font_weight(gpui::FontWeight::SEMIBOLD).child(title.to_string()))
                    .child(body)
                    .child(
                        div()
                            .flex()
                            .justify_end()
                            .gap(px(8.))
                            .child(button("dialog-cancel", "Cancel", ButtonKind::Secondary, cx).on_click(|_, _, cx| with_ctl(cx, |c| c.dialog_cancel())))
                            .child(button("dialog-confirm", confirm.to_string(), kind, cx).on_click(|_, _, cx| with_ctl(cx, |c| c.dialog_confirm()))),
                    ),
            )
    }
}

/* ===================== pieces ===================== */

fn type_label(kind: ItemType) -> &'static str {
    match kind {
        ItemType::Text => "TEXT",
        ItemType::Html => "RICH TEXT",
        ItemType::Link => "LINK",
        ItemType::Code => "CODE",
        ItemType::Color => "COLOR",
        ItemType::Image => "IMAGE",
        ItemType::File => "FILE",
    }
}

fn clip_lines(text: &str, max: usize) -> String {
    text.lines().take(max).map(|l| l.chars().take(120).collect::<String>()).collect::<Vec<_>>().join("\n")
}

fn size_label(item: &ClipItem) -> String {
    match item.item_type {
        ItemType::Image => format!("{} KB", item.size_bytes / 1024),
        _ => format!("{} chars", item.content.chars().count()),
    }
}

/// Relative age: created_at is Unix milliseconds (seconds tolerated).
pub fn age(created_at: i64) -> String {
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_millis() as i64).unwrap_or(0);
    let ms = if created_at < 100_000_000_000 { created_at * 1000 } else { created_at };
    let s = ((now - ms) / 1000).max(0);
    match s {
        0..=59 => "now".into(),
        60..=3599 => format!("{}m", s / 60),
        3600..=86_399 => format!("{}h", s / 3600),
        _ => format!("{}d", s / 86_400),
    }
}

fn empty_state(title: &str, body: &str, clear: bool, c: &Colors) -> impl IntoElement {
    div()
        .flex_1()
        .flex()
        .flex_col()
        .items_center()
        .justify_center()
        .gap(px(8.))
        .child(div().text_size(px(15.)).font_weight(gpui::FontWeight::SEMIBOLD).child(title.to_string()))
        .child(div().text_size(px(13.)).text_color(c.text_secondary).child(body.to_string()))
        .when(clear, |d| {
            d.child(
                div()
                    .id("clear-search")
                    .mt(px(6.))
                    .px(px(12.))
                    .h(px(28.))
                    .flex()
                    .items_center()
                    .rounded(px(6.))
                    .border_1()
                    .border_color(c.border_control)
                    .cursor_pointer()
                    .text_size(px(12.))
                    .child("Clear search")
                    .on_click(|_, _, cx| with_ctl(cx, |c| c.clear_search())),
            )
        })
}

fn hint_bar(ctl: &Controller, c: &Colors, cx: &App) -> impl IntoElement + use<> {
    let primary = if cfg!(target_os = "macos") { "⌘" } else { "Ctrl" };
    let notice = ctl.notice.clone();
    div()
        .h(px(20.))
        .flex_none()
        .px(px(4.))
        .flex()
        .items_center()
        .gap(px(16.))
        .child(hint(&["←", "→"], "Select", cx))
        .child(hint(&["Enter"], "Copy & close", cx))
        .child(hint(&[primary, "C"], "Copy", cx))
        .child(hint(&[primary, "P"], "Pin", cx))
        .child(hint(&[primary, "S"], "Stack", cx))
        .child(hint(&["Shift", "F10"], "Menu", cx))
        .child(hint(&["Esc"], "Close", cx))
        .child(div().flex_1())
        .children(notice.map(|n| div().text_size(px(12.)).text_color(c.text_secondary).child(n)))
}

fn context_menu(menu: &Menu, ctl: &Controller, c: &Colors, cx: &App) -> impl IntoElement + use<> {
    let mut list = div()
        .id("menu")
        .w(px(232.))
        .py(px(4.))
        .flex()
        .flex_col()
        .rounded(px(10.))
        .bg(c.elevated)
        .border_1()
        .border_color(c.border_subtle)
        .shadow_lg()
        .on_mouse_down_out(|_, _, cx| with_ctl(cx, |c| c.close_menu()));
    let primary = if cfg!(target_os = "macos") { "⌘" } else { "Ctrl+" };
    for (i, row) in menu.rows.iter().copied().enumerate() {
        if row == MenuRow::Sep {
            list = list.child(menu_separator(cx));
            continue;
        }
        let shortcut = row.shortcut().map(|s| s.replace("primary+", primary));
        let label = if row == MenuRow::MoveToBoard { format!("{} ›", row.label()) } else { row.label().to_string() };
        list = list.child(
            menu_item(SharedString::from(format!("menu-{}", row.id())), label, shortcut, menu.highlighted == Some(i), row == MenuRow::Delete, cx)
                .on_click(move |_, _, cx| with_ctl(cx, |c| c.activate_row(row))),
        );
    }
    let mut container = div().flex().items_start().gap(px(4.)).child(list);
    if menu.submenu {
        let mut sub = div()
            .id("submenu")
            .w(px(200.))
            .py(px(4.))
            .flex()
            .flex_col()
            .rounded(px(10.))
            .bg(c.elevated)
            .border_1()
            .border_color(c.border_subtle)
            .shadow_lg();
        let current = ctl.current_board().map(str::to_owned);
        for (i, board) in ctl.app.store.pinboards.iter().enumerate() {
            let label = if current.as_deref() == Some(board.id.as_str()) { format!("{} (current)", board.name) } else { board.name.clone() };
            sub = sub.child(
                menu_item(SharedString::from(format!("sub-{}", board.id)), label, None, menu.sub_highlighted == Some(i), false, cx)
                    .on_click(move |_, _, cx| with_ctl(cx, |c| c.activate_board_choice(i))),
            );
        }
        let n = ctl.app.store.pinboards.len();
        if n > 0 {
            sub = sub.child(menu_separator(cx));
        }
        sub = sub.child(
            menu_item("sub-new", "New board…", None, menu.sub_highlighted == Some(n), false, cx)
                .on_click(move |_, _, cx| with_ctl(cx, |c| c.activate_board_choice(n))),
        );
        container = container.child(sub);
    }
    deferred(anchored().position(point(px(menu.position.0), px(menu.position.1))).snap_to_window_with_margin(px(8.)).child(container))
        .with_priority(1)
}

fn stack_panel(ctl: &Controller, c: &Colors, cx: &App) -> impl IntoElement + use<> {
    let lifo = ctl.app.settings().stack_direction == "lifo";
    let mut items = ctl.app.store.stack_items();
    if lifo {
        items.reverse();
    }
    let direction = ctl.app.settings().stack_direction.clone();
    div()
        .w(px(260.))
        .flex_none()
        .h_full()
        .flex()
        .flex_col()
        .gap(px(8.))
        .p(px(12.))
        .rounded(px(INNER_RADIUS)).bg(glass_fill(c, 0.05))
        .border_1()
        .border_color(c.border_subtle)
        .child(
            div()
                .flex()
                .justify_between()
                .items_center()
                .child(div().text_size(px(13.)).font_weight(gpui::FontWeight::SEMIBOLD).child(format!("Paste stack · {}", items.len())))
                .child(clipdeck_ui::segmented("stack-dir", &[("fifo", "FIFO"), ("lifo", "LIFO")], &direction, cx, |seg, value| {
                    let value = value.to_string();
                    seg.on_click(move |_, _, cx| {
                        let model = crate::app::model(cx);
                        let mut settings = model.read(cx).ctl.app.settings().clone();
                        if settings.stack_direction != value {
                            settings.stack_direction = value.clone();
                            dispatch(AppEvent::ApplySettings { settings: Box::new(settings) }, cx);
                        }
                    })
                })),
        )
        .child(
            div().id("stack-list").flex_1().overflow_y_scroll().flex().flex_col().gap(px(4.)).children(items.into_iter().enumerate().map(|(i, item)| {
                let id = item.id.clone();
                div()
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .px(px(8.))
                    .h(px(30.))
                    .rounded(px(6.))
                    .bg(c.raised)
                    .text_size(px(12.))
                    .child(div().w(px(16.)).text_color(c.text_tertiary).child((i + 1).to_string()))
                    .child(div().flex_1().overflow_hidden().whitespace_nowrap().text_ellipsis().child(crate::tray::label(&item.title, &item.preview)))
                    .child(
                        div()
                            .id(SharedString::from(format!("unstack-{}", item.id)))
                            .cursor_pointer()
                            .text_color(c.text_tertiary)
                            .hover(|s| s.text_color(c.danger))
                            .child("×")
                            .on_click(move |_, _, cx| dispatch(AppEvent::StackUnstack { id: id.clone() }, cx)),
                    )
            })),
        )
        .child(
            div()
                .flex()
                .gap(px(8.))
                .child(button("stack-pop", "Pop next", ButtonKind::Primary, cx).flex_1().on_click(|_, _, cx| dispatch(AppEvent::StackPop, cx)))
                .child(button("stack-clear", "Clear", ButtonKind::Secondary, cx).on_click(|_, _, cx| dispatch(AppEvent::StackClear, cx))),
        )
        .child(div().text_size(px(11.)).text_color(c.text_tertiary).child("Pop copies the next clip, then removes it"))
}

fn privacy_prompt(ctl: &Controller, c: &Colors, cx: &App) -> impl IntoElement + use<> {
    let busy = ctl.privacy_busy;
    div()
        .size_full()
        .flex()
        .items_center()
        .justify_center()
        .child(
            div()
                .w(px(520.))
                .p(px(24.))
                .flex()
                .flex_col()
                .gap(px(14.))
                .rounded(px(14.))
                .bg(c.elevated)
                .border_1()
                .border_color(c.border_subtle)
                .child(div().text_size(px(18.)).font_weight(gpui::FontWeight::SEMIBOLD).child("How should ClipDeck store your history?"))
                .child(div().text_size(px(13.)).text_color(c.text_secondary).child(
                    "Encrypted storage keeps the history key in your system keyring. Nothing is recorded until you choose.",
                ))
                .children(ctl.privacy_error.clone().map(|e| div().text_size(px(12.)).text_color(c.danger).child(e)))
                .child(
                    div()
                        .flex()
                        .justify_end()
                        .gap(px(8.))
                        .child(button("choose-plain", "Store unencrypted", ButtonKind::Secondary, cx).when(!busy, |b| {
                            b.on_click(|_, _, cx| dispatch(AppEvent::ConfigureEncryption { enabled: false }, cx))
                        }))
                        .child(button("choose-encrypted", if busy { "Preparing…" } else { "Encrypt history" }, ButtonKind::Primary, cx).when(!busy, |b| {
                            b.on_click(|_, _, cx| dispatch(AppEvent::ConfigureEncryption { enabled: true }, cx))
                        })),
                ),
        )
}

fn dump_text_stage() -> Option<String> {
    std::env::var_os("CLIPDECK_DUMP_UI")?;
    std::env::var("CLIPDECK_DUMP_TEXT").ok()
}

/// Keys the platform input handler must receive as text (§13.4): printable
/// characters without command modifiers, and every key while an IME
/// composition is open. The key handler lets these propagate.
pub(crate) fn is_text_input_key(surface: &mut clipdeck_ui::TextSurface, keystroke: &gpui::Keystroke) -> bool {
    let Some((_, field)) = surface.focused_field() else { return false };
    if field.marked.is_some() {
        return true;
    }
    let m = &keystroke.modifiers;
    !(m.control || m.platform || m.alt || m.function)
        && keystroke.key_char.as_deref().is_some_and(|c| !c.is_empty() && !c.chars().any(char::is_control))
}

/// The overlay has no window-manager title bar; this red button closes it
/// (hides the overlay, like Esc).
fn close_button(c: &Colors) -> impl IntoElement {
    let (soft, danger, on) = (c.danger_soft, c.danger, c.on_accent);
    div()
        .id("overlay-close")
        .flex_none()
        .size(px(38.))
        .rounded(px(INNER_RADIUS))
        .flex()
        .items_center()
        .justify_center()
        .bg(soft)
        .text_color(danger)
        .text_size(px(16.))
        .cursor_pointer()
        .hover(move |s| s.bg(danger).text_color(on))
        .child("×")
        .on_click(|_, _, cx| with_ctl(cx, |c| c.hide()))
}

/// Panel tint opacity. Where the platform blurs what is behind the window
/// (macOS, Windows, KDE) the panel is lighter glass; GNOME/X11 cannot blur,
/// so a denser tint keeps text legible over busy windows.
pub fn glass_alpha() -> f32 {
    if cfg!(any(target_os = "macos", target_os = "windows")) { 0.74 } else { 0.88 }
}

/// Translucent fill that reads as a lighter layer of the same glass in both
/// themes (white on dark, black on light).
fn glass_fill(c: &Colors, alpha: f32) -> gpui::Hsla {
    let base = if c.canvas.l < 0.5 { gpui::white() } else { gpui::black() };
    base.opacity(alpha)
}

/// The hairline that catches light on the glass edge.
fn glass_edge(c: &Colors) -> gpui::Hsla {
    glass_fill(c, 0.10)
}

/// Readable text on a color swatch.
fn on_swatch(swatch: Option<gpui::Rgba>) -> gpui::Hsla {
    match swatch {
        Some(s) if 0.2126 * s.r + 0.7152 * s.g + 0.0722 * s.b > 0.55 => gpui::black().opacity(0.85),
        Some(_) => gpui::white(),
        None => gpui::white().opacity(0.85),
    }
}

/// A view or board pill with its count badge.
fn pill(id: SharedString, name: SharedString, count: usize, active: bool, dot: Option<gpui::Hsla>, c: &Colors) -> gpui::Stateful<gpui::Div> {
    let (fg, badge) = if active { (c.on_accent, gpui::black().opacity(0.22)) } else { (c.text, glass_fill(c, 0.08)) };
    div()
        .id(id)
        .flex_none()
        .h(px(28.))
        .pl(px(10.))
        .pr(px(5.))
        .flex()
        .items_center()
        .gap(px(6.))
        .rounded_full()
        .text_size(px(12.))
        .cursor_pointer()
        .when(active, |d| d.bg(c.accent))
        .when(!active, |d| d.bg(glass_fill(c, 0.06)).hover(|s| s.bg(glass_fill(c, 0.12))))
        .text_color(fg)
        .when_some(dot, |d, dot| d.child(div().size(px(7.)).rounded_full().bg(dot)))
        .child(div().max_w(px(140.)).overflow_hidden().whitespace_nowrap().text_ellipsis().child(name))
        .child(div().px(px(6.)).rounded_full().bg(badge).text_size(px(10.)).font_weight(gpui::FontWeight::SEMIBOLD).child(count.to_string()))
}

fn glass_button(id: &'static str, text: SharedString, active: bool, dot: Option<gpui::Hsla>, c: &Colors) -> gpui::Stateful<gpui::Div> {
    div()
        .id(id)
        .flex_none()
        .h(px(28.))
        .px(px(10.))
        .flex()
        .items_center()
        .gap(px(6.))
        .rounded(px(10.))
        .text_size(px(12.))
        .cursor_pointer()
        .when(active, |d| d.bg(c.accent_soft).text_color(c.accent))
        .when(!active, |d| d.bg(glass_fill(c, 0.06)).text_color(c.text_secondary).hover(|s| s.bg(glass_fill(c, 0.12)).text_color(c.text)))
        .when_some(dot, |d, dot| d.child(div().size(px(7.)).rounded_full().bg(dot)))
        .child(text)
}

fn link(id: &'static str, text: &'static str, hover: gpui::Hsla, c: &Colors) -> gpui::Stateful<gpui::Div> {
    div().id(id).flex_none().text_size(px(11.)).text_color(c.text_tertiary).cursor_pointer().hover(move |s| s.text_color(hover)).child(text)
}
