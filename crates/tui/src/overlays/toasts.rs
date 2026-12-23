//! What the user should know of, in the window's bottom right corner until dismissed.

use code_code_tui_kit::theme;
use ratatui::layout::Rect;
use ratatui::style::{Modifier, Style};

use crate::app::Action;
use crate::ui::{Painter, text};

/// The widest a toast gets, in columns.
const MAX_WIDTH: u16 = 64;
/// The most rows of a toast's message.
const MAX_ROWS: usize = 6;
/// The most toasts kept; the oldest go first.
const MOST: usize = 4;

struct Toast {
    title: String,
    message: String,
}

#[derive(Default)]
pub struct Toasts(Vec<Toast>);

impl Toasts {
    /// Show `message` under `title`, once if it shows already.
    pub fn show(&mut self, title: impl Into<String>, message: impl Into<String>) {
        let toast = Toast { title: title.into(), message: message.into() };
        self.0.retain(|shown| shown.title != toast.title || shown.message != toast.message);
        self.0.push(toast);
        let extra = self.0.len().saturating_sub(MOST);
        self.0.drain(..extra);
    }

    pub fn dismiss(&mut self, ix: usize) {
        if ix < self.0.len() {
            self.0.remove(ix);
        }
    }

    /// Draw them in `window`, the newest lowest.
    pub fn draw(&self, painter: &mut Painter, window: Rect) {
        let width = MAX_WIDTH.min(window.width.saturating_sub(2));
        if width < 12 {
            return;
        }
        let mut bottom = window.bottom().saturating_sub(1);
        for (ix, toast) in self.0.iter().enumerate().rev() {
            let mut rows = text::wrap(&toast.message, usize::from(width) - 4);
            rows.truncate(MAX_ROWS);
            let height = rows.len() as u16 + 3;
            if height > bottom.saturating_sub(window.y + 1) {
                return;
            }
            let area = Rect { x: window.right() - width - 1, y: bottom - height, width, height };
            painter.fill(area, theme::POPOVER);
            painter.frame(area, theme::BORDER);
            painter.hits.add(area, Action::Nothing);
            painter.text(area.x + 2, area.y + 1, width - 6, &toast.title, Style::new().fg(theme::BRIGHT).add_modifier(Modifier::BOLD));
            painter.button_before(area.right() - 1, area.y + 1, " × ", theme::MUTED, Action::DismissToast(ix));
            for (row, line) in rows.iter().enumerate() {
                painter.text(area.x + 2, area.y + 2 + row as u16, width - 4, line, theme::MUTED);
            }
            bottom = area.y;
        }
    }
}
