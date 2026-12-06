//! Text editing and selection (behavior.md §13.4).
//!
//! `TextField` is an editable string with an anchor and a caret (byte
//! offsets on char boundaries). `selectable` renders any text, editable or
//! not, with a selection highlight and an optional caret, and records its
//! layout in a `TextHit` so mouse positions map back to byte offsets.
//! Typed text arrives through the platform input handler (IME aware):
//! `replace_utf16` / `replace_and_mark_utf16` use UTF-16 offsets as GPUI's
//! `EntityInputHandler` does; `marked` is the in-progress composition.

use clipdeck_theme::Colors;
use gpui::{
    canvas, div, fill, point, prelude::*, px, size, Bounds, HighlightStyle, Keystroke, Pixels, Point,
    SharedString, Stateful, StyledText, TextLayout,
};
use std::cell::Cell;
use std::ops::Range;
use std::rc::Rc;

#[derive(Clone, Debug, Default, PartialEq)]
pub struct TextField {
    pub text: String,
    /// Selection start that stays put while extending (byte offset).
    pub anchor: usize,
    /// Moving end of the selection and caret position (byte offset).
    pub caret: usize,
    pub multiline: bool,
    /// IME composition range (byte offsets), shown underlined.
    pub marked: Option<Range<usize>>,
}

/// UTF-16 offset of a byte offset.
pub fn byte_to_utf16(s: &str, byte: usize) -> usize {
    s[..clamp_boundary(s, byte)].chars().map(char::len_utf16).sum()
}

/// Byte offset of a UTF-16 offset (clamped; never splits a char).
pub fn utf16_to_byte(s: &str, utf16: usize) -> usize {
    let mut units = 0;
    for (i, c) in s.char_indices() {
        if units >= utf16 {
            return i;
        }
        units += c.len_utf16();
    }
    s.len()
}

pub fn utf16_range_to_bytes(s: &str, r: &Range<usize>) -> Range<usize> {
    utf16_to_byte(s, r.start)..utf16_to_byte(s, r.end.max(r.start))
}

pub fn byte_range_to_utf16(s: &str, r: &Range<usize>) -> Range<usize> {
    byte_to_utf16(s, r.start)..byte_to_utf16(s, r.end)
}

fn prev_boundary(s: &str, i: usize) -> usize {
    s[..i].char_indices().next_back().map(|(b, _)| b).unwrap_or(0)
}

fn next_boundary(s: &str, i: usize) -> usize {
    s[i..].chars().next().map(|c| i + c.len_utf8()).unwrap_or(s.len())
}

/// Clamps a byte offset to the nearest char boundary at or before it.
pub fn clamp_boundary(s: &str, mut i: usize) -> usize {
    i = i.min(s.len());
    while !s.is_char_boundary(i) {
        i -= 1;
    }
    i
}

impl TextField {
    pub fn new(text: impl Into<String>, multiline: bool) -> Self {
        let text = text.into();
        let end = text.len();
        Self { text, anchor: end, caret: end, multiline, marked: None }
    }

    pub fn selection(&self) -> Range<usize> {
        self.anchor.min(self.caret)..self.anchor.max(self.caret)
    }

    pub fn has_selection(&self) -> bool {
        self.anchor != self.caret
    }

    pub fn selected_text(&self) -> &str {
        &self.text[self.selection()]
    }

    pub fn select_all(&mut self) {
        self.anchor = 0;
        self.caret = self.text.len();
    }

    pub fn clear(&mut self) {
        self.text.clear();
        self.anchor = 0;
        self.caret = 0;
    }

    /// Places the caret; `extend` keeps the anchor (Shift or drag).
    pub fn set_caret(&mut self, index: usize, extend: bool) {
        self.caret = clamp_boundary(&self.text, index);
        if !extend {
            self.anchor = self.caret;
        }
    }

    /// Replaces the selection (or inserts at the caret).
    pub fn insert(&mut self, s: &str) {
        let s = self.normalize(s);
        self.marked = None;
        let range = self.selection();
        self.text.replace_range(range.clone(), &s);
        self.caret = range.start + s.len();
        self.anchor = self.caret;
    }

    fn normalize(&self, s: &str) -> String {
        if self.multiline { s.replace("\r\n", "\n") } else { s.replace(['\r', '\n'], " ") }
    }

    /// Target of a platform text replacement: the given UTF-16 range, else
    /// the composition, else the selection.
    fn target(&self, range_utf16: Option<Range<usize>>) -> Range<usize> {
        match range_utf16 {
            Some(r) => utf16_range_to_bytes(&self.text, &r),
            None => self.marked.clone().unwrap_or_else(|| self.selection()),
        }
    }

    /// Commits text from the platform (typing or an IME commit).
    pub fn replace_utf16(&mut self, range_utf16: Option<Range<usize>>, new: &str) {
        let range = self.target(range_utf16);
        let new = self.normalize(new);
        self.text.replace_range(range.clone(), &new);
        self.caret = range.start + new.len();
        self.anchor = self.caret;
        self.marked = None;
    }

    /// Updates the IME composition; `selected_utf16` is relative to `new`.
    pub fn replace_and_mark_utf16(&mut self, range_utf16: Option<Range<usize>>, new: &str, selected_utf16: Option<Range<usize>>) {
        let range = self.target(range_utf16);
        let new = self.normalize(new);
        self.text.replace_range(range.clone(), &new);
        self.marked = (!new.is_empty()).then(|| range.start..range.start + new.len());
        match selected_utf16 {
            Some(sel) => {
                let sel = utf16_range_to_bytes(&new, &sel);
                self.anchor = range.start + sel.start;
                self.caret = range.start + sel.end;
            }
            None => {
                self.caret = range.start + new.len();
                self.anchor = self.caret;
            }
        }
    }

    pub fn unmark(&mut self) {
        self.marked = None;
    }

    /// Removes and returns the selection.
    pub fn cut(&mut self) -> String {
        let taken = self.selected_text().to_owned();
        self.insert("");
        taken
    }

    /// Applies an editing (non-text) keystroke; returns false otherwise.
    /// Printable text is not handled here: it comes through the platform
    /// input handler (`replace_utf16`) so IMEs and dead keys work.
    /// Clipboard shortcuts are routed by the caller (keymap `text` context).
    pub fn handle(&mut self, keystroke: &Keystroke) -> bool {
        let m = &keystroke.modifiers;
        if m.control || m.platform || m.alt || self.marked.is_some() {
            return false;
        }
        let extend = m.shift;
        match keystroke.key.as_str() {
            "left" => {
                let to = if self.has_selection() && !extend { self.selection().start } else { prev_boundary(&self.text, self.caret) };
                self.set_caret(to, extend);
            }
            "right" => {
                let to = if self.has_selection() && !extend { self.selection().end } else { next_boundary(&self.text, self.caret) };
                self.set_caret(to, extend);
            }
            "home" => self.set_caret(self.line_start(), extend),
            "end" => self.set_caret(self.line_end(), extend),
            "backspace" => {
                if !self.has_selection() {
                    self.anchor = prev_boundary(&self.text, self.caret);
                }
                self.insert("");
            }
            "delete" => {
                if !self.has_selection() {
                    self.anchor = next_boundary(&self.text, self.caret);
                }
                self.insert("");
            }
            "enter" if self.multiline => self.insert("\n"),
            _ => return false,
        }
        true
    }

    fn line_start(&self) -> usize {
        self.text[..self.caret].rfind('\n').map(|i| i + 1).unwrap_or(0)
    }

    fn line_end(&self) -> usize {
        self.text[self.caret..].find('\n').map(|i| self.caret + i).unwrap_or(self.text.len())
    }
}

/// Text menu row (spec/fixtures/text-menu.json).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TextMenuRow {
    Cut,
    Copy,
    Paste,
    Sep,
    SelectAll,
    Clear,
}

impl TextMenuRow {
    pub fn id(self) -> &'static str {
        match self {
            TextMenuRow::Cut => "cut",
            TextMenuRow::Copy => "copy",
            TextMenuRow::Paste => "paste",
            TextMenuRow::Sep => "sep",
            TextMenuRow::SelectAll => "selectAll",
            TextMenuRow::Clear => "clear",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            TextMenuRow::Cut => "Cut",
            TextMenuRow::Copy => "Copy",
            TextMenuRow::Paste => "Paste",
            TextMenuRow::Sep => "",
            TextMenuRow::SelectAll => "Select all",
            TextMenuRow::Clear => "Clear",
        }
    }
}

/// Rows and their enabled state for an editable or read-only text.
pub fn text_menu_rows(editable: bool, text_len: usize, selection: Range<usize>, clipboard_has_text: bool) -> Vec<(TextMenuRow, bool)> {
    let selected = !selection.is_empty();
    let has_text = text_len > 0;
    if editable {
        vec![
            (TextMenuRow::Cut, selected),
            (TextMenuRow::Copy, selected),
            (TextMenuRow::Paste, clipboard_has_text),
            (TextMenuRow::Sep, true),
            (TextMenuRow::SelectAll, has_text),
            (TextMenuRow::Clear, has_text),
        ]
    } else {
        vec![(TextMenuRow::Copy, selected), (TextMenuRow::SelectAll, has_text)]
    }
}

/// Layout handle of a rendered text, for mapping mouse positions to offsets.
#[derive(Clone, Default)]
pub struct TextHit {
    layout: TextLayout,
    painted: Rc<Cell<bool>>,
}

impl TextHit {
    /// Window-space bounds of a byte range on its first line, for IME
    /// candidate windows. None before the first paint.
    pub fn range_bounds(&self, range: Range<usize>) -> Option<Bounds<Pixels>> {
        if !self.painted.get() {
            return None;
        }
        let height = self.layout.line_height();
        let start = self.layout.position_for_index(range.start)?;
        let end = self.layout.position_for_index(range.end).filter(|e| e.y == start.y).unwrap_or(start);
        Some(Bounds::new(start, size((end.x - start.x).max(px(1.)), height)))
    }

    /// Byte offset under a window position, or None before the first paint.
    pub fn index_at(&self, position: Point<Pixels>) -> Option<usize> {
        if !self.painted.get() {
            return None;
        }
        Some(match self.layout.index_for_position(position) {
            Ok(i) | Err(i) => i,
        })
    }
}

/// Renders `text` with a selection highlight and an optional caret. The
/// returned element has id `id`; callers attach mouse handlers to it and use
/// the `TextHit` to resolve positions.
pub fn selectable(
    id: impl Into<gpui::ElementId>,
    text: impl Into<SharedString>,
    selection: Range<usize>,
    caret: Option<usize>,
    marked: Option<Range<usize>>,
    colors: &Colors,
) -> (Stateful<gpui::Div>, TextHit) {
    let text: SharedString = text.into();
    let selection = clamp_boundary(&text, selection.start)..clamp_boundary(&text, selection.end);
    let mut highlights = Vec::new();
    // Composition: underlined; a selection inside it is the IME's segment.
    let marked = marked.map(|m| clamp_boundary(&text, m.start)..clamp_boundary(&text, m.end)).filter(|m| !m.is_empty());
    let underline = HighlightStyle {
        underline: Some(gpui::UnderlineStyle { thickness: px(1.), color: Some(colors.text), wavy: false }),
        ..Default::default()
    };
    let sel_style = HighlightStyle { background_color: Some(colors.accent.opacity(0.35)), ..Default::default() };
    match &marked {
        Some(m) => {
            // Highlights must not overlap: split the composition around the selection.
            let s = selection.start.clamp(m.start, m.end)..selection.end.clamp(m.start, m.end);
            if s.is_empty() {
                highlights.push((m.clone(), underline));
            } else {
                if m.start < s.start {
                    highlights.push((m.start..s.start, underline));
                }
                highlights.push((s.clone(), HighlightStyle { background_color: sel_style.background_color, ..underline }));
                if s.end < m.end {
                    highlights.push((s.end..m.end, underline));
                }
            }
        }
        None if !selection.is_empty() => highlights.push((selection, sel_style)),
        None => {}
    }
    let styled = if highlights.is_empty() { StyledText::new(text.clone()) } else { StyledText::new(text.clone()).with_highlights(highlights) };
    let hit = TextHit { layout: styled.layout().clone(), painted: Rc::new(Cell::new(false)) };
    let marker = hit.clone();
    let caret_color = colors.accent;
    let overlay = canvas(
        |_, _, _| {},
        move |_bounds: Bounds<Pixels>, _, window, _| {
            marker.painted.set(true);
            if let Some(index) = caret {
                let line_height = marker.layout.line_height();
                let origin = marker.layout.position_for_index(index).unwrap_or_else(|| marker.layout.bounds().origin);
                window.paint_quad(fill(Bounds::new(point(origin.x, origin.y), size(px(1.5), line_height)), caret_color));
            }
        },
    )
    .absolute()
    .size_full();
    let element = div()
        .id(id.into())
        .relative()
        .cursor_text()
        .child(styled)
        .child(overlay);
    (element, hit)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::Value;

    fn key(k: &str, ch: Option<&str>, shift: bool) -> Keystroke {
        Keystroke {
            key: k.into(),
            key_char: ch.map(Into::into),
            modifiers: gpui::Modifiers { shift, ..Default::default() },
            ..Default::default()
        }
    }

    #[test]
    fn edits_at_the_caret_with_unicode() {
        let mut f = TextField::new("héllo", false);
        f.handle(&key("left", None, false));
        f.handle(&key("left", None, false));
        f.handle(&key("backspace", None, false));
        assert!(!f.handle(&key("x", Some("x"), false)), "printable keys come through the input handler");
        f.replace_utf16(None, "x");
        assert_eq!(f.text, "héxlo");
        f.handle(&key("enter", None, false));
        assert_eq!(f.text, "héxlo", "single-line ignores enter");
        f.insert("a\nb");
        assert_eq!(f.text, "héxa blo");
    }

    #[test]
    fn shift_arrows_select_and_typing_replaces_the_selection() {
        let mut f = TextField::new("héllo", false);
        f.handle(&key("left", None, true));
        f.handle(&key("left", None, true));
        assert_eq!(f.selected_text(), "lo");
        f.replace_utf16(None, "z");
        assert_eq!(f.text, "hélz");
        f.select_all();
        assert_eq!(f.cut(), "hélz");
        assert!(f.text.is_empty());
    }

    #[test]
    fn backspace_deletes_selection_and_plain_left_collapses_it() {
        let mut f = TextField::new("abcdef", false);
        f.set_caret(1, false);
        f.set_caret(4, true);
        f.handle(&key("left", None, false));
        assert_eq!((f.anchor, f.caret), (1, 1));
        f.set_caret(3, true);
        f.handle(&key("backspace", None, false));
        assert_eq!(f.text, "adef");
    }

    #[test]
    fn multiline_home_end_and_delete() {
        let mut f = TextField::new("ab\ncd", true);
        f.handle(&key("home", None, false));
        assert_eq!(f.caret, 3);
        f.handle(&key("delete", None, false));
        assert_eq!(f.text, "ab\nd");
        f.handle(&key("enter", None, false));
        assert_eq!(f.text, "ab\n\nd");
        assert!(!f.handle(&Keystroke { key: "c".into(), modifiers: gpui::Modifiers::control(), ..Default::default() }));
    }

    #[test]
    fn caret_clamps_inside_multibyte_chars() {
        let mut f = TextField::new("é", false);
        f.set_caret(1, false);
        assert_eq!(f.caret, 0);
    }

    #[test]
    fn utf16_offsets_round_trip_without_splitting_scalars() {
        let s = "a😀é漢";
        assert_eq!(byte_to_utf16(s, s.len()), 5);
        assert_eq!(utf16_to_byte(s, 3), 5);
        assert_eq!(utf16_to_byte(s, 2), 5, "inside a surrogate pair rounds up to the scalar end");
        assert_eq!(utf16_to_byte(s, 99), s.len());
        assert_eq!(byte_to_utf16(s, 2), 1, "inside a UTF-8 scalar rounds down");
    }

    #[test]
    fn composition_blocks_editing_keys() {
        let mut f = TextField::new("ab", false);
        f.replace_and_mark_utf16(None, "か", None);
        assert!(!f.handle(&key("backspace", None, false)));
        assert_eq!(f.text, "abか");
    }

    #[test]
    fn text_input_fixture() {
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../spec/fixtures/text-input.json");
        let data: Value = serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap();
        let r16 = |v: &Value| v.as_array().map(|a| a[0].as_u64().unwrap() as usize..a[1].as_u64().unwrap() as usize);
        for case in data["cases"].as_array().unwrap() {
            let text = case["text"].as_str().unwrap();
            let mut f = TextField::new(text, case["multiline"].as_bool().unwrap());
            f.anchor = utf16_to_byte(text, case["anchor"].as_u64().unwrap() as usize);
            f.caret = utf16_to_byte(text, case["caret"].as_u64().unwrap() as usize);
            for op in case["ops"].as_array().unwrap() {
                match op[0].as_str().unwrap() {
                    "commit" => f.replace_utf16(r16(&op[1]), op[2].as_str().unwrap()),
                    "mark" => f.replace_and_mark_utf16(r16(&op[1]), op[2].as_str().unwrap(), r16(&op[3])),
                    "unmark" => f.unmark(),
                    other => panic!("unknown op {other}"),
                }
            }
            let sel = byte_range_to_utf16(&f.text, &f.selection());
            let got = serde_json::json!({
                "text": f.text,
                "marked": f.marked.as_ref().map(|m| { let r = byte_range_to_utf16(&f.text, m); serde_json::json!([r.start, r.end]) }),
                "selection": [sel.start, sel.end],
            });
            assert_eq!(got, case["expected"], "{}", case["id"]);
        }
    }

    #[test]
    fn text_menu_fixture() {
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../spec/fixtures/text-menu.json");
        let data: Value = serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap();
        for case in data["cases"].as_array().unwrap() {
            let sel = case["selection"].as_array().unwrap();
            let range = sel[0].as_u64().unwrap() as usize..sel[1].as_u64().unwrap() as usize;
            let rows = text_menu_rows(case["kind"] == "input", case["textLen"].as_u64().unwrap() as usize, range, case["clipboard"].as_bool().unwrap());
            let got: Vec<Value> = rows.iter().map(|(r, on)| serde_json::json!([r.id(), on])).collect();
            assert_eq!(Value::Array(got), case["expected"], "{}", case["id"]);
        }
    }
}
