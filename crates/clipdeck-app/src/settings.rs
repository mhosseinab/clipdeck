//! Settings window (Figma "Settings" sections). Edits change the draft held
//! by the controller; Save commits it, Revert discards it, Back returns to
//! the overlay keeping it. Encryption changes act immediately (they restart).

use crate::app::{close_settings, dispatch, with_ctl, Model};
use crate::controller::Controller;
use clipdeck_core::{Hook, Settings};
use clipdeck_daemon::events::AppEvent;
use clipdeck_theme::{colors, Colors};
use clipdeck_ui::surface::{input, label, root_handlers};
use clipdeck_ui::{button, hint, segmented, toggle, ButtonKind, TextHost, TextMenuRow, TextSurface};
use gpui::{div, prelude::*, px, AnyElement, App, Context, Entity, FocusHandle, KeyDownEvent, PathPromptOptions, SharedString, Window};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Section { General, Shortcuts, Privacy, Storage, Paste, Hooks, Sync, About }

impl Section {
    const ALL: [Section; 8] = [Section::General, Section::Shortcuts, Section::Privacy, Section::Storage, Section::Paste, Section::Hooks, Section::Sync, Section::About];

    fn label(self) -> &'static str {
        match self {
            Section::General => "General",
            Section::Shortcuts => "Shortcuts",
            Section::Privacy => "Privacy",
            Section::Storage => "Storage",
            Section::Paste => "Paste",
            Section::Hooks => "Hooks",
            Section::Sync => "Sync",
            Section::About => "About",
        }
    }
}

/// Text inputs in Settings.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Field { ExcludedApp, PlainApp, HookCommand, SyncDir }

impl Field {
    fn owner(self) -> &'static str {
        match self {
            Field::ExcludedApp => "excluded",
            Field::PlainApp => "plain",
            Field::HookCommand => "hook",
            Field::SyncDir => "sync",
        }
    }

    fn from_owner(owner: &str) -> Option<Field> {
        [Field::ExcludedApp, Field::PlainApp, Field::HookCommand, Field::SyncDir].into_iter().find(|f| f.owner() == owner)
    }
}

clipdeck_ui::impl_text_input!(SettingsView);

impl clipdeck_ui::TextHostRef for SettingsView {
    fn surface_ref(&self) -> &TextSurface {
        &self.text
    }
}

impl TextHost for SettingsView {
    fn surface(&mut self) -> &mut TextSurface {
        &mut self.text
    }

    fn text_focus(&self) -> FocusHandle {
        self.focus.clone()
    }

    fn field_changed(&mut self, _owner: &str, _cx: &mut Context<Self>) {}

    fn write_clipboard(&mut self, text: String, cx: &mut Context<Self>) {
        with_ctl(cx, |c| c.copy_text(text));
    }
}

pub struct SettingsView {
    model: Entity<Model>,
    focus: FocusHandle,
    section: Section,
    /// Settings inputs and their selection (§13.4).
    text: TextSurface,
    hook_event: String,
    recording: bool,
    _subscriptions: Vec<gpui::Subscription>,
}

/// Converts a recorded keystroke into the canonical accelerator (§10) through
/// the contract's own recorder: the GPUI key name becomes the physical code
/// vocabulary `clipdeck_core::record_accel` defines.
pub fn accelerator(keystroke: &gpui::Keystroke) -> Option<String> {
    let m = &keystroke.modifiers;
    let key = keystroke.key.as_str();
    let code = match key {
        k if k.len() == 1 && k.as_bytes()[0].is_ascii_alphabetic() => format!("Key{}", k.to_ascii_uppercase()),
        k if k.len() == 1 && k.as_bytes()[0].is_ascii_digit() => format!("Digit{k}"),
        k if k.len() > 1 && k.starts_with('f') && k[1..].parse::<u8>().is_ok() => k.to_ascii_uppercase(),
        "up" => "ArrowUp".into(),
        "down" => "ArrowDown".into(),
        "left" => "ArrowLeft".into(),
        "right" => "ArrowRight".into(),
        "space" => "Space".into(),
        "enter" => "Enter".into(),
        "escape" => "Escape".into(),
        "tab" => "Tab".into(),
        "backspace" => "Backspace".into(),
        "delete" => "Delete".into(),
        "," => "Comma".into(),
        "." => "Period".into(),
        "/" => "Slash".into(),
        "\\" => "Backslash".into(),
        "-" => "Minus".into(),
        "=" => "Equal".into(),
        ";" => "Semicolon".into(),
        "'" => "Quote".into(),
        "`" => "Backquote".into(),
        "[" => "BracketLeft".into(),
        "]" => "BracketRight".into(),
        _ => return None,
    };
    clipdeck_core::record_accel(&clipdeck_core::KeyPress { ctrl: m.control, meta: m.platform, alt: m.alt, shift: m.shift, code })
}

impl SettingsView {
    pub fn new(model: Entity<Model>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let subscriptions = vec![
            cx.observe(&model, |_, _, cx| cx.notify()),
            {
                let id = window.window_handle().window_id();
                cx.on_release(move |view: &mut Self, cx| {
                    // Closing mid-recording must restore the global shortcut.
                    let restore = view.recording;
                    cx.defer(move |cx| {
                        if restore {
                            with_ctl(cx, |ctl| ctl.suspend_shortcut(false));
                        }
                        crate::app::settings_closed(id, cx)
                    })
                })
            },
            cx.observe_window_appearance(window, |_, _, cx| crate::app::process_commands(cx)),
        ];
        let section = std::env::var_os("CLIPDECK_DUMP_UI")
            .and_then(|_| std::env::var("CLIPDECK_DUMP_SECTION").ok())
            .and_then(|name| Section::ALL.into_iter().find(|s| s.label().eq_ignore_ascii_case(&name)))
            .unwrap_or(Section::General);
        Self { model, focus: cx.focus_handle(), section, text: TextSurface::default(), hook_event: "copy".into(), recording: false, _subscriptions: subscriptions }
    }

    pub fn focus(&self, window: &mut Window, cx: &mut App) {
        window.focus(&self.focus, cx);
    }

    fn ctl<'a>(&self, cx: &'a App) -> &'a Controller {
        &self.model.read(cx).ctl
    }

    fn draft<'a>(&self, cx: &'a App) -> Settings {
        let ctl = self.ctl(cx);
        ctl.draft.clone().unwrap_or_else(|| ctl.app.settings().clone())
    }

    fn edit_draft(cx: &mut App, f: impl FnOnce(&mut Settings)) {
        with_ctl(cx, |ctl| {
            let mut draft = ctl.draft.clone().unwrap_or_else(|| ctl.app.settings().clone());
            f(&mut draft);
            ctl.draft = Some(draft);
        });
    }

    fn set_recording(&mut self, recording: bool, cx: &mut App) {
        if self.recording != recording {
            self.recording = recording;
            with_ctl(cx, |ctl| ctl.suspend_shortcut(recording));
        }
    }

    fn key_down(&mut self, event: &KeyDownEvent, _window: &mut Window, cx: &mut Context<Self>) {
        let keystroke = &event.keystroke;
        let key = crate::logic::fixture_key_name(&keystroke.key);
        let mods = crate::logic::Mods::default();
        if self.recording {
            cx.stop_propagation();
            if crate::logic::route_key(crate::logic::KeyContext::Recording, &key, mods) == Some(crate::logic::KeyAction::RecordCancel) {
                self.set_recording(false, cx);
            } else if let Some(accel) = accelerator(keystroke) {
                self.set_recording(false, cx);
                Self::edit_draft(cx, |d| d.shortcut = accel);
            }
            cx.notify();
            return;
        }
        if self.text.menu.is_some() && key == "Escape" {
            cx.stop_propagation();
            self.text.menu = None;
            cx.notify();
            return;
        }
        if crate::overlay::is_text_input_key(&mut self.text, keystroke) {
            return;
        }
        if let Some((owner, _)) = self.text.focused_field() {
            cx.stop_propagation();
            let primary = if cfg!(target_os = "macos") { keystroke.modifiers.platform } else { keystroke.modifiers.control };
            let text_mods = crate::logic::Mods { primary, shift: keystroke.modifiers.shift };
            use crate::logic::KeyAction as A;
            let row = match crate::logic::route_key(crate::logic::KeyContext::Text, &key, text_mods) {
                Some(A::CopySelection) => Some(TextMenuRow::Copy),
                Some(A::CutSelection) => Some(TextMenuRow::Cut),
                Some(A::Paste) => Some(TextMenuRow::Paste),
                Some(A::SelectAll) => Some(TextMenuRow::SelectAll),
                _ => None,
            };
            if let Some(row) = row {
                clipdeck_ui::surface::apply_action(self, row, cx);
                return;
            }
            match key.as_str() {
                "Escape" => self.text.focused = None,
                "Enter" => {
                    let value = self.text.fields.get(&owner).map(|f| f.text.trim().to_string()).unwrap_or_default();
                    self.text.focused = None;
                    if let Some(field) = Field::from_owner(&owner) {
                        if field != Field::SyncDir {
                            self.text.fields.remove(&owner);
                        }
                        self.commit_field(field, value, cx);
                    }
                }
                _ => {
                    if let Some(f) = self.text.fields.get_mut(&owner) {
                        f.handle(keystroke);
                    }
                }
            }
            cx.notify();
            return;
        }
        if crate::logic::route_key(crate::logic::KeyContext::Settings, &key, mods) == Some(crate::logic::KeyAction::SettingsBack) {
            cx.stop_propagation();
            cx.defer(close_settings);
        }
    }

    fn commit_field(&mut self, field: Field, value: String, cx: &mut Context<Self>) {
        let event = self.hook_event.clone();
        Self::edit_draft(cx, move |d| match field {
            Field::ExcludedApp if !value.is_empty() && !d.excluded_apps.contains(&value) => d.excluded_apps.push(value),
            Field::PlainApp if !value.is_empty() && !d.plain_text_apps.contains(&value) => d.plain_text_apps.push(value),
            Field::HookCommand if !value.is_empty() => d.hooks.push(Hook { event, command: value }),
            Field::SyncDir => d.sync_directory = value,
            _ => {}
        });
    }

    fn input(&mut self, id: &'static str, field: Field, initial: &str, placeholder: &str, c: &Colors, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let owner = field.owner();
        let focused = self.text.focused.as_deref() == Some(owner);
        if !focused {
            self.text.sync_field(owner, initial, false);
        }
        let inner = input(self, owner, placeholder, cx).overflow_hidden().whitespace_nowrap();
        div()
            .id(id)
            .flex_1()
            .min_w_0()
            .px(px(10.))
            .py(px(6.))
            .rounded(px(6.))
            .bg(c.editor)
            .border_1()
            .border_color(if focused { c.border_focus } else { c.border_control })
            .text_size(px(13.))
            .child(inner)
    }
}

fn row(title: &str, detail: &str, control: impl IntoElement, c: &Colors) -> impl IntoElement {
    div()
        .py(px(12.))
        .flex()
        .items_center()
        .justify_between()
        .gap(px(24.))
        .border_b_1()
        .border_color(c.border_subtle)
        .child(
            div()
                .flex_1()
                .min_w_0()
                .flex()
                .flex_col()
                .gap(px(2.))
                .child(div().text_size(px(13.)).child(title.to_string()))
                .when(!detail.is_empty(), |d| d.child(div().text_size(px(12.)).text_color(c.text_tertiary).child(detail.to_string()))),
        )
        .child(div().flex_none().child(control))
}

fn draft_toggle(id: &'static str, on: bool, enabled: bool, set: fn(&mut Settings, bool), cx: &App) -> impl IntoElement + use<> {
    toggle(id, on, enabled, cx).when(enabled, |t| t.on_click(move |_, _, cx| SettingsView::edit_draft(cx, |d| set(d, !on))))
}

fn list(items: &[String], id: &'static str, remove: fn(&mut Settings, usize), c: &Colors) -> impl IntoElement {
    div().flex().flex_col().gap(px(4.)).children(items.iter().enumerate().map(|(i, value)| {
        div()
            .flex()
            .items_center()
            .justify_between()
            .px(px(10.))
            .h(px(28.))
            .rounded(px(6.))
            .bg(c.raised)
            .text_size(px(12.))
            .child(value.clone())
            .child(
                div()
                    .id(SharedString::from(format!("{id}-{i}")))
                    .cursor_pointer()
                    .text_color(c.text_tertiary)
                    .hover(|s| s.text_color(c.danger))
                    .child("Remove")
                    .on_click(move |_, _, cx| SettingsView::edit_draft(cx, |d| remove(d, i))),
            )
    }))
}

impl Render for SettingsView {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let c = colors(cx);
        let dirty = self.ctl(cx).draft_dirty();
        let notice = self.ctl(cx).notice.clone();
        let nav = div()
            .w(px(200.))
            .flex_none()
            .h_full()
            .p(px(12.))
            .flex()
            .flex_col()
            .gap(px(2.))
            .bg(c.surface)
            .border_r_1()
            .border_color(c.border_subtle)
            .children(Section::ALL.into_iter().map(|section| {
                let active = self.section == section;
                div()
                    .id(SharedString::from(format!("section-{section:?}")))
                    .h(px(30.))
                    .px(px(10.))
                    .flex()
                    .items_center()
                    .rounded(px(6.))
                    .text_size(px(13.))
                    .cursor_pointer()
                    .when(active, |d| d.bg(c.accent_soft).text_color(c.text))
                    .when(!active, |d| d.text_color(c.text_secondary).hover(|s| s.bg(c.raised)))
                    .child(section.label())
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.section = section;
                        this.text.focused = None;
                        this.text.menu = None;
                        this.set_recording(false, cx);
                        cx.notify();
                    }))
            }));
        let body = self.section_body(&c, cx);
        let footer = div()
            .h(px(56.))
            .flex_none()
            .px(px(20.))
            .flex()
            .items_center()
            .gap(px(8.))
            .border_t_1()
            .border_color(c.border_subtle)
            .child(button("settings-back", "Back", ButtonKind::Secondary, cx).on_click(|_, _, cx| cx.defer(close_settings)))
            .child(div().flex_1().text_size(px(12.)).text_color(c.text_secondary).children(notice))
            .when(dirty, |d| d.child(div().text_size(px(12.)).text_color(c.text_tertiary).child("Unsaved changes")))
            .child(button("settings-revert", "Revert", ButtonKind::Secondary, cx).when(!dirty, |b| b.opacity(0.5)).when(dirty, |b| {
                b.on_click(|_, _, cx| with_ctl(cx, |c| c.settings_revert()))
            }))
            .child(button("settings-save", "Save", ButtonKind::Primary, cx).when(!dirty, |b| b.opacity(0.5)).when(dirty, |b| {
                b.on_click(|_, _, cx| with_ctl(cx, |c| c.settings_save()))
            }));
        self.text.begin_frame();
        let menu = clipdeck_ui::surface::menu(self, cx);
        let root = div()
            .id("settings")
            .track_focus(&self.focus)
            .on_key_down(cx.listener(Self::key_down))
            .size_full()
            .flex()
            .bg(c.canvas)
            .text_color(c.text)
            .font(clipdeck_theme::ui_font())
            .child(nav)
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .child(
                        div()
                            .id("settings-body")
                            .flex_1()
                            .overflow_y_scroll()
                            .px(px(28.))
                            .py(px(20.))
                            .child(div().pb(px(8.)).text_size(px(20.)).font_weight(gpui::FontWeight::SEMIBOLD).child(self.section.label()))
                            .child(body),
                    )
                    .child(footer),
            );
        root_handlers(root, cx).children(menu)
    }
}

impl SettingsView {
    fn section_body(&mut self, c: &Colors, cx: &mut Context<Self>) -> AnyElement {
        let d = self.draft(cx);
        let ctl = self.ctl(cx);
        let encrypted = ctl.app.privacy.encrypted;
        let col = div().flex().flex_col();
        match self.section {
            Section::General => col
                .child(row("Appearance", "System follows your OS light or dark mode.", segmented("theme", &[("dark", "Dark"), ("light", "Light"), ("system", "System")], &d.theme, cx, |seg, value| {
                    let value = value.to_string();
                    seg.on_click(move |_, _, cx| {
                        let value = value.clone();
                        SettingsView::edit_draft(cx, |d| d.theme = value)
                    })
                }), c))
                .child(row("Capture clipboard", "Record new clips into history.", draft_toggle("watch", d.watch_enabled, true, |s, v| s.watch_enabled = v, cx), c))
                .child(row("Launch at login", login_detail(), draft_toggle("login", d.launch_at_login, true, |s, v| s.launch_at_login = v, cx), c))
                .child(row("Copy sound", "", draft_toggle("sound-copy", d.sound_copy, true, |s, v| s.sound_copy = v, cx), c))
                .child(row("Paste-stack sound", "", draft_toggle("sound-paste", d.sound_paste, true, |s, v| s.sound_paste = v, cx), c))
                .into_any_element(),
            Section::Shortcuts => {
                let recording = self.recording;
                let shortcut = d.shortcut.replace("CommandOrControl", if cfg!(target_os = "macos") { "⌘" } else { "Ctrl" });
                let mut col = col.child(row(
                    "Open ClipDeck",
                    if cfg!(target_os = "linux") { "Global shortcuts work on X11. On GNOME Wayland, add a custom shortcut below." } else { "Global shortcut." },
                    div()
                        .flex()
                        .gap(px(8.))
                        .child(div().px(px(10.)).h(px(28.)).flex().items_center().rounded(px(6.)).bg(c.raised).text_size(px(12.)).child(if recording { "Press keys…".to_string() } else { shortcut }))
                        .child(button("record", if recording { "Cancel" } else { "Record" }, ButtonKind::Secondary, cx).on_click(cx.listener(|this, _, window, cx| {
                            this.set_recording(!this.recording, cx);
                            this.focus(window, cx);
                            cx.notify();
                        }))),
                    c,
                ));
                if cfg!(target_os = "linux") {
                    col = col.child(row(
                        "Desktop custom shortcut",
                        "Copy the command, then paste it into a custom shortcut in Keyboard Settings.",
                        div()
                            .flex()
                            .gap(px(8.))
                            .child(button("copy-command", "Copy command", ButtonKind::Secondary, cx).on_click(|_, _, cx| dispatch(AppEvent::CopyShortcutCommand, cx)))
                            .child(button("open-keyboard", "Keyboard Settings", ButtonKind::Secondary, cx).on_click(|_, _, cx| dispatch(AppEvent::OpenKeyboardSettings, cx))),
                        c,
                    ));
                }
                let primary = if cfg!(target_os = "macos") { "⌘" } else { "Ctrl" };
                col.child(div().pt(px(16.)).pb(px(8.)).text_size(px(12.)).text_color(c.text_tertiary).child("IN THE OVERLAY"))
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .gap(px(8.))
                            .child(hint(&["←", "→"], "Select clip", cx))
                            .child(hint(&["Enter"], "Copy and close", cx))
                            .child(hint(&["Shift", "Enter"], "Copy as plain text and close", cx))
                            .child(hint(&[primary, "C"], "Copy without closing", cx))
                            .child(hint(&[primary, "E"], "Edit", cx))
                            .child(hint(&[primary, "P"], "Pin or unpin", cx))
                            .child(hint(&[primary, "S"], "Add to or remove from stack", cx))
                            .child(hint(&["Del"], "Delete", cx))
                            .child(hint(&["Shift", "F10"], "Card menu", cx))
                            .child(hint(&["Esc"], "Close", cx)),
                    )
                    .into_any_element()
            }
            Section::Privacy => {
                let busy = ctl.privacy_busy;
                let error = ctl.privacy_error.clone();
                let input = self.input("excluded-input", Field::ExcludedApp, "", "App name or bundle id, then Enter", c, cx);
                col.child(row(
                    "Encrypt history",
                    if encrypted { "History is encrypted with a key in your system keyring." } else { "History is stored unencrypted." },
                    button("encryption", if busy { "Working…" } else if encrypted { "Turn off" } else { "Turn on" }, ButtonKind::Secondary, cx).when(!busy, |b| {
                        b.on_click(move |_, _, cx| dispatch(AppEvent::ConfigureEncryption { enabled: !encrypted }, cx))
                    }),
                    c,
                ))
                .children(error.map(|e| div().py(px(6.)).text_size(px(12.)).text_color(c.danger).child(e)))
                .child(div().text_size(px(11.)).text_color(c.text_tertiary).py(px(4.)).child("Changing encryption converts your data and restarts ClipDeck right away."))
                // Platform capabilities: Linux exposes no transient markers and
                // no screen-capture exclusion, so those controls are omitted.
                .when(!cfg!(target_os = "linux"), |col| {
                    col.child(row("Ignore transient clips", "Skip clips apps mark as temporary, such as one-time codes.", draft_toggle("transient", d.ignore_transient, true, |s, v| s.ignore_transient = v, cx), c))
                })
                .child(row("Ignore confidential clips", "Skip clips apps mark as passwords.", draft_toggle("confidential", d.ignore_confidential, true, |s, v| s.ignore_confidential = v, cx), c))
                .when(!cfg!(target_os = "linux"), |col| {
                    col.child(row("Show in screen sharing", "When off, ClipDeck's windows are hidden from screen capture and sharing.", draft_toggle("share", d.show_in_screen_share, true, |s, v| s.show_in_screen_share = v, cx), c))
                })
                .child(div().pt(px(16.)).pb(px(8.)).text_size(px(12.)).text_color(c.text_tertiary).child("IGNORED APPS"))
                .children(source_app_note().map(|note| div().pb(px(8.)).text_size(px(11.)).text_color(c.text_tertiary).child(note)))
                .child(list(&d.excluded_apps, "excluded", |s, i| { s.excluded_apps.remove(i); }, c))
                .child(div().pt(px(8.)).flex().child(input))
                .into_any_element()
            }
            Section::Storage => {
                let counts = ctl.counts.clone();
                let max = d.max_items.to_string();
                col.child(row("History limit", "Older unpinned clips are removed past this count.", segmented("max", &[("500", "500"), ("1000", "1,000"), ("5000", "5,000"), ("10000", "10,000")], &max, cx, |seg, value| {
                    let value: u32 = value.parse().unwrap_or(5000);
                    seg.on_click(move |_, _, cx| SettingsView::edit_draft(cx, |d| d.max_items = value))
                }), c))
                .child(row("Stored clips", &format!("{} clips, {} pinned, {} boards", counts.all, counts.pinned, counts.boards.len()), div(), c))
                .child(row(
                    "Export history",
                    "Writes a JSON file. Exports are never encrypted.",
                    button("export", "Export…", ButtonKind::Secondary, cx).on_click(|_, _, cx| {
                        let answer = cx.prompt_for_new_path(&crate::app::dirs_home(), Some("clipdeck-export.json"));
                        cx.spawn(async move |cx| {
                            if let Ok(Ok(Some(path))) = answer.await {
                                cx.update(|cx| with_ctl(cx, |c| c.export_to(&path)));
                            }
                        })
                        .detach();
                    }),
                    c,
                ))
                .child(row(
                    "Import history",
                    "Adds clips from a ClipDeck JSON export.",
                    button("import", "Import…", ButtonKind::Secondary, cx).on_click(|_, _, cx| {
                        let answer = cx.prompt_for_paths(PathPromptOptions { files: true, directories: false, multiple: false, prompt: Some("Import".into()) });
                        cx.spawn(async move |cx| {
                            if let Ok(Ok(Some(paths))) = answer.await {
                                if let Some(path) = paths.into_iter().next() {
                                    cx.update(|cx| with_ctl(cx, |c| c.import_from(&path)));
                                }
                            }
                        })
                        .detach();
                    }),
                    c,
                ))
                .into_any_element()
            }
            Section::Paste => {
                let input = self.input("plain-input", Field::PlainApp, "", "App name, then Enter", c, cx);
                col.child(row("Always copy as plain text", "Strip formatting from rich text.", draft_toggle("plain", d.paste_as_plain_text, true, |s, v| s.paste_as_plain_text = v, cx), c))
                    .child(row("Paste stack order", "First in first out, or last in first out.", segmented("stackdir", &[("fifo", "FIFO"), ("lifo", "LIFO")], &d.stack_direction, cx, |seg, value| {
                        let value = value.to_string();
                        seg.on_click(move |_, _, cx| {
                            let value = value.clone();
                            SettingsView::edit_draft(cx, |d| d.stack_direction = value)
                        })
                    }), c))
                    .child(row("Show site icons", "Link cards fetch the site's icon (favicon). Off: no network requests.", draft_toggle("previews", d.generate_link_previews, true, |s, v| s.generate_link_previews = v, cx), c))
                    .child(div().pt(px(16.)).pb(px(8.)).text_size(px(12.)).text_color(c.text_tertiary).child("PLAIN TEXT APPS"))
                    .child(div().pb(px(8.)).text_size(px(11.)).text_color(c.text_tertiary).child("Copies are plain text when the app you were in before opening ClipDeck matches one of these."))
                    .child(list(&d.plain_text_apps, "plain", |s, i| { s.plain_text_apps.remove(i); }, c))
                    .child(div().pt(px(8.)).flex().child(input))
                    .child(div().pt(px(12.)).text_size(px(11.)).text_color(c.text_tertiary).child("ClipDeck copies to the clipboard; paste with your usual shortcut."))
                    .into_any_element()
            }
            Section::Hooks => {
                let event = self.hook_event.clone();
                let input = self.input("hook-input", Field::HookCommand, "", "Command, then Enter (clip text on stdin)", c, cx);
                let hooks = d.hooks.clone();
                col.child(div().pb(px(12.)).text_size(px(12.)).text_color(c.text_secondary).child(hook_detail()))
                    .child(div().flex().flex_col().gap(px(4.)).children(hooks.iter().enumerate().map(|(i, hook)| {
                        div()
                            .flex()
                            .items_center()
                            .gap(px(10.))
                            .px(px(10.))
                            .h(px(30.))
                            .rounded(px(6.))
                            .bg(c.raised)
                            .text_size(px(12.))
                            .child(div().w(px(60.)).text_color(c.accent).child(hook.event.clone()))
                            .child(div().flex_1().font_family("monospace").overflow_hidden().whitespace_nowrap().text_ellipsis().child(hook.command.clone()))
                            .child(
                                div()
                                    .id(SharedString::from(format!("hook-{i}")))
                                    .cursor_pointer()
                                    .text_color(c.text_tertiary)
                                    .hover(|s| s.text_color(c.danger))
                                    .child("Remove")
                                    .on_click(move |_, _, cx| SettingsView::edit_draft(cx, |d| { d.hooks.remove(i); })),
                            )
                    })))
                    .child(
                        div()
                            .pt(px(10.))
                            .flex()
                            .items_center()
                            .gap(px(8.))
                            .child(segmented("hook-event", &[("copy", "On copy"), ("paste", "On stack paste")], &event, cx, |seg, value| {
                                let value = value.to_string();
                                seg.on_click(cx.listener(move |this, _, _, cx| {
                                    this.hook_event = value.clone();
                                    cx.notify();
                                }))
                            }))
                            .child(input),
                    )
                    .into_any_element()
            }
            Section::Sync => {
                let input = self.input("sync-input", Field::SyncDir, &d.sync_directory, "Folder path, then Enter (empty turns sync off)", c, cx);
                col.child(div().pb(px(12.)).text_size(px(12.)).text_color(c.text_secondary).child(
                    "ClipDeck appends new clips as JSON lines to a file in this folder, for your own sync tool to carry.",
                ))
                .child(if encrypted {
                    div().text_size(px(12.)).text_color(c.danger).child("Sync is off while history is encrypted, so plaintext never leaves the profile.").into_any_element()
                } else {
                    div().flex().child(input).into_any_element()
                })
                .into_any_element()
            }
            Section::About => col
                .gap(px(8.))
                .child(div().text_size(px(15.)).child(format!("ClipDeck {}", clipdeck_daemon::VERSION)))
                .child(div().text_size(px(12.)).text_color(c.text_secondary).child("A clipboard manager for Linux, macOS and Windows. MIT licensed."))
                .child({
                    let path = format!("Profile: {}", ctl.app.profile_path().display());
                    div().text_size(px(12.)).text_color(c.text_secondary).child(label(self, "about-profile".into(), path, cx))
                })
                .child(button("source", "Source code", ButtonKind::Secondary, cx).w(px(140.)).on_click(|_, _, _| {
                    clipdeck_daemon::platform::open_url("https://github.com/mhosseinab/clipdeck").ok();
                }))
                .into_any_element(),
        }
    }
}

fn login_detail() -> &'static str {
    if cfg!(target_os = "macos") {
        "Adds a LaunchAgent for your user."
    } else if cfg!(target_os = "windows") {
        "Adds ClipDeck to your user's startup programs."
    } else {
        "Adds an autostart entry for your desktop session."
    }
}

/// Linux can only name X11 apps (XWayland included); clips copied from
/// native Wayland apps have no source app, so app rules cannot match them.
fn source_app_note() -> Option<&'static str> {
    (cfg!(target_os = "linux") && std::env::var_os("WAYLAND_DISPLAY").is_some())
        .then_some("App rules match X11 apps only. Clips copied from native Wayland apps have no source app and are always recorded.")
}

fn hook_detail() -> &'static str {
    if cfg!(target_os = "windows") {
        "Hooks run through cmd /C with the clip text on standard input."
    } else {
        "Hooks run through sh -c with the clip text on standard input."
    }
}

#[cfg(test)]
mod tests {
    use super::accelerator;
    use gpui::{Keystroke, Modifiers};

    #[test]
    fn accelerators_follow_the_contract_order() {
        let mut k = Keystroke { key: "v".into(), ..Default::default() };
        k.modifiers = Modifiers { shift: true, platform: cfg!(target_os = "macos"), control: !cfg!(target_os = "macos"), ..Default::default() };
        assert_eq!(accelerator(&k).as_deref(), Some("CommandOrControl+Shift+V"));
    }

    #[test]
    fn every_key_the_hotkey_thread_accepts_can_be_recorded() {
        let primary = Modifiers { platform: cfg!(target_os = "macos"), control: !cfg!(target_os = "macos"), ..Default::default() };
        let with_alt = Modifiers { alt: true, ..primary };
        for (key, mods, expected) in [
            ("up", with_alt, "CommandOrControl+Alt+Up"),
            ("`", primary, "CommandOrControl+Backquote"),
            ("enter", with_alt, "CommandOrControl+Alt+Enter"),
            ("V", primary, "CommandOrControl+V"),
            ("f9", primary, "CommandOrControl+F9"),
        ] {
            let k = Keystroke { key: key.into(), modifiers: mods, ..Default::default() };
            let accel = accelerator(&k);
            assert_eq!(accel.as_deref(), Some(expected), "{key}");
            assert!(clipdeck_daemon::hotkey::parse_hotkey(expected).is_some(), "{expected} must register");
        }
        // §10: bare function keys record; Cmd/Super normalize to CommandOrControl.
        let f24 = Keystroke { key: "f24".into(), ..Default::default() };
        assert_eq!(accelerator(&f24).as_deref(), Some("F24"));
        assert!(clipdeck_daemon::hotkey::parse_hotkey("F24").is_some(), "F24 must register");
        let meta = Keystroke { key: "v".into(), modifiers: Modifiers { platform: true, ..Default::default() }, ..Default::default() };
        assert_eq!(accelerator(&meta).as_deref(), Some("CommandOrControl+V"));
        let escape = Keystroke { key: "escape".into(), modifiers: primary, ..Default::default() };
        assert_eq!(accelerator(&escape), None);
    }
}
