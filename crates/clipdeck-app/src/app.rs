//! GPUI shell: daemon start-up, the event pump into the one dispatcher, and
//! the window lifecycle (overlay recreated on show, closed on hide; settings
//! in its own window).

use crate::controller::{Command, Controller, Ports};
use crate::overlay::OverlayView;
use crate::settings::SettingsView;
use crate::thumbnails::ThumbnailCache;
use clipdeck_daemon::events::{self, AppEvent};
use clipdeck_daemon::state::AppState;
use clipdeck_theme::{Theme, ThemeMode};
use futures::StreamExt;
use gpui::{
    point, prelude::*, px, size, App, Bounds, Entity, Global, TitlebarOptions, WindowBounds, WindowHandle,
    WindowKind, WindowOptions,
};

pub const OVERLAY_SIZE: (f32, f32) = (1120., 440.);
pub const SETTINGS_SIZE: (f32, f32) = (880., 640.);

/// Shared state of the GPUI layer. `ctl` is the only mutable app state.
pub struct Model {
    pub ctl: Controller,
    pub thumbs: ThumbnailCache,
}

struct Shell {
    model: Entity<Model>,
    overlay: Option<WindowHandle<OverlayView>>,
    settings: Option<WindowHandle<SettingsView>>,
}

impl Global for Shell {}

pub fn model(cx: &App) -> Entity<Model> {
    cx.global::<Shell>().model.clone()
}

/// Applies one event through the dispatcher, then runs window commands.
pub fn dispatch(event: AppEvent, cx: &mut App) {
    let model = model(cx);
    model.update(cx, |m, cx| {
        m.ctl.apply(event);
        cx.notify();
    });
    process_commands(cx);
}

/// Runs a closure against the controller, then window commands.
pub fn with_ctl(cx: &mut App, f: impl FnOnce(&mut Controller)) {
    let model = model(cx);
    model.update(cx, |m, cx| {
        f(&mut m.ctl);
        cx.notify();
    });
    process_commands(cx);
}

pub fn process_commands(cx: &mut App) {
    let model = model(cx);
    loop {
        let commands = model.update(cx, |m, _| m.ctl.drain_commands());
        if commands.is_empty() {
            break;
        }
        for command in commands {
            match command {
                Command::ShowOverlay => show_overlay(cx),
                Command::HideOverlay => close_overlay(cx),
                Command::OpenSettings => open_settings(cx),
                Command::Quit => cx.quit(),
                Command::OpenUrl(url) => {
                    if let Err(error) = clipdeck_daemon::platform::open_url(&url) {
                        model.update(cx, |m, _| m.ctl.notice = Some(format!("Cannot open link: {error}")));
                    }
                }
                Command::SaveImage { id } => save_image(id, cx),
                Command::WindowPrivacy => {
                    let windows: Vec<gpui::AnyWindowHandle> = {
                        let shell = cx.global::<Shell>();
                        shell.overlay.map(Into::into).into_iter().chain(shell.settings.map(Into::into)).collect()
                    };
                    for handle in windows {
                        handle.update(cx, |_, window, cx| apply_screen_share(window, cx)).ok();
                    }
                }
                Command::Redraw => {}
            }
        }
    }
    sync_theme(cx);
}

/// Keeps the theme global in step with the saved setting.
fn sync_theme(cx: &mut App) {
    let mode = ThemeMode::from_setting(&model(cx).read(cx).ctl.app.settings().theme);
    let appearance = cx.window_appearance();
    let theme = cx.global::<Theme>();
    if theme.mode != mode || theme.is_dark != mode.is_dark(appearance) {
        cx.update_global::<Theme, _>(|theme, _| theme.apply(mode, appearance));
        cx.refresh_windows();
    }
}

fn overlay_bounds(cx: &App) -> Bounds<gpui::Pixels> {
    let (w, h) = OVERLAY_SIZE;
    match cx.primary_display() {
        Some(display) => {
            let area = display.bounds();
            let x = area.origin.x + (area.size.width - px(w)) / 2.;
            let y = area.origin.y + area.size.height - px(h) - px(48.);
            Bounds::new(point(x, y), size(px(w), px(h)))
        }
        None => Bounds::centered(None, size(px(w), px(h)), cx),
    }
}

fn show_overlay(cx: &mut App) {
    if let Some(handle) = cx.global::<Shell>().overlay {
        if handle.update(cx, |_, window, _| window.activate_window()).is_ok() {
            return;
        }
    }
    let model = model(cx);
    let options = WindowOptions {
        window_bounds: Some(WindowBounds::Windowed(overlay_bounds(cx))),
        titlebar: None,
        kind: WindowKind::Floating,
        is_movable: false,
        is_resizable: false,
        focus: true,
        show: true,
        app_id: Some(clipdeck_daemon::APP_ID.into()),
        window_background: gpui::WindowBackgroundAppearance::Blurred,
        // A floating panel: no window-manager title bar; the overlay draws
        // its own close button.
        window_decorations: Some(gpui::WindowDecorations::Client),
        ..Default::default()
    };
    match cx.open_window(options, |window, cx| cx.new(|cx| OverlayView::new(model, window, cx))) {
        Ok(handle) => {
            handle.update(cx, |view, window, cx| {
                view.focus(window, cx);
                keep_above(window);
                apply_screen_share(window, cx);
            }).ok();
            cx.global_mut::<Shell>().overlay = Some(handle);
        }
        Err(error) => eprintln!("cannot open overlay: {error}"),
    }
}

/// The overlay floats above other windows (§13.2). Wayland has no protocol
/// for this (GNOME runs ClipDeck under XWayland for it); macOS and Windows
/// get it from GPUI's floating window kind.
fn keep_above(window: &gpui::Window) {
    #[cfg(target_os = "linux")]
    {
        use raw_window_handle::{HasWindowHandle, RawWindowHandle};
        match HasWindowHandle::window_handle(window).map(|h| h.as_raw()) {
            Ok(RawWindowHandle::Xcb(h)) => clipdeck_daemon::platform::keep_above_x11(h.window.get()),
            Ok(RawWindowHandle::Xlib(h)) => clipdeck_daemon::platform::keep_above_x11(h.window as u32),
            _ => {}
        }
    }
    #[cfg(not(target_os = "linux"))]
    let _ = window;
}

/// `showInScreenShare = false` asks macOS/Windows to keep ClipDeck's windows
/// out of screen capture and sharing. Linux has no such request (§13).
fn apply_screen_share(window: &gpui::Window, cx: &App) {
    let excluded = !model(cx).read(cx).ctl.app.settings().show_in_screen_share;
    #[cfg(any(target_os = "macos", target_os = "windows"))]
    {
        use raw_window_handle::{HasWindowHandle, RawWindowHandle};
        let handle = match HasWindowHandle::window_handle(window).map(|h| h.as_raw()) {
            #[cfg(target_os = "macos")]
            Ok(RawWindowHandle::AppKit(h)) => h.ns_view.as_ptr(),
            #[cfg(target_os = "windows")]
            Ok(RawWindowHandle::Win32(h)) => h.hwnd.get() as *mut std::ffi::c_void,
            _ => return,
        };
        // SAFETY: a live handle of this window, on the main thread that owns it.
        unsafe { clipdeck_daemon::desktop::set_capture_excluded(handle, excluded) };
    }
    #[cfg(not(any(target_os = "macos", target_os = "windows")))]
    let _ = (window, excluded);
}

fn close_overlay(cx: &mut App) {
    if let Some(handle) = cx.global_mut::<Shell>().overlay.take() {
        remove_window_later(handle.into(), cx);
    }
}

/// Removes a window once the current event is done. GPUI takes a window out
/// of the app while it handles its own events, so removing it from inside one
/// (the close button, Esc, the sidebar's Settings) fails with "window not
/// found" and the window stays on screen while the controller is hidden.
fn remove_window_later(handle: gpui::AnyWindowHandle, cx: &mut App) {
    cx.defer(move |cx| {
        if let Err(error) = handle.update(cx, |_, window, _| window.remove_window()) {
            eprintln!("cannot close window: {error}");
        }
    });
}

/// Called by the overlay when its window goes away without a Hide event
/// (window manager close): keep state consistent, keep the daemon alive.
pub fn overlay_closed(released: gpui::WindowId, cx: &mut App) {
    // The release is deferred: a newer overlay may already be open. Only the
    // current window's release may clear the handle or hide (§13.2).
    let current = cx.global::<Shell>().overlay.map(|h| h.window_id());
    if !release_is_current(released, current) {
        return;
    }
    cx.global_mut::<Shell>().overlay = None;
    let model = model(cx);
    let visible = model.read(cx).ctl.visible;
    if visible {
        with_ctl(cx, |ctl| ctl.hide());
    }
}

fn open_settings(cx: &mut App) {
    close_overlay(cx);
    let model = model(cx);
    model.update(cx, |m, _| m.ctl.visible = false);
    if let Some(handle) = cx.global::<Shell>().settings {
        if handle.update(cx, |_, window, _| window.activate_window()).is_ok() {
            return;
        }
    }
    let (w, h) = SETTINGS_SIZE;
    let options = WindowOptions {
        window_bounds: Some(WindowBounds::Windowed(Bounds::centered(None, size(px(w), px(h)), cx))),
        titlebar: Some(TitlebarOptions { title: Some("ClipDeck Settings".into()), ..Default::default() }),
        focus: true,
        show: true,
        app_id: Some(clipdeck_daemon::APP_ID.into()),
        window_min_size: Some(size(px(720.), px(520.))),
        ..Default::default()
    };
    match cx.open_window(options, |window, cx| cx.new(|cx| SettingsView::new(model, window, cx))) {
        Ok(handle) => {
            handle.update(cx, |view, window, cx| {
                view.focus(window, cx);
                apply_screen_share(window, cx);
            }).ok();
            cx.global_mut::<Shell>().settings = Some(handle);
        }
        Err(error) => eprintln!("cannot open settings: {error}"),
    }
}

/// Settings Back: close the settings window, keep the draft, show the overlay.
pub fn close_settings(cx: &mut App) {
    if let Some(handle) = cx.global_mut::<Shell>().settings.take() {
        remove_window_later(handle.into(), cx);
    }
    with_ctl(cx, |ctl| ctl.settings_back());
}

pub fn settings_closed(released: gpui::WindowId, cx: &mut App) {
    let current = cx.global::<Shell>().settings.map(|h| h.window_id());
    if release_is_current(released, current) {
        cx.global_mut::<Shell>().settings = None;
    }
}

/// A released window's deferred cleanup applies only to the window it closed.
/// A window removed by `close_overlay` already cleared its handle, so it
/// matches nothing and leaves a newer window alone.
fn release_is_current<T: PartialEq>(released: T, current: Option<T>) -> bool {
    current == Some(released)
}

fn save_image(id: String, cx: &mut App) {
    let model = model(cx);
    let Some((name, bytes)) = model.read(cx).ctl.app.store.find(&id).and_then(|item| {
        let name = item.image_file?;
        let bytes = model.read(cx).ctl.app.store.image_bytes(&name)?;
        Some((name, bytes))
    }) else {
        return;
    };
    let suggested = if name.ends_with(".png") { name } else { format!("{name}.png") };
    let home = dirs_home();
    let answer = cx.prompt_for_new_path(&home, Some(&suggested));
    cx.spawn(async move |cx| {
        if let Ok(Ok(Some(path))) = answer.await {
            let result = std::fs::write(&path, bytes);
            cx.update(|cx| {
                let message = match result {
                    Ok(()) => format!("Saved {}", path.display()),
                    Err(error) => format!("Cannot save image: {error}"),
                };
                with_ctl(cx, |ctl| ctl.notice = Some(message));
            });
        }
    })
    .detach();
}

pub fn dirs_home() -> std::path::PathBuf {
    std::env::var_os("HOME").or_else(|| std::env::var_os("USERPROFILE")).map(Into::into).unwrap_or_else(|| ".".into())
}

/// Daemon entry: lock the profile, start producers, run GPUI.
pub fn run() {
    let data = clipdeck_daemon::profile::user_data();
    let _lock = clipdeck_daemon::profile::lock_daemon_profile(&data).unwrap_or_else(|error| {
        eprintln!("ClipDeck profile is already in use or unavailable: {error}");
        std::process::exit(1);
    });
    let socket = clipdeck_daemon::profile::prepare_control_socket(&data).unwrap_or_else(|error| {
        eprintln!("cannot prepare ClipDeck control socket: {error}");
        std::process::exit(1);
    });
    let listener = clipdeck_daemon::profile::bind_control_listener(&socket).unwrap_or_else(|error| {
        eprintln!("cannot bind ClipDeck control socket {}: {error}", socket.display());
        std::process::exit(1);
    });
    let app = AppState::try_open_for_daemon(&data).unwrap_or_else(|error| {
        eprintln!("{error}");
        std::process::exit(1);
    });
    if app.settings().launch_at_login {
        clipdeck_daemon::autostart::apply(true, &clipdeck_daemon::profile::exe_path()).ok();
    }
    // GNOME Wayland has no always-on-top for clients; prefer XWayland there.
    let force_x11 = std::env::var("CLIPDECK_FORCE_X11").ok().map(|v| v != "0");
    if clipdeck_daemon::profile::prefer_x11(
        force_x11,
        std::env::var_os("WAYLAND_DISPLAY").is_some(),
        std::env::var_os("DISPLAY").is_some(),
        &std::env::var("XDG_CURRENT_DESKTOP").unwrap_or_default(),
    ) {
        // SAFETY: single-threaded at this point; no other thread reads the environment yet.
        unsafe { std::env::remove_var("WAYLAND_DISPLAY") };
    }

    let (proxy, mut receiver) = events::channel();
    clipdeck_daemon::profile::spawn_control_server(listener, proxy.clone());
    let watching = app.settings().watch_enabled && app.privacy.configured;
    let (worker_tx, worker_rx) = std::sync::mpsc::channel();
    clipdeck_daemon::worker::spawn(proxy.clone(), worker_rx, watching);
    let (accel_tx, accel_rx) = std::sync::mpsc::channel();
    clipdeck_daemon::hotkey::spawn(proxy.clone(), accel_rx, app.settings().shortcut.clone());
    let pages = clipdeck_daemon::page_loader::spawn(app.store.path().to_path_buf(), app.store.encryption_key(), proxy.clone());
    let tray = crate::tray::spawn(proxy.clone());
    let show_first = !app.privacy.configured || std::env::var_os("CLIPDECK_ENCRYPTION_RESTART").is_some();
    let theme = ThemeMode::from_setting(&app.settings().theme);

    let ports = Ports { events: Some(proxy.clone()), worker: Some(worker_tx), accel: Some(accel_tx), pages: Some(pages) };
    gpui_platform::application().run(move |cx: &mut App| {
        // The daemon outlives its windows (overlay closes on hide).
        cx.set_quit_mode(gpui::QuitMode::Explicit);
        if let Err(error) = clipdeck_theme::init(theme, cx) {
            eprintln!("cannot load theme: {error}");
            cx.quit();
            return;
        }
        let controller = Controller::new(app, ports);
        let model = cx.new(|_| Model { ctl: controller, thumbs: ThumbnailCache::default() });
        cx.set_global(Shell { model: model.clone(), overlay: None, settings: None });
        if let Some(tray) = tray {
            tray.start(&model.read(cx).ctl);
            cx.observe(&model, move |model, cx| tray.update(&model.read(cx).ctl)).detach();
        }
        cx.spawn(async move |cx| {
            while let Some(event) = receiver.next().await {
                cx.update(|cx| dispatch(event, cx));
            }
        })
        .detach();
        if show_first {
            dispatch(AppEvent::Show, cx);
        }
        if std::env::var_os("CLIPDECK_DUMP_UI").is_some() {
            if let Ok(spec) = std::env::var("CLIPDECK_DUMP_STATE") {
                dispatch(AppEvent::Show, cx);
                with_ctl(cx, |ctl| ctl.pending_stage = Some(spec));
            }
        }
    });
    let _ = std::fs::remove_file(socket);
}

#[cfg(test)]
mod tests {
    use gpui::{div, prelude::*, Context, TestAppContext, Window};

    struct Empty;
    impl Render for Empty {
        fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
            div()
        }
    }

    /// The close button and Esc run inside the overlay's own event: a direct
    /// remove fails there ("window not found"); the deferred one closes it.
    #[gpui::test]
    fn closing_from_inside_the_window_removes_it(cx: &mut TestAppContext) {
        let window = cx.add_window(|_, _| Empty);
        let handle: gpui::AnyWindowHandle = window.into();
        window.update(cx, |_, _, cx| {
            assert!(handle.update(cx, |_, w, _| w.remove_window()).is_err(), "busy window cannot be updated");
            super::remove_window_later(handle, cx);
        }).unwrap();
        cx.run_until_parked();
        assert!(cx.windows().is_empty(), "the deferred removal closed the window");
    }

    #[test]
    fn stale_window_release_never_touches_the_newer_window() {
        // Old overlay (1) released after a new one (2) opened: ignored.
        assert!(!super::release_is_current(1, Some(2)));
        // Already cleared by close_overlay: ignored.
        assert!(!super::release_is_current(1, None));
        // The current window closed by the window manager: handled.
        assert!(super::release_is_current(2, Some(2)));
    }
}
