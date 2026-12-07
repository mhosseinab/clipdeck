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
        let c = colors(cx);
        div()
            .px(px(5.))
            .h(px(18.))
            .flex()
            .items_center()
            .rounded(px(4.))
            .border_1()
            .border_color(c.border_control)
            .bg(c.raised)
            .text_color(c.text_secondary)
            .text_size(px(11.))
            .child(self.label)
    }
}

/// Keycaps followed by a label (Figma component "Hint").
pub fn hint(keys: &[&str], label: &str, cx: &App) -> impl IntoElement {
    let c = colors(cx);
    div()
        .flex()
        .items_center()
        .gap(px(4.))
        .children(keys.iter().map(|k| Keycap::new(k.to_string())))
        .child(div().ml(px(2.)).text_size(px(12.)).text_color(c.text_tertiary).child(label.to_string()))
}
