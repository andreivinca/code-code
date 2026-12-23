//! What a plugin shows in a tab, and the results of a query: rows under columns, or text.

use code_code_core::plugin::view::{Grid, RowState, View, ViewBody};
use ratatui::crossterm::event::{KeyCode, KeyEvent};
use ratatui::layout::Rect;
use ratatui::style::{Modifier, Style};

use code_code_tui_kit::theme;
use crate::ui::{ListState, Painter, text};

/// The widest a column gets before its cells are cut.
const MAX_COLUMN: usize = 40;
/// The rows whose cells say how wide a column is.
const MEASURED: usize = 200;

/// Where a view is scrolled to.
#[derive(Default)]
pub struct ViewState {
    pub list: ListState,
    /// The first column that shows.
    first: usize,
    rows: usize,
}

impl ViewState {
    pub fn key(&mut self, key: KeyEvent) {
        match key.code {
            KeyCode::Up => self.list.move_by(-1, self.rows),
            KeyCode::Down => self.list.move_by(1, self.rows),
            KeyCode::PageUp => self.list.move_by(-20, self.rows),
            KeyCode::PageDown => self.list.move_by(20, self.rows),
            KeyCode::Home => self.list.select(0),
            KeyCode::End => self.list.move_by(self.rows as isize, self.rows),
            KeyCode::Left => self.first = self.first.saturating_sub(1),
            KeyCode::Right => self.first += 1,
            _ => {}
        }
    }

    pub fn draw(&mut self, painter: &mut Painter, area: Rect, has_keyboard: bool, view: &View) {
        if area.height < 3 {
            return;
        }
        let (status, color) = match &view.error {
            Some(error) => (error.as_str(), theme::ERROR),
            None => (view.status.as_str(), theme::MUTED),
        };
        painter.text(area.x + 1, area.bottom() - 1, area.width.saturating_sub(2), &status.replace('\n', " "), color);
        let body = Rect { height: area.height - 1, ..area };
        match &view.body {
            ViewBody::Text(says) => self.draw_text(painter, body, says),
            ViewBody::Grid(grid) => self.draw_grid(painter, body, has_keyboard, grid),
        }
    }

    fn draw_text(&mut self, painter: &mut Painter, area: Rect, says: &str) {
        let lines = text::wrap(says, usize::from(area.width.saturating_sub(3)));
        self.rows = lines.len();
        let shown = self.list.visible(lines.len(), area.height);
        painter.scrollbar(area, shown.start, lines.len());
        for (row, line) in lines[shown].iter().enumerate() {
            painter.text(area.x + 1, area.y + row as u16, area.width.saturating_sub(2), line, theme::FOREGROUND);
        }
    }

    fn draw_grid(&mut self, painter: &mut Painter, area: Rect, has_keyboard: bool, grid: &Grid) {
        self.rows = grid.rows.len();
        self.first = self.first.min(grid.columns.len().saturating_sub(1));
        let widths: Vec<usize> = grid.columns.iter().enumerate().map(|(ix, column)| {
            let cells = grid.rows.iter().take(MEASURED).filter_map(|row| row.cells.get(ix)).map(|cell| text::width(cell.shown()));
            cells.chain([text::width(&column.name)]).max().unwrap_or_default().clamp(1, MAX_COLUMN)
        }).collect();
        let body = Rect { y: area.y + 1, height: area.height - 1, ..area };
        let shown = self.list.visible(grid.rows.len(), body.height);
        painter.fill(Rect { height: 1, ..area }, theme::POPOVER);
        painter.scrollbar(body, shown.start, grid.rows.len());
        for (line, ix) in shown.clone().enumerate() {
            let line = Rect { y: body.y + line as u16, height: 1, width: body.width - 1, ..body };
            if has_keyboard && self.list.selected == ix {
                painter.select_row(line);
            }
        }
        let mut x = area.x + 1;
        for (ix, column) in grid.columns.iter().enumerate().skip(self.first) {
            let room = (area.right() - 1).saturating_sub(x);
            if room == 0 {
                break;
            }
            let width = (widths[ix] as u16).min(room);
            painter.text(x, area.y, width, &column.name, Style::new().fg(theme::BRIGHT).add_modifier(Modifier::BOLD));
            for (line, row) in grid.rows[shown.clone()].iter().enumerate() {
                let Some(cell) = row.cells.get(ix) else {
                    continue;
                };
                let color = match (row.state, cell.null) {
                    (RowState::Deleted, _) => theme::ERROR,
                    _ if row.is_changed(ix) => theme::GOLD,
                    (_, true) => theme::FAINT,
                    _ => theme::FOREGROUND,
                };
                let says = text::fit(&cell.shown().replace(['\n', '\r', '\t'], " "), usize::from(width));
                let skipped = match column.numeric {
                    true => width.saturating_sub(text::width(&says) as u16),
                    false => 0,
                };
                painter.text(x + skipped, body.y + line as u16, width - skipped, &says, color);
            }
            x += width + 2;
        }
    }
}
