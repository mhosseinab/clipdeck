//! GPUI application shell. The overlay, settings and tray are built here
//! on top of `clipdeck_daemon` (state, workers) and `clipdeck_ui`.

use clipdeck_theme::{colors, ThemeMode};
use clipdeck_ui::Keycap;
use gpui::{div, prelude::*, px, size, App, Bounds, Context, Window, WindowBounds, WindowOptions};

struct Overlay;

impl Render for Overlay {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let c = colors(cx);
        div()
            .size_full()
            .bg(c.canvas)
            .text_color(c.text)
            .flex()
            .items_center()
            .justify_center()
            .gap(px(8.))
            .child("ClipDeck")
            .child(Keycap::new("Esc"))
    }
}

pub fn run() {
    gpui_platform::application().run(|cx: &mut App| {
        if let Err(error) = clipdeck_theme::init(ThemeMode::Dark, cx) {
            eprintln!("cannot load theme: {error}");
            cx.quit();
            return;
        }
        let bounds = Bounds::centered(None, size(px(1120.), px(420.)), cx);
        let options = WindowOptions {
            window_bounds: Some(WindowBounds::Windowed(bounds)),
            app_id: Some(clipdeck_daemon::APP_ID.into()),
            ..Default::default()
        };
        if let Err(error) = cx.open_window(options, |_, cx| cx.new(|_| Overlay)) {
            eprintln!("cannot open window: {error}");
            cx.quit();
        }
    });
}
