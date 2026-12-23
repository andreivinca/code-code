//! A line of text the user types: a search, a name, an answer.

use ratatui::crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use ratatui::layout::{Position, Rect};
use ratatui::style::Style;

use crate::{Painter, text, theme};

#[derive(Clone, Debug, Default)]
pub struct TextField {
    text: String,
    /// The character the caret is before.
    caret: usize,
    /// Shown while it is empty.
    pub placeholder: String,
    /// Whether what is typed stays hidden (a password).
    secret: bool,
}

impl TextField {
    pub fn new(placeholder: impl Into<String>) -> Self {
        Self { placeholder: placeholder.into(), ..Self::default() }
    }

    /// Keep what is typed hidden, when `secret`.
    pub fn hiding(mut self, secret: bool) -> Self {
        self.secret = secret;
        self
    }

    pub fn text(&self) -> &str {
        &self.text
    }

    pub fn is_empty(&self) -> bool {
        self.text.is_empty()
    }

    /// Hold `text`, with the caret at its end.
    pub fn set(&mut self, text: impl Into<String>) {
        self.text = text.into();
        self.caret = self.text.chars().count();
    }

    /// Type `text`, its line breaks as spaces.
    pub fn insert(&mut self, text: &str) {
        let text = text.trim_end_matches(['\r', '\n']).replace(['\r', '\n'], " ");
        self.text.insert_str(self.byte(self.caret), &text);
        self.caret += text.chars().count();
    }

    fn byte(&self, ix: usize) -> usize {
        text::byte_of(&self.text, ix)
    }

    fn remove(&mut self, from: usize, to: usize) {
        self.text.replace_range(self.byte(from)..self.byte(to), "");
        self.caret = from;
    }

    /// Edit as `key` says; `false` when it is no key of a field.
    pub fn key(&mut self, key: KeyEvent) -> bool {
        let len = self.text.chars().count();
        let words = key.modifiers.intersects(KeyModifiers::CONTROL | KeyModifiers::ALT);
        match key.code {
            KeyCode::Char('u') if key.modifiers == KeyModifiers::CONTROL => self.remove(0, self.caret),
            KeyCode::Char('w') if key.modifiers == KeyModifiers::CONTROL => self.remove(text::word_left(&self.text, self.caret), self.caret),
            KeyCode::Char(c) if !words => self.insert(c.encode_utf8(&mut [0; 4])),
            KeyCode::Backspace if words => self.remove(text::word_left(&self.text, self.caret), self.caret),
            KeyCode::Backspace => self.remove(self.caret.saturating_sub(1), self.caret),
            KeyCode::Delete => self.remove(self.caret, (self.caret + 1).min(len)),
            KeyCode::Left if words => self.caret = text::word_left(&self.text, self.caret),
            KeyCode::Right if words => self.caret = text::word_right(&self.text, self.caret),
            KeyCode::Left => self.caret = self.caret.saturating_sub(1),
            KeyCode::Right => self.caret = (self.caret + 1).min(len),
            KeyCode::Home => self.caret = 0,
            KeyCode::End => self.caret = len,
            _ => return false,
        }
        true
    }

    /// Draw it in the row `area`, with the caret in it while it is `focused`.
    pub fn draw<T: Clone>(&self, painter: &mut Painter<T>, area: Rect, focused: bool) {
        painter.fill(area, theme::INPUT);
        let inside = Rect { x: area.x + 1, width: area.width.saturating_sub(2), ..area };
        if inside.is_empty() {
            return;
        }
        let shown = match self.secret {
            true => "•".repeat(self.text.chars().count()),
            false => self.text.clone(),
        };
        if shown.is_empty() {
            painter.text(inside.x, inside.y, inside.width, &self.placeholder, theme::MUTED);
        }
        let caret = text::column_of(&shown, self.caret);
        let skipped = (caret + 1).saturating_sub(usize::from(inside.width));
        painter.cells(inside, skipped, &shown, Style::new().fg(theme::FOREGROUND));
        if focused {
            painter.caret = Some(Position { x: inside.x + (caret - skipped) as u16, y: inside.y });
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn press(field: &mut TextField, code: KeyCode, modifiers: KeyModifiers) {
        assert!(field.key(KeyEvent::new(code, modifiers)));
    }

    #[test]
    fn a_field_edits_at_its_caret() {
        let mut field = TextField::default();
        field.insert("ñandú run\n");
        press(&mut field, KeyCode::Backspace, KeyModifiers::ALT);
        press(&mut field, KeyCode::Home, KeyModifiers::NONE);
        press(&mut field, KeyCode::Delete, KeyModifiers::NONE);
        press(&mut field, KeyCode::Char('N'), KeyModifiers::SHIFT);
        assert_eq!((field.text(), field.caret), ("Nandú ", 1));
        assert!(!field.key(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE)));
    }
}
