//! Minimal text field model: a string and a caret, edited from keystrokes.
//! No IME composition (documented limitation); paste comes from the caller.
use clipdeck_theme::colors;
use gpui::{div, prelude::*, px, App, Div, Keystroke};

#[derive(Clone, Debug, Default, PartialEq)]
pub struct TextField {
    pub text: String,
    /// Caret as a char index.
    pub caret: usize,
    pub multiline: bool,
}

impl TextField {
    pub fn new(text: impl Into<String>, multiline: bool) -> Self {
        let text = text.into();
        let caret = text.chars().count();
        Self { text, caret, multiline }
    }

    fn byte(&self, char_index: usize) -> usize {
        self.text.char_indices().nth(char_index).map(|(b, _)| b).unwrap_or(self.text.len())
    }

    pub fn insert(&mut self, s: &str) {
        let s: String = if self.multiline { s.replace("\r\n", "\n") } else { s.replace(['\r', '\n'], " ") };
        let at = self.byte(self.caret);
        self.text.insert_str(at, &s);
        self.caret += s.chars().count();
    }

    /// Applies an editing keystroke; returns false when it is not an edit key.
    pub fn handle(&mut self, keystroke: &Keystroke) -> bool {
        let m = &keystroke.modifiers;
        if m.control || m.platform || m.alt {
            return false;
        }
        let len = self.text.chars().count();
        match keystroke.key.as_str() {
            "left" => self.caret = self.caret.saturating_sub(1),
            "right" => self.caret = (self.caret + 1).min(len),
            "home" => self.caret = self.line_start(),
            "end" => self.caret = self.line_end(),
            "backspace" => {
                if self.caret > 0 {
                    let (a, b) = (self.byte(self.caret - 1), self.byte(self.caret));
                    self.text.replace_range(a..b, "");
                    self.caret -= 1;
                }
            }
            "delete" => {
                if self.caret < len {
                    let (a, b) = (self.byte(self.caret), self.byte(self.caret + 1));
                    self.text.replace_range(a..b, "");
                }
            }
            "enter" if self.multiline => self.insert("\n"),
            _ => match &keystroke.key_char {
                Some(ch) if !ch.chars().any(char::is_control) => self.insert(ch),
                _ => return false,
            },
        }
        true
    }

    fn line_start(&self) -> usize {
        let before: Vec<char> = self.text.chars().take(self.caret).collect();
        before.iter().rposition(|c| *c == '\n').map(|i| i + 1).unwrap_or(0)
    }

    fn line_end(&self) -> usize {
        self.caret + self.text.chars().skip(self.caret).take_while(|c| *c != '\n').count()
    }

    /// Renders the text with a caret bar; each line is its own row.
    pub fn render(&self, focused: bool, placeholder: &str, cx: &App) -> Div {
        let c = colors(cx);
        if self.text.is_empty() && !focused {
            return div().text_color(c.text_tertiary).child(placeholder.to_string());
        }
        let mut rows = div().flex().flex_col();
        let mut index = 0;
        for line in self.text.split('\n') {
            let n = line.chars().count();
            let mut row = div().flex().min_h(px(18.)).whitespace_nowrap();
            if focused && (index..=index + n).contains(&self.caret) {
                let split = self.caret - index;
                let (a, b): (String, String) = (line.chars().take(split).collect(), line.chars().skip(split).collect());
                row = row.child(a).child(div().w(px(1.5)).h(px(16.)).bg(c.accent)).child(b);
            } else {
                row = row.child(line.to_string());
            }
            rows = rows.child(row);
            index += n + 1;
        }
        rows
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn key(k: &str, ch: Option<&str>) -> Keystroke {
        Keystroke { key: k.into(), key_char: ch.map(Into::into), ..Default::default() }
    }

    #[test]
    fn edits_at_the_caret_with_unicode() {
        let mut f = TextField::new("héllo", false);
        f.handle(&key("left", None));
        f.handle(&key("left", None));
        f.handle(&key("backspace", None));
        f.handle(&key("x", Some("x")));
        assert_eq!(f.text, "héxlo");
        f.handle(&key("enter", None));
        assert_eq!(f.text, "héxlo", "single-line ignores enter");
        f.insert("a\nb");
        assert_eq!(f.text, "héxa blo");
    }

    #[test]
    fn multiline_home_end_and_delete() {
        let mut f = TextField::new("ab\ncd", true);
        f.handle(&key("home", None));
        assert_eq!(f.caret, 3);
        f.handle(&key("delete", None));
        assert_eq!(f.text, "ab\nd");
        f.handle(&key("enter", None));
        assert_eq!(f.text, "ab\n\nd");
        assert!(!f.handle(&Keystroke { key: "c".into(), modifiers: gpui::Modifiers::control(), ..Default::default() }));
    }
}
