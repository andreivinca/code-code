//! The bars at the top and bottom of the window.

pub mod status;
pub mod threads;
pub mod title;

use code_code_tui_kit::theme;
use ratatui::layout::Rect;

use crate::ui::Painter;

pub use status::StatusBar;
pub use threads::ThreadSwitch;
pub use title::TitleBar;

/// The header of a panel, which says `title`, brighter while the panel has the keyboard.
pub fn header(painter: &mut Painter, area: Rect, title: &str, has_keyboard: bool) -> Rect {
    header_after(painter, area, 0, title, has_keyboard)
}

/// [`header`], whose title leaves `taken` columns free before it.
pub fn header_after(painter: &mut Painter, area: Rect, taken: u16, title: &str, has_keyboard: bool) -> Rect {
    let line = Rect { height: 1.min(area.height), ..area };
    painter.fill(area, theme::SIDEBAR);
    let color = match has_keyboard {
        true => theme::ACCENT,
        false => theme::FOREGROUND,
    };
    painter.text(line.x + 1 + taken, line.y, line.width.saturating_sub(2 + taken), title, ratatui::style::Style::new().fg(color).add_modifier(ratatui::style::Modifier::BOLD));
    line
}
