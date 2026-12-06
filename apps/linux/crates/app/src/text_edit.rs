//! Editable text with a caret and a selection, shared by every text input
//! (search, clip editor, board rename). Positions are char indices, never byte
//! offsets, so multi-byte text cannot be split mid-character.

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct TextBuffer {
    text: String,
    /// Caret position (char index).
    caret: usize,
    /// Selection anchor; the selection spans anchor..caret when they differ.
    anchor: usize,
}

impl From<&str> for TextBuffer { fn from(s: &str) -> Self { Self::new(s) } }
impl From<String> for TextBuffer { fn from(s: String) -> Self { Self::new(s) } }

fn is_word(c: char) -> bool { c.is_alphanumeric() || c == '_' }

impl TextBuffer {
    pub fn new(text: impl Into<String>) -> Self {
        let text = text.into();
        let n = text.chars().count();
        Self { text, caret: n, anchor: n }
    }

    pub fn text(&self) -> &str { &self.text }
    pub fn into_text(self) -> String { self.text }
    pub fn is_empty(&self) -> bool { self.text.is_empty() }
    pub fn len(&self) -> usize { self.text.chars().count() }
    pub fn caret(&self) -> usize { self.caret }

    fn byte(&self, idx: usize) -> usize {
        self.text.char_indices().nth(idx).map(|(b, _)| b).unwrap_or(self.text.len())
    }

    /// Ordered selection range, `None` when collapsed.
    pub fn selection(&self) -> Option<(usize, usize)> {
        (self.anchor != self.caret).then(|| (self.anchor.min(self.caret), self.anchor.max(self.caret)))
    }

    pub fn selected_text(&self) -> Option<&str> {
        let (a, b) = self.selection()?;
        Some(&self.text[self.byte(a)..self.byte(b)])
    }

    pub fn clear(&mut self) { *self = Self::default(); }

    pub fn select_all(&mut self) { self.anchor = 0; self.caret = self.len(); }

    /// Place the caret; with `extend`, keep the anchor to grow the selection.
    pub fn set_caret(&mut self, idx: usize, extend: bool) {
        self.caret = idx.min(self.len());
        if !extend { self.anchor = self.caret; }
    }

    pub fn select_range(&mut self, a: usize, b: usize) {
        let n = self.len();
        self.anchor = a.min(n);
        self.caret = b.min(n);
    }

    /// Range of the word (or run of non-word, non-space chars) at `idx`.
    pub fn word_at(&self, idx: usize) -> (usize, usize) {
        let chars: Vec<char> = self.text.chars().collect();
        if chars.is_empty() { return (0, 0); }
        let i = idx.min(chars.len() - 1);
        let class = |c: char| if is_word(c) { 0 } else if c.is_whitespace() { 1 } else { 2 };
        let k = class(chars[i]);
        let mut a = i;
        while a > 0 && class(chars[a - 1]) == k { a -= 1; }
        let mut b = i + 1;
        while b < chars.len() && class(chars[b]) == k { b += 1; }
        (a, b)
    }

    /// Range of the line (without its newline) containing `idx`.
    pub fn line_at(&self, idx: usize) -> (usize, usize) {
        let chars: Vec<char> = self.text.chars().collect();
        let i = idx.min(chars.len());
        let mut a = i;
        while a > 0 && chars[a - 1] != '\n' { a -= 1; }
        let mut b = i;
        while b < chars.len() && chars[b] != '\n' { b += 1; }
        (a, b)
    }

    pub fn move_left(&mut self, extend: bool) {
        match self.selection() {
            Some((a, _)) if !extend => self.set_caret(a, false),
            _ => self.set_caret(self.caret.saturating_sub(1), extend),
        }
    }

    pub fn move_right(&mut self, extend: bool) {
        match self.selection() {
            Some((_, b)) if !extend => self.set_caret(b, false),
            _ => self.set_caret(self.caret + 1, extend),
        }
    }

    pub fn home(&mut self, extend: bool) { let (a, _) = self.line_at(self.caret); self.set_caret(a, extend); }
    pub fn end(&mut self, extend: bool) { let (_, b) = self.line_at(self.caret); self.set_caret(b, extend); }

    /// Remove the selection, returning whether anything was removed.
    pub fn delete_selection(&mut self) -> bool {
        let Some((a, b)) = self.selection() else { return false };
        let (ba, bb) = (self.byte(a), self.byte(b));
        self.text.replace_range(ba..bb, "");
        self.anchor = a;
        self.caret = a;
        true
    }

    /// Replace the selection (or insert at the caret).
    pub fn insert(&mut self, s: &str) {
        self.delete_selection();
        let at = self.byte(self.caret);
        self.text.insert_str(at, s);
        self.caret += s.chars().count();
        self.anchor = self.caret;
    }

    pub fn backspace(&mut self) {
        if self.delete_selection() || self.caret == 0 { return; }
        self.anchor = self.caret - 1;
        self.delete_selection();
    }

    pub fn delete_forward(&mut self) {
        if self.delete_selection() || self.caret >= self.len() { return; }
        self.anchor = self.caret + 1;
        self.delete_selection();
    }

    /// Cut: returns the removed text, if any was selected.
    pub fn cut(&mut self) -> Option<String> {
        let s = self.selected_text()?.to_string();
        self.delete_selection();
        Some(s)
    }
}

/// Which text input a paste result is meant for. Results whose target is no
/// longer focused are dropped as stale.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TextTarget { Query, Editor, Rename }

/// Strip control characters for single-line inputs; keep newlines and tabs for
/// the multi-line editor.
pub fn sanitize(s: &str, multiline: bool) -> String {
    if multiline {
        s.replace("\r\n", "\n").chars().filter(|&c| c == '\n' || c == '\t' || !c.is_control()).collect()
    } else {
        s.chars().map(|c| if c == '\n' || c == '\t' { ' ' } else { c }).filter(|c| !c.is_control()).collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn new_places_caret_at_end_without_selection() {
        let b = TextBuffer::new("héllo");
        assert_eq!(b.caret(), 5);
        assert_eq!(b.selection(), None);
    }

    #[test]
    fn insert_replaces_selection_and_handles_multibyte() {
        let mut b = TextBuffer::new("aé😀b");
        b.select_range(1, 3);
        assert_eq!(b.selected_text(), Some("é😀"));
        b.insert("Z");
        assert_eq!(b.text(), "aZb");
        assert_eq!(b.caret(), 2);
    }

    #[test]
    fn backspace_and_delete_respect_caret_and_selection() {
        let mut b = TextBuffer::new("abcd");
        b.set_caret(2, false);
        b.backspace();
        assert_eq!((b.text(), b.caret()), ("acd", 1));
        b.delete_forward();
        assert_eq!((b.text(), b.caret()), ("ad", 1));
        b.set_caret(0, false);
        b.backspace();
        assert_eq!(b.text(), "ad");
        b.select_all();
        b.backspace();
        assert!(b.is_empty());
    }

    #[test]
    fn shift_arrows_extend_and_plain_arrows_collapse() {
        let mut b = TextBuffer::new("abcd");
        b.set_caret(1, false);
        b.move_right(true);
        b.move_right(true);
        assert_eq!(b.selected_text(), Some("bc"));
        b.move_left(false);
        assert_eq!((b.caret(), b.selection()), (1, None));
    }

    #[test]
    fn cut_returns_selection_and_removes_it() {
        let mut b = TextBuffer::new("hello world");
        b.select_range(6, 11);
        assert_eq!(b.cut().as_deref(), Some("world"));
        assert_eq!(b.text(), "hello ");
        assert_eq!(b.cut(), None);
    }

    #[test]
    fn word_and_line_ranges() {
        let b = TextBuffer::new("one two_3, x\nnext line");
        assert_eq!(b.word_at(5), (4, 9));
        assert_eq!(b.word_at(3), (3, 4));
        assert_eq!(b.line_at(2), (0, 12));
        assert_eq!(b.line_at(15), (13, 22));
    }

    #[test]
    fn home_end_work_per_line() {
        let mut b = TextBuffer::new("ab\ncd");
        b.set_caret(4, false);
        b.home(true);
        assert_eq!(b.selected_text(), Some("c"));
        b.end(false);
        assert_eq!(b.caret(), 5);
    }

    #[test]
    fn sanitize_single_and_multi_line() {
        assert_eq!(sanitize("a\r\nb\tc\u{7}", false), "a b c");
        assert_eq!(sanitize("a\r\nb\tc\u{7}", true), "a\nb\tc");
    }
}
