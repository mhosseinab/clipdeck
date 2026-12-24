//! Per-window text selection state (behavior.md §13.4): editable fields,
//! the read-only selection (card text), drag tracking and the text menu.
//! Views implement `TextHost` and build inputs and labels through it, so all
//! text behaves the same in every window.

use crate::text::{byte_range_to_utf16, byte_to_utf16, selectable, text_menu_rows, utf16_range_to_bytes, TextField, TextHit, TextMenuRow};
use crate::{menu_item, menu_separator};
use clipdeck_theme::{colors, Colors};
use gpui::{
    anchored, canvas, deferred, div, point, prelude::*, px, Bounds, Context, Div, ElementInputHandler, EntityInputHandler,
    FocusHandle, MouseButton, MouseDownEvent, MouseMoveEvent, Pixels, Point, SharedString, Stateful, UTF16Selection, Window,
};
use std::collections::HashMap;
use std::ops::Range;

/// Open text menu.
#[derive(Clone, Debug, PartialEq)]
pub struct TextMenu {
    pub owner: SharedString,
    pub position: Point<Pixels>,
    pub editable: bool,
}

#[derive(Default)]
pub struct TextSurface {
    pub fields: HashMap<SharedString, TextField>,
    /// Editable field that receives keys.
    pub focused: Option<SharedString>,
    /// Read-only selection: owner and (anchor, head) byte offsets.
    pub selection: Option<(SharedString, String, usize, usize)>,
    pub menu: Option<TextMenu>,
    dragging: Option<SharedString>,
    hits: HashMap<SharedString, TextHit>,
    pressed_text: bool,
}

/// Implemented by views that host selectable text.
pub trait TextHost: Sized + 'static {
    fn surface(&mut self) -> &mut TextSurface;
    /// An editable field's text changed (sync it to the model).
    fn field_changed(&mut self, owner: &str, cx: &mut Context<Self>);
    /// Write text to the system clipboard (through the clipboard worker).
    fn write_clipboard(&mut self, text: String, cx: &mut Context<Self>);
    /// Focus handle that owns keyboard input for this view's text fields.
    fn text_focus(&self) -> FocusHandle;
}

/// Implements `gpui::EntityInputHandler` for a `TextHost` view by
/// delegating to the `surface::ime_*` functions (all typed text, IME
/// composition and dead keys go through it).
#[macro_export]
macro_rules! impl_text_input {
    ($view:ty) => {
        impl gpui::EntityInputHandler for $view {
            fn text_for_range(&mut self, range: std::ops::Range<usize>, adjusted: &mut Option<std::ops::Range<usize>>, _: &mut gpui::Window, _: &mut gpui::Context<Self>) -> Option<String> {
                $crate::surface::ime_text_for_range(self, range, adjusted)
            }
            fn selected_text_range(&mut self, _: bool, _: &mut gpui::Window, _: &mut gpui::Context<Self>) -> Option<gpui::UTF16Selection> {
                $crate::surface::ime_selected_range(self)
            }
            fn marked_text_range(&self, _: &mut gpui::Window, _: &mut gpui::Context<Self>) -> Option<std::ops::Range<usize>> {
                $crate::surface::ime_marked_range(self)
            }
            fn unmark_text(&mut self, _: &mut gpui::Window, cx: &mut gpui::Context<Self>) {
                $crate::surface::ime_unmark(self, cx)
            }
            fn replace_text_in_range(&mut self, range: Option<std::ops::Range<usize>>, text: &str, _: &mut gpui::Window, cx: &mut gpui::Context<Self>) {
                $crate::surface::ime_replace(self, range, text, None, false, cx)
            }
            fn replace_and_mark_text_in_range(&mut self, range: Option<std::ops::Range<usize>>, text: &str, selected: Option<std::ops::Range<usize>>, _: &mut gpui::Window, cx: &mut gpui::Context<Self>) {
                $crate::surface::ime_replace(self, range, text, selected, true, cx)
            }
            fn bounds_for_range(&mut self, range: std::ops::Range<usize>, element: gpui::Bounds<gpui::Pixels>, _: &mut gpui::Window, _: &mut gpui::Context<Self>) -> Option<gpui::Bounds<gpui::Pixels>> {
                $crate::surface::ime_bounds(self, range, element)
            }
            fn character_index_for_point(&mut self, point: gpui::Point<gpui::Pixels>, _: &mut gpui::Window, _: &mut gpui::Context<Self>) -> Option<usize> {
                $crate::surface::ime_index_for_point(self, point)
            }
            fn text_length_utf16(&mut self, _: &mut gpui::Window, _: &mut gpui::Context<Self>) -> Option<usize> {
                $crate::surface::ime_len(self)
            }
            fn accepts_text_input(&self, _: &mut gpui::Window, _: &mut gpui::Context<Self>) -> bool {
                $crate::surface::ime_accepts(self)
            }
        }
    };
}

/// Hosts that need `&self` access for the read-only IME queries.
pub trait TextHostRef {
    fn surface_ref(&self) -> &TextSurface;
}

pub fn ime_text_for_range<V: TextHost>(view: &mut V, range: Range<usize>, adjusted: &mut Option<Range<usize>>) -> Option<String> {
    let (_, f) = view.surface().focused_field()?;
    let bytes = utf16_range_to_bytes(&f.text, &range);
    *adjusted = Some(byte_range_to_utf16(&f.text, &bytes));
    Some(f.text[bytes].to_owned())
}

pub fn ime_selected_range<V: TextHost>(view: &mut V) -> Option<UTF16Selection> {
    let (_, f) = view.surface().focused_field()?;
    Some(UTF16Selection { range: byte_range_to_utf16(&f.text, &f.selection()), reversed: f.caret < f.anchor })
}

pub fn ime_marked_range<V: TextHost + TextHostRef>(view: &V) -> Option<Range<usize>> {
    let s = view.surface_ref();
    let f = s.fields.get(s.focused.as_ref()?)?;
    f.marked.as_ref().map(|m| byte_range_to_utf16(&f.text, m))
}

pub fn ime_accepts<V: TextHost + TextHostRef>(view: &V) -> bool {
    let s = view.surface_ref();
    s.focused.as_ref().is_some_and(|o| s.fields.contains_key(o))
}

pub fn ime_len<V: TextHost>(view: &mut V) -> Option<usize> {
    let (_, f) = view.surface().focused_field()?;
    Some(byte_to_utf16(&f.text, f.text.len()))
}

pub fn ime_unmark<V: TextHost>(view: &mut V, cx: &mut Context<V>) {
    if let Some((_, f)) = view.surface().focused_field() {
        f.unmark();
        cx.notify();
    }
}

/// Typing, IME commits (`mark == false`) and IME composition updates.
pub fn ime_replace<V: TextHost>(view: &mut V, range: Option<Range<usize>>, text: &str, selected: Option<Range<usize>>, mark: bool, cx: &mut Context<V>) {
    let s = view.surface();
    s.menu = None;
    s.selection = None;
    let Some((owner, f)) = s.focused_field() else { return };
    if mark {
        f.replace_and_mark_utf16(range, text, selected);
    } else {
        f.replace_utf16(range, text);
    }
    view.field_changed(&owner, cx);
    cx.notify();
}

pub fn ime_bounds<V: TextHost>(view: &mut V, range: Range<usize>, element: Bounds<Pixels>) -> Option<Bounds<Pixels>> {
    let s = view.surface();
    let owner = s.focused.clone()?;
    let f = s.fields.get(&owner)?;
    let bytes = utf16_range_to_bytes(&f.text, &range);
    Some(s.hits.get(&owner).and_then(|h| h.range_bounds(bytes)).unwrap_or(element))
}

pub fn ime_index_for_point<V: TextHost>(view: &mut V, point: Point<Pixels>) -> Option<usize> {
    let s = view.surface();
    let owner = s.focused.clone()?;
    let i = s.index(&owner, point)?;
    let f = s.fields.get(&owner)?;
    Some(byte_to_utf16(&f.text, i))
}

impl TextSurface {
    pub fn field(&mut self, owner: &str, initial: &str, multiline: bool) -> &mut TextField {
        self.fields.entry(SharedString::from(owner.to_owned())).or_insert_with(|| TextField::new(initial, multiline))
    }

    /// Replaces a field's text when the model changed it elsewhere.
    pub fn sync_field(&mut self, owner: &str, text: &str, multiline: bool) {
        let field = self.field(owner, text, multiline);
        if field.text != text {
            *field = TextField::new(text, multiline);
        }
    }

    pub fn remove_field(&mut self, owner: &str) {
        self.fields.remove(owner);
        if self.focused.as_deref() == Some(owner) {
            self.focused = None;
        }
    }

    pub fn focused_field(&mut self) -> Option<(SharedString, &mut TextField)> {
        let owner = self.focused.clone()?;
        let field = self.fields.get_mut(&owner)?;
        Some((owner, field))
    }

    pub fn readonly_selected(&self) -> Option<&str> {
        let (_, text, a, b) = self.selection.as_ref()?;
        let range = (*a).min(*b)..(*a).max(*b);
        (!range.is_empty()).then(|| text.get(range)).flatten()
    }

    /// True when a key in the `text` context has something to act on.
    pub fn active(&self) -> bool {
        self.focused.is_some() || self.readonly_selected().is_some()
    }

    pub fn clear_selection(&mut self) {
        self.selection = None;
    }

    /// Start of a frame: forget last frame's layouts.
    pub fn begin_frame(&mut self) {
        self.hits.clear();
    }

    fn index(&self, owner: &str, position: Point<Pixels>) -> Option<usize> {
        self.hits.get(owner)?.index_at(position)
    }
}

/// Builds an editable input bound to the field `owner`.
/// The focused input also registers the platform input handler, so typed
/// text and IME composition arrive through `EntityInputHandler`.
pub fn input<V: TextHost + EntityInputHandler>(view: &mut V, owner: &'static str, placeholder: &str, cx: &mut Context<V>) -> Stateful<Div> {
    let c = colors(cx);
    let surface = view.surface();
    let focused = surface.focused.as_deref() == Some(owner);
    let field = surface.fields.get(owner).cloned().unwrap_or_default();
    if field.text.is_empty() && !focused {
        let el = div().id(SharedString::from(format!("{owner}-placeholder"))).cursor_text().text_color(c.text_tertiary).child(placeholder.to_string());
        return wire(el, owner, true, cx);
    }
    let caret = focused.then_some(field.caret);
    let (el, hit) = selectable(SharedString::from(format!("{owner}-text")), field.text.clone(), field.selection(), caret, field.marked.clone(), &c);
    view.surface().hits.insert(owner.into(), hit);
    let el = if focused {
        let entity = cx.entity();
        let focus = view.text_focus();
        el.child(
            canvas(
                |_, _, _| {},
                move |bounds: Bounds<Pixels>, _, window: &mut Window, cx| {
                    window.handle_input(&focus, ElementInputHandler::new(bounds, entity), cx);
                },
            )
            .absolute()
            .size_full(),
        )
    } else {
        el
    };
    wire(el, owner, true, cx)
}

/// Builds read-only selectable text with owner id `owner`.
pub fn label<V: TextHost>(view: &mut V, owner: SharedString, text: impl Into<SharedString>, cx: &mut Context<V>) -> Stateful<Div> {
    let c = colors(cx);
    let text: SharedString = text.into();
    let surface = view.surface();
    let selection: Range<usize> = match &surface.selection {
        Some((o, t, a, b)) if *o == owner && t.as_str() == text.as_ref() => (*a).min(*b)..(*a).max(*b),
        _ => 0..0,
    };
    let (el, hit) = selectable(owner.clone(), text.clone(), selection, None, None, &c);
    view.surface().hits.insert(owner.clone(), hit);
    wire_label(el, owner, text, cx)
}

fn wire<V: TextHost>(el: Stateful<Div>, owner: &'static str, _editable: bool, cx: &mut Context<V>) -> Stateful<Div> {
    el.on_mouse_down(
        MouseButton::Left,
        cx.listener(move |view, event: &MouseDownEvent, window, cx| {
            let s = view.surface();
            s.pressed_text = true;
            s.menu = None;
            s.selection = None;
            s.focused = Some(owner.into());
            let index = s.index(owner, event.position);
            if let Some(field) = s.fields.get_mut(owner) {
                match index {
                    Some(i) if event.click_count >= 2 => {
                        let _ = i;
                        field.select_all();
                    }
                    Some(i) => field.set_caret(i, event.modifiers.shift),
                    None => field.set_caret(field.text.len(), false),
                }
            }
            s.dragging = Some(owner.into());
            let _ = window;
            cx.notify();
        }),
    )
    .on_mouse_down(
        MouseButton::Right,
        cx.listener(move |view, event: &MouseDownEvent, _, cx| {
            let s = view.surface();
            s.pressed_text = true;
            s.selection = None;
            s.focused = Some(owner.into());
            s.menu = Some(TextMenu { owner: owner.into(), position: event.position, editable: true });
            cx.stop_propagation();
            cx.notify();
        }),
    )
}

fn wire_label<V: TextHost>(el: Stateful<Div>, owner: SharedString, text: SharedString, cx: &mut Context<V>) -> Stateful<Div> {
    let down_owner = owner.clone();
    let right_owner = owner.clone();
    el.on_mouse_down(
        MouseButton::Left,
        cx.listener(move |view, event: &MouseDownEvent, _, cx| {
            let s = view.surface();
            s.pressed_text = true;
            s.menu = None;
            let index = s.index(&down_owner, event.position).unwrap_or(0);
            s.selection = Some((down_owner.clone(), text.to_string(), index, index));
            s.dragging = Some(down_owner.clone());
            cx.notify();
        }),
    )
    .on_mouse_down(
        MouseButton::Right,
        cx.listener(move |view, event: &MouseDownEvent, _, cx| {
            // §13.4: the text menu only when this text holds a selection;
            // otherwise the event continues to the card (card menu).
            let s = view.surface();
            let selected = matches!(&s.selection, Some((o, _, a, b)) if *o == right_owner && a != b);
            if selected {
                s.pressed_text = true;
                s.menu = Some(TextMenu { owner: right_owner.clone(), position: event.position, editable: false });
                cx.stop_propagation();
                cx.notify();
            }
        }),
    )
}

/// Root handlers: drag extension, drag end, and clearing on outside clicks.
/// Attach to the window's root element.
pub fn root_handlers<V: TextHost>(el: Stateful<Div>, cx: &mut Context<V>) -> Stateful<Div> {
    el.on_mouse_move(cx.listener(|view, event: &MouseMoveEvent, _, cx| {
        let s = view.surface();
        let Some(owner) = s.dragging.clone() else { return };
        if event.pressed_button != Some(MouseButton::Left) {
            s.dragging = None;
            return;
        }
        let Some(index) = s.index(&owner, event.position) else { return };
        if let Some(field) = s.fields.get_mut(&owner) {
            if field.caret != index {
                field.set_caret(index, true);
                cx.notify();
            }
        } else if let Some((o, _, _, head)) = s.selection.as_mut() {
            if *o == owner && *head != index {
                *head = index;
                cx.notify();
            }
        }
    }))
    .on_mouse_up(
        MouseButton::Left,
        cx.listener(|view, _, _, _| {
            view.surface().dragging = None;
        }),
    )
    .on_mouse_down(
        MouseButton::Left,
        cx.listener(|view, _, _, cx| {
            let s = view.surface();
            if !std::mem::take(&mut s.pressed_text) && (s.selection.is_some() || s.menu.is_some()) {
                s.selection = None;
                s.menu = None;
                cx.notify();
            }
        }),
    )
    .on_mouse_down(
        MouseButton::Right,
        cx.listener(|view, _, _, _| {
            view.surface().pressed_text = false;
        }),
    )
}

/// Applies a text action to the focused field or the read-only selection.
/// Returns true when it did something.
pub fn apply_action<V: TextHost>(view: &mut V, row: TextMenuRow, cx: &mut Context<V>) -> bool {
    let clipboard = || cx.read_from_clipboard().and_then(|c| c.text());
    let paste_text = if row == TextMenuRow::Paste { clipboard() } else { None };
    let s = view.surface();
    s.menu = None;
    // Read-only text (card text) wins for Copy and Select all while it holds
    // the selection; editing rows always act on the focused field.
    let readonly = s.selection.is_some() && matches!(row, TextMenuRow::Copy | TextMenuRow::SelectAll);
    if let Some((owner, field)) = s.focused_field().filter(|_| !readonly) {
        let mut copied = None;
        let changed = match row {
            TextMenuRow::Copy => {
                copied = field.has_selection().then(|| field.selected_text().to_owned());
                false
            }
            TextMenuRow::Cut => {
                copied = field.has_selection().then(|| field.cut());
                copied.is_some()
            }
            TextMenuRow::Paste => match paste_text {
                Some(text) => {
                    field.insert(&text);
                    true
                }
                None => false,
            },
            TextMenuRow::SelectAll => {
                field.select_all();
                false
            }
            TextMenuRow::Clear => {
                field.clear();
                true
            }
            TextMenuRow::Sep => false,
        };
        if let Some(text) = copied.clone() {
            view.write_clipboard(text, cx);
        }
        if changed {
            view.field_changed(&owner, cx);
        }
        cx.notify();
        return true;
    }
    match row {
        TextMenuRow::Copy => {
            let Some(text) = s.readonly_selected().map(str::to_owned) else { return false };
            view.write_clipboard(text, cx);
            true
        }
        TextMenuRow::SelectAll => {
            if let Some((_, text, a, b)) = s.selection.as_mut() {
                *a = 0;
                *b = text.len();
                cx.notify();
                return true;
            }
            false
        }
        _ => false,
    }
}

/// Extends the focused field's selection one char (Shift+Arrow).
pub fn extend<V: TextHost>(view: &mut V, right: bool, cx: &mut Context<V>) -> bool {
    let key = gpui::Keystroke { key: if right { "right" } else { "left" }.into(), modifiers: gpui::Modifiers { shift: true, ..Default::default() }, ..Default::default() };
    match view.surface().focused_field() {
        Some((_, field)) => {
            field.handle(&key);
            cx.notify();
            true
        }
        None => false,
    }
}

/// Renders the open text menu, if any.
pub fn menu<V: TextHost>(view: &mut V, cx: &mut Context<V>) -> Option<impl IntoElement + use<V>> {
    let c: Colors = colors(cx);
    let open = view.surface().menu.clone()?;
    // Read the clipboard only for an open menu: on X11 each read is several
    // blocking selection round trips, and this runs on every render.
    let has_clipboard = cx.read_from_clipboard().and_then(|c| c.text()).is_some_and(|t| !t.is_empty());
    let s = view.surface();
    let (len, sel) = if open.editable {
        let field = s.fields.get(&open.owner).cloned().unwrap_or_default();
        (field.text.len(), field.selection())
    } else {
        match &s.selection {
            Some((_, text, a, b)) => (text.len(), (*a).min(*b)..(*a).max(*b)),
            None => (0, 0..0),
        }
    };
    let mut list = div()
        .id("text-menu")
        .w(px(200.))
        .py(px(4.))
        .flex()
        .flex_col()
        .rounded(px(10.))
        .bg(c.elevated)
        .border_1()
        .border_color(c.border_subtle)
        .shadow_lg()
        .on_mouse_down_out(cx.listener(|view, _, _, cx| {
            view.surface().menu = None;
            cx.notify();
        }));
    let primary = if cfg!(target_os = "macos") { "⌘" } else { "Ctrl+" };
    for (row, enabled) in text_menu_rows(open.editable, len, sel, has_clipboard) {
        if row == TextMenuRow::Sep {
            list = list.child(menu_separator(cx));
            continue;
        }
        let shortcut = match row {
            TextMenuRow::Cut => Some(format!("{primary}X")),
            TextMenuRow::Copy => Some(format!("{primary}C")),
            TextMenuRow::Paste => Some(format!("{primary}V")),
            TextMenuRow::SelectAll => Some(format!("{primary}A")),
            _ => None,
        };
        let item = menu_item(SharedString::from(format!("text-menu-{}", row.id())), row.label(), shortcut, false, false, cx);
        list = list.child(if enabled {
            item.on_click(cx.listener(move |view, _, _, cx| {
                apply_action(view, row, cx);
            }))
        } else {
            item.opacity(0.4).cursor_default()
        });
    }
    Some(deferred(anchored().position(point(open.position.x, open.position.y)).snap_to_window_with_margin(px(8.)).child(list)).with_priority(2))
}

