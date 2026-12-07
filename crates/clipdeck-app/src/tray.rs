//! Tray icon and menu (behavior.md §13.3). The tray only SENDS `AppEvent`s;
//! the main thread pushes a display snapshot after each model change.
//! Linux uses StatusNotifierItem through `ksni` (own D-Bus thread, no GTK).
//! macOS/Windows use `tray-icon` on the main thread (see docs/gpui-refactor-plan.md §3a).

use crate::controller::Controller;
use clipdeck_daemon::events::{AppEvent, EventLoopProxy};

/// What the tray shows; rebuilt from the controller on the main thread.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct TrayView {
    pub paused: bool,
    pub locked: bool,
    pub recent: Vec<(String, String)>,
    pub stack: Vec<(String, String)>,
}

pub fn label(title: &str, preview: &str) -> String {
    let text = if title.is_empty() { preview } else { title };
    let one_line: String = text.split_whitespace().collect::<Vec<_>>().join(" ");
    let mut short: String = one_line.chars().take(40).collect();
    if one_line.chars().count() > 40 {
        short.push('…');
    }
    short
}

impl TrayView {
    pub fn from_controller(ctl: &Controller) -> Self {
        let locked = !ctl.app.privacy.configured;
        let recent = if locked {
            vec![]
        } else {
            ctl.app.store.recent(3).into_iter().map(|i| (i.id, label(&i.title, &i.preview))).collect()
        };
        let mut stack = if locked { vec![] } else { ctl.app.store.stack_page(10) };
        if ctl.app.settings().stack_direction == "lifo" {
            stack.reverse();
        }
        TrayView {
            paused: !ctl.app.settings().watch_enabled,
            locked,
            recent,
            stack: stack.into_iter().map(|i| (i.id, label(&i.title, &i.preview))).collect(),
        }
    }

    pub fn tooltip(&self) -> &'static str {
        if self.locked {
            "ClipDeck — choose storage to start"
        } else if self.paused {
            "ClipDeck — capture paused"
        } else if !self.stack.is_empty() {
            "ClipDeck — paste stack active"
        } else {
            "ClipDeck"
        }
    }
}

/// One row of the tray menu, independent of the native menu toolkit.
#[derive(Clone, Debug, PartialEq)]
pub enum Entry {
    Item { id: String, label: String, enabled: bool },
    Check { id: String, label: String, checked: bool },
    Sub { label: String, items: Vec<Entry> },
    Separator,
}

fn entry(id: impl Into<String>, label: impl Into<String>) -> Entry {
    Entry::Item { id: id.into(), label: label.into(), enabled: true }
}

/// Builds the menu every platform shows (behavior.md §13.3).
#[cfg_attr(target_os = "linux", allow(dead_code))]
pub fn menu(view: &TrayView) -> Vec<Entry> {
    let mut items = vec![entry("show", "Open ClipDeck")];
    if !view.recent.is_empty() {
        items.push(Entry::Separator);
        items.extend(view.recent.iter().map(|(id, label)| entry(format!("copy:{id}"), label.clone())));
    }
    if !view.locked {
        items.push(Entry::Separator);
        let mut stack = vec![Entry::Item { id: "pop".into(), label: "Pop next".into(), enabled: !view.stack.is_empty() }];
        if !view.stack.is_empty() {
            stack.push(Entry::Separator);
            stack.extend(view.stack.iter().map(|(id, label)| entry(format!("copy:{id}"), label.clone())));
            stack.push(Entry::Separator);
            stack.push(entry("clear", "Clear stack"));
        }
        items.push(Entry::Sub { label: format!("Paste stack ({})", view.stack.len()), items: stack });
        items.push(Entry::Check { id: "pause".into(), label: "Pause capture".into(), checked: view.paused });
    }
    items.push(Entry::Separator);
    items.push(entry("settings", "Settings…"));
    items.push(entry("quit", "Quit"));
    items
}

/// Maps a menu id back to the single event it sends.
#[cfg_attr(target_os = "linux", allow(dead_code))]
pub fn event_for(id: &str) -> Option<AppEvent> {
    use clipdeck_daemon::events::WritePurpose;
    Some(match id {
        "show" => AppEvent::Show,
        "pop" => AppEvent::StackPop,
        "clear" => AppEvent::StackClear,
        "pause" => AppEvent::ToggleWatch,
        "settings" => AppEvent::OpenSettings,
        "quit" => AppEvent::Quit,
        _ => AppEvent::Copy { id: id.strip_prefix("copy:")?.to_string(), purpose: WritePurpose::TrayCopy },
    })
}

pub struct TrayHandle {
    #[cfg(target_os = "linux")]
    handle: ksni::Handle<linux::ClipTray>,
    #[cfg(not(target_os = "linux"))]
    native: std::cell::RefCell<Option<native::Native>>,
    #[cfg(not(target_os = "linux"))]
    events: EventLoopProxy<AppEvent>,
    last: std::cell::RefCell<TrayView>,
}

impl TrayHandle {
    /// Creates the native icon; macOS and Windows need the running main
    /// event loop, so this is called from GPUI's `run` callback.
    pub fn start(&self, ctl: &Controller) {
        #[cfg(not(target_os = "linux"))]
        {
            let view = TrayView::from_controller(ctl);
            match native::Native::new(&view, self.events.clone()) {
                Ok(native) => *self.native.borrow_mut() = Some(native),
                Err(error) => eprintln!("tray unavailable: {error}"),
            }
            *self.last.borrow_mut() = view;
        }
        #[cfg(target_os = "linux")]
        self.update(ctl);
    }

    pub fn update(&self, ctl: &Controller) {
        let view = TrayView::from_controller(ctl);
        if *self.last.borrow() == view {
            return;
        }
        *self.last.borrow_mut() = view.clone();
        #[cfg(target_os = "linux")]
        self.handle.update(move |tray| tray.view = view);
        #[cfg(not(target_os = "linux"))]
        if let Some(native) = self.native.borrow().as_ref() {
            native.show(&view);
        }
    }
}

#[cfg(target_os = "linux")]
pub fn spawn(events: EventLoopProxy<AppEvent>) -> Option<TrayHandle> {
    if std::env::var_os("DBUS_SESSION_BUS_ADDRESS").is_none() {
        return None;
    }
    let service = ksni::TrayService::new(linux::ClipTray { view: TrayView::default(), events });
    let handle = service.handle();
    service.spawn();
    Some(TrayHandle { handle, last: Default::default() })
}

#[cfg(not(target_os = "linux"))]
pub fn spawn(events: EventLoopProxy<AppEvent>) -> Option<TrayHandle> {
    Some(TrayHandle { native: Default::default(), events, last: Default::default() })
}

/// macOS (NSStatusItem) and Windows (Shell_NotifyIcon) through `tray-icon`.
/// Menu and click events are forwarded as `AppEvent`s; nothing here mutates state.
#[cfg(not(target_os = "linux"))]
mod native {
    use super::{event_for, menu, Entry, TrayView};
    use clipdeck_daemon::events::{AppEvent, EventLoopProxy};
    use tray_icon::menu::{CheckMenuItem, IsMenuItem, Menu, MenuEvent, MenuItem, PredefinedMenuItem, Submenu};
    use tray_icon::{Icon, MouseButton, MouseButtonState, TrayIcon, TrayIconBuilder, TrayIconEvent};

    pub struct Native {
        icon: TrayIcon,
    }

    fn icon() -> Result<Icon, String> {
        let (width, height, rgba) = clipdeck_daemon::worker::decode_png(include_bytes!("../assets/icon_tray.png"))
            .ok_or("bundled tray PNG does not decode")?;
        Icon::from_rgba(rgba, width as u32, height as u32).map_err(|error| error.to_string())
    }

    fn append(entries: &[Entry], push: &mut dyn FnMut(&dyn IsMenuItem) -> tray_icon::menu::Result<()>) -> Result<(), String> {
        for entry in entries {
            let result = match entry {
                Entry::Item { id, label, enabled } => push(&MenuItem::with_id(id.as_str(), label, *enabled, None)),
                Entry::Check { id, label, checked } => push(&CheckMenuItem::with_id(id.as_str(), label, true, *checked, None)),
                Entry::Separator => push(&PredefinedMenuItem::separator()),
                Entry::Sub { label, items } => {
                    let sub = Submenu::new(label, true);
                    append(items, &mut |item| sub.append(item))?;
                    push(&sub)
                }
            };
            result.map_err(|error| error.to_string())?;
        }
        Ok(())
    }

    fn build(view: &TrayView) -> Result<Menu, String> {
        let root = Menu::new();
        append(&menu(view), &mut |item| root.append(item))?;
        Ok(root)
    }

    impl Native {
        pub fn new(view: &TrayView, events: EventLoopProxy<AppEvent>) -> Result<Self, String> {
            let menu_events = events.clone();
            MenuEvent::set_event_handler(Some(std::sync::Arc::new(move |event: MenuEvent| {
                if let Some(event) = event_for(event.id().0.as_str()) {
                    menu_events.send_event(event).ok();
                }
            })));
            // Windows: left click opens the overlay, right click the menu.
            // macOS: any click opens the menu (menu-bar convention).
            TrayIconEvent::set_event_handler(Some(move |event: TrayIconEvent| {
                if let TrayIconEvent::Click { button: MouseButton::Left, button_state: MouseButtonState::Up, .. } = event {
                    if cfg!(windows) {
                        events.send_event(AppEvent::Show).ok();
                    }
                }
            }));
            let icon = TrayIconBuilder::new()
                .with_id(clipdeck_daemon::APP_ID)
                .with_icon(icon()?)
                .with_tooltip(view.tooltip())
                .with_menu(Box::new(build(view)?))
                .with_menu_on_left_click(!cfg!(windows))
                .build()
                .map_err(|error| error.to_string())?;
            Ok(Native { icon })
        }

        pub fn show(&self, view: &TrayView) {
            match build(view) {
                Ok(menu) => self.icon.set_menu(Some(Box::new(menu))),
                Err(error) => eprintln!("tray menu: {error}"),
            }
            self.icon.set_tooltip(Some(view.tooltip())).ok();
        }
    }
}

#[cfg(target_os = "linux")]
mod linux {
    use super::TrayView;
    use clipdeck_daemon::events::{AppEvent, EventLoopProxy, WritePurpose};
    use ksni::menu::{CheckmarkItem, StandardItem, SubMenu};
    use ksni::{Icon, MenuItem, Tray};

    pub struct ClipTray {
        pub view: TrayView,
        pub events: EventLoopProxy<AppEvent>,
    }

    /// Supplied tray PNG converted from straight RGBA to ARGB32 network byte order.
    pub fn tray_icon() -> Icon {
        let (width, height, rgba) = clipdeck_daemon::worker::decode_png(include_bytes!("../assets/icon_tray.png"))
            .expect("bundled tray PNG");
        let data = rgba.chunks_exact(4).flat_map(|p| [p[3], p[0], p[1], p[2]]).collect();
        Icon { width: width as i32, height: height as i32, data }
    }

    fn item(label: impl Into<String>, event: impl Fn() -> AppEvent + 'static) -> MenuItem<ClipTray> {
        MenuItem::Standard(StandardItem {
            label: label.into(),
            activate: Box::new(move |t: &mut ClipTray| {
                t.events.send_event(event()).ok();
            }),
            ..Default::default()
        })
    }

    impl Tray for ClipTray {
        fn id(&self) -> String {
            clipdeck_daemon::APP_ID.into()
        }

        fn title(&self) -> String {
            "ClipDeck".into()
        }

        fn status(&self) -> ksni::Status {
            if self.view.locked || !self.view.stack.is_empty() { ksni::Status::NeedsAttention } else { ksni::Status::Active }
        }

        fn tool_tip(&self) -> ksni::ToolTip {
            ksni::ToolTip { title: self.view.tooltip().into(), ..Default::default() }
        }

        fn icon_pixmap(&self) -> Vec<Icon> {
            vec![tray_icon()]
        }

        fn activate(&mut self, _x: i32, _y: i32) {
            self.events.send_event(AppEvent::Show).ok();
        }

        fn menu(&self) -> Vec<MenuItem<Self>> {
            let mut items = vec![item("Open ClipDeck", || AppEvent::Show)];
            if !self.view.recent.is_empty() {
                items.push(MenuItem::Separator);
                for (id, label) in self.view.recent.clone() {
                    items.push(item(label, move || AppEvent::Copy { id: id.clone(), purpose: WritePurpose::TrayCopy }));
                }
            }
            if !self.view.locked {
                items.push(MenuItem::Separator);
                let mut stack = vec![MenuItem::Standard(StandardItem {
                    label: "Pop next".into(),
                    enabled: !self.view.stack.is_empty(),
                    activate: Box::new(|t: &mut ClipTray| {
                        t.events.send_event(AppEvent::StackPop).ok();
                    }),
                    ..Default::default()
                })];
                if !self.view.stack.is_empty() {
                    stack.push(MenuItem::Separator);
                    for (id, label) in self.view.stack.clone() {
                        stack.push(item(label, move || AppEvent::Copy { id: id.clone(), purpose: WritePurpose::TrayCopy }));
                    }
                    stack.push(MenuItem::Separator);
                    stack.push(item("Clear stack", || AppEvent::StackClear));
                }
                items.push(MenuItem::SubMenu(SubMenu {
                    label: format!("Paste stack ({})", self.view.stack.len()),
                    submenu: stack,
                    ..Default::default()
                }));
                items.push(MenuItem::Checkmark(CheckmarkItem {
                    label: "Pause capture".into(),
                    checked: self.view.paused,
                    activate: Box::new(|t: &mut ClipTray| {
                        t.events.send_event(AppEvent::ToggleWatch).ok();
                    }),
                    ..Default::default()
                }));
            }
            items.push(MenuItem::Separator);
            items.push(item("Settings…", || AppEvent::OpenSettings));
            items.push(item("Quit", || AppEvent::Quit));
            items
        }
    }

    #[cfg(test)]
    mod tests {
        use super::*;

        #[test]
        fn tray_pixels_match_supplied_png_in_argb_network_order() {
            let (width, height, rgba) = clipdeck_daemon::worker::decode_png(include_bytes!("../assets/icon_tray.png")).unwrap();
            let icon = tray_icon();
            assert_eq!((icon.width, icon.height), (width as i32, height as i32));
            let expected: Vec<u8> = rgba.chunks_exact(4).flat_map(|p| [p[3], p[0], p[1], p[2]]).collect();
            assert!(icon.data == expected);
        }

        fn labels(tray: &ClipTray) -> Vec<String> {
            tray.menu().iter().map(|m| match m {
                MenuItem::Standard(s) => s.label.clone(),
                MenuItem::Checkmark(c) => format!("[{}] {}", if c.checked { "x" } else { " " }, c.label),
                MenuItem::SubMenu(s) => s.label.clone(),
                MenuItem::Separator => "-".into(),
                _ => "?".into(),
            }).collect()
        }

        #[test]
        fn menu_follows_the_tray_contract() {
            let (events, _rx) = clipdeck_daemon::events::channel();
            let mut tray = ClipTray { view: TrayView::default(), events };
            tray.view.recent = vec![("a".into(), "alpha".into())];
            tray.view.paused = true;
            assert_eq!(labels(&tray), ["Open ClipDeck", "-", "alpha", "-", "Paste stack (0)", "[x] Pause capture", "-", "Settings…", "Quit"]);
            tray.view = TrayView { locked: true, ..Default::default() };
            assert_eq!(labels(&tray), ["Open ClipDeck", "-", "Settings…", "Quit"]);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn labels(entries: &[Entry]) -> Vec<String> {
        entries.iter().map(|e| match e {
            Entry::Item { label, .. } | Entry::Sub { label, .. } => label.clone(),
            Entry::Check { label, checked, .. } => format!("[{}] {label}", if *checked { "x" } else { " " }),
            Entry::Separator => "-".into(),
        }).collect()
    }

    #[test]
    fn native_menu_matches_the_linux_menu_and_maps_back_to_events() {
        let mut view = TrayView { paused: true, recent: vec![("a".into(), "alpha".into())], ..Default::default() };
        assert_eq!(labels(&menu(&view)), ["Open ClipDeck", "-", "alpha", "-", "Paste stack (0)", "[x] Pause capture", "-", "Settings…", "Quit"]);
        view.stack = vec![("s".into(), "stacked".into())];
        let Entry::Sub { items, .. } = &menu(&view)[4] else { panic!("stack submenu") };
        assert_eq!(labels(items), ["Pop next", "-", "stacked", "-", "Clear stack"]);
        assert_eq!(labels(&menu(&TrayView { locked: true, ..Default::default() })), ["Open ClipDeck", "-", "Settings…", "Quit"]);
        assert!(matches!(event_for("copy:a"), Some(AppEvent::Copy { id, .. }) if id == "a"));
        assert!(matches!(event_for("pause"), Some(AppEvent::ToggleWatch)));
        assert!(matches!(event_for("quit"), Some(AppEvent::Quit)));
        assert!(event_for("bogus").is_none());
    }

    #[test]
    fn labels_are_single_line_and_bounded() {
        assert_eq!(super::label("", "a\n  b"), "a b");
        assert_eq!(super::label("", &"x".repeat(50)).chars().count(), 41);
    }
}
