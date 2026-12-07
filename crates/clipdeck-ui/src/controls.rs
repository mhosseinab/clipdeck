//! Stateless controls. Each takes an element id and returns a styled `Stateful<Div>`
//! so callers attach `on_click` themselves.
use clipdeck_theme::colors;
use gpui::{div, prelude::*, px, App, Div, ElementId, Hsla, SharedString, Stateful};

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum ButtonKind {
    Primary,
    Secondary,
    Danger,
}

pub fn button(id: impl Into<ElementId>, label: impl Into<SharedString>, kind: ButtonKind, cx: &App) -> Stateful<Div> {
    let c = colors(cx);
    let (bg, fg, border): (Hsla, Hsla, Hsla) = match kind {
        ButtonKind::Primary => (c.accent, c.on_accent, c.accent),
        ButtonKind::Secondary => (c.raised, c.text, c.border_control),
        ButtonKind::Danger => (c.danger, c.on_accent, c.danger),
    };
    div()
        .id(id.into())
        .h(px(30.))
        .px(px(14.))
        .flex()
        .items_center()
        .justify_center()
        .rounded(px(6.))
        .border_1()
        .border_color(border)
        .bg(bg)
        .text_color(fg)
        .text_size(px(13.))
        .cursor_pointer()
        .hover(|s| s.opacity(0.9))
        .child(label.into())
}

/// Type filter chip (Figma "Filter Chip").
pub fn chip(id: impl Into<ElementId>, label: impl Into<SharedString>, active: bool, cx: &App) -> Stateful<Div> {
    let c = colors(cx);
    div()
        .id(id.into())
        .h(px(26.))
        .px(px(10.))
        .flex()
        .items_center()
        .rounded(px(13.))
        .border_1()
        .text_size(px(12.))
        .cursor_pointer()
        .when(active, |d| d.bg(c.accent_soft).border_color(c.accent).text_color(c.accent))
        .when(!active, |d| d.bg(c.surface).border_color(c.border_subtle).text_color(c.text_secondary).hover(|s| s.bg(c.raised)))
        .child(label.into())
}

/// Sidebar row with a trailing count (Figma "Sidebar Item").
pub fn sidebar_item(id: impl Into<ElementId>, label: impl Into<SharedString>, count: usize, active: bool, cx: &App) -> Stateful<Div> {
    let c = colors(cx);
    div()
        .id(id.into())
        .h(px(30.))
        .px(px(10.))
        .flex()
        .items_center()
        .justify_between()
        .rounded(px(6.))
        .text_size(px(13.))
        .cursor_pointer()
        .when(active, |d| d.bg(c.accent_soft).text_color(c.text))
        .when(!active, |d| d.text_color(c.text_secondary).hover(|s| s.bg(c.raised)))
        .child(div().overflow_hidden().whitespace_nowrap().text_ellipsis().child(label.into()))
        .child(div().text_size(px(11.)).text_color(c.text_tertiary).child(count.to_string()))
}

/// On/off switch (Figma "Toggle").
pub fn toggle(id: impl Into<ElementId>, on: bool, enabled: bool, cx: &App) -> Stateful<Div> {
    let c = colors(cx);
    div()
        .id(id.into())
        .w(px(34.))
        .h(px(20.))
        .flex_none()
        .rounded(px(10.))
        .p(px(2.))
        .flex()
        .when(on, |d| d.bg(c.accent).justify_end())
        .when(!on, |d| d.bg(c.border_control).justify_start())
        .when(!enabled, |d| d.opacity(0.4))
        .when(enabled, |d| d.cursor_pointer())
        .child(div().size(px(16.)).rounded(px(8.)).bg(c.on_accent))
}

/// Segmented control; returns the row and lets the caller wire each segment.
pub fn segmented<F>(id: &str, options: &[(&str, &str)], current: &str, cx: &App, mut wire: F) -> Div
where
    F: FnMut(Stateful<Div>, &str) -> Stateful<Div>,
{
    let c = colors(cx);
    div()
        .flex()
        .p(px(2.))
        .gap(px(2.))
        .rounded(px(8.))
        .bg(c.surface)
        .border_1()
        .border_color(c.border_subtle)
        .children(options.iter().map(|(value, label)| {
            let active = *value == current;
            let segment = div()
                .id(SharedString::from(format!("{id}-{value}")))
                .h(px(24.))
                .px(px(10.))
                .flex()
                .items_center()
                .rounded(px(6.))
                .text_size(px(12.))
                .cursor_pointer()
                .when(active, |d| d.bg(c.raised).text_color(c.text))
                .when(!active, |d| d.text_color(c.text_secondary))
                .child(label.to_string());
            wire(segment, value)
        }))
}

/// Context-menu row (Figma "Menu Item").
pub fn menu_item(id: impl Into<ElementId>, label: impl Into<SharedString>, shortcut: Option<String>, highlighted: bool, danger: bool, cx: &App) -> Stateful<Div> {
    let c = colors(cx);
    div()
        .id(id.into())
        .h(px(28.))
        .px(px(10.))
        .mx(px(4.))
        .flex()
        .items_center()
        .justify_between()
        .gap(px(16.))
        .rounded(px(5.))
        .text_size(px(13.))
        .cursor_pointer()
        .text_color(if danger { c.danger } else { c.text })
        .when(highlighted, |d| d.bg(c.accent_soft))
        .hover(|s| s.bg(c.accent_soft))
        .child(label.into())
        .children(shortcut.map(|s| div().text_size(px(11.)).text_color(c.text_tertiary).child(s)))
}

pub fn menu_separator(cx: &App) -> Div {
    div().h(px(1.)).my(px(4.)).mx(px(8.)).bg(colors(cx).border_subtle)
}
