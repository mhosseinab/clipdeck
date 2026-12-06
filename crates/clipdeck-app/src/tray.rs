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

    #[cfg_attr(not(target_os = "linux"), allow(dead_code))]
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

pub struct TrayHandle {
    #[cfg(target_os = "linux")]
    handle: ksni::Handle<linux::ClipTray>,
    last: std::cell::RefCell<TrayView>,
}

impl TrayHandle {
    pub fn update(&self, ctl: &Controller) {
        let view = TrayView::from_controller(ctl);
        if *self.last.borrow() == view {
            return;
        }
        *self.last.borrow_mut() = view.clone();
        #[cfg(target_os = "linux")]
        self.handle.update(move |tray| tray.view = view);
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
pub fn spawn(_events: EventLoopProxy<AppEvent>) -> Option<TrayHandle> {
    // tray-icon must be created on the main thread after the event loop
    // starts; tracked in docs/gpui-refactor-plan.md WP10.
    None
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
    #[test]
    fn labels_are_single_line_and_bounded() {
        assert_eq!(super::label("", "a\n  b"), "a b");
        assert_eq!(super::label("", &"x".repeat(50)).chars().count(), 41);
    }
}
