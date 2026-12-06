use clipdeck_theme::colors;
use gpui::{div, prelude::*, px, App, IntoElement, RenderOnce, SharedString, Window};

/// A key label drawn as a small rounded cap (Figma component "Keycap").
#[derive(IntoElement)]
pub struct Keycap {
    label: SharedString,
}

impl Keycap {
    pub fn new(label: impl Into<SharedString>) -> Self {
        Self { label: label.into() }
    }
}

impl RenderOnce for Keycap {
    fn render(self, _window: &mut Window, cx: &mut App) -> impl IntoElement {
        let colors = colors(cx);
        div()
            .px(px(6.))
            .py(px(1.))
            .rounded(px(4.))
            .border_1()
            .border_color(colors.border_control)
            .bg(colors.raised)
            .text_color(colors.text_secondary)
            .text_size(px(11.))
            .child(self.label)
    }
}
