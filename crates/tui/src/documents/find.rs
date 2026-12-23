//! The bar that finds text in the document shown.

use code_code_tui_kit::theme;
use ratatui::crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use ratatui::layout::Rect;

use crate::app::Action;
use crate::ui::{Painter, TextField};

pub struct FindBar {
    pub field: TextField,
    /// Whether the keys go to it, rather than to the text.
    pub has_keyboard: bool,
}

impl FindBar {
    /// A bar looking for `text`.
    pub fn new(text: Option<String>) -> Self {
        let mut field = TextField::new("Find");
        field.set(text.unwrap_or_default());
        Self { field, has_keyboard: true }
    }

    pub fn key(&mut self, key: KeyEvent) -> Option<Action> {
        match key.code {
            KeyCode::Esc => return Some(Action::CloseFind),
            KeyCode::Enter => return Some(Action::StepFind(!key.modifiers.contains(KeyModifiers::SHIFT))),
            KeyCode::Down => return Some(Action::StepFind(true)),
            KeyCode::Up => return Some(Action::StepFind(false)),
            _ => {
                self.field.key(key);
            }
        }
        None
    }

    /// Draw it in the row `area`; `at` is which of the `total` places found is selected.
    pub fn draw(&self, painter: &mut Painter, area: Rect, at: Option<usize>, total: usize, has_keyboard: bool) {
        painter.fill(area, theme::POPOVER);
        let mut right = painter.button_before(area.right(), area.y, " × ", theme::MUTED, Action::CloseFind);
        right = painter.button_before(right, area.y, " ↓ ", theme::FOREGROUND, Action::StepFind(true));
        right = painter.button_before(right, area.y, " ↑ ", theme::FOREGROUND, Action::StepFind(false));
        let says = match (self.field.is_empty(), at) {
            (true, _) => String::new(),
            (_, Some(at)) => format!(" {} of {total} ", at + 1),
            (_, None) if total == 0 => " No results ".into(),
            (_, None) => format!(" {total} found "),
        };
        right = painter.text_before(right, area.y, &says, theme::MUTED);
        self.field.draw(painter, Rect { width: right.saturating_sub(area.x), ..area }, has_keyboard && self.has_keyboard);
    }
}
