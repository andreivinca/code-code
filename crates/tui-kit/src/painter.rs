//! Drawing on the terminal's cells: areas, text and buttons.

use ratatui::buffer::Buffer;
use ratatui::layout::{Position, Rect};
use ratatui::style::{Color, Style};

use crate::{Hits, text, theme};

/// Draws on `buffer`; `T` says what the clicks on what it draws do.
pub struct Painter<'a, T> {
    pub buffer: &'a mut Buffer,
    pub hits: &'a mut Hits<T>,
    /// Where the pointer is.
    pub pointer: Position,
    /// Where the terminal's own caret goes; `None` hides it.
    pub caret: Option<Position>,
}

impl<T: Clone> Painter<'_, T> {
    pub fn is_hovered(&self, area: Rect) -> bool {
        area.contains(self.pointer)
    }

    /// Clear `area` and give it the background `color`.
    pub fn fill(&mut self, area: Rect, color: Color) {
        let area = area.intersection(self.buffer.area);
        for position in area.positions() {
            self.buffer[position].reset();
            self.buffer[position].set_bg(color).set_fg(theme::FOREGROUND);
        }
    }

    /// Give `area` the background `color`, keeping what is drawn on it.
    pub fn tint(&mut self, area: Rect, color: Color) {
        let area = area.intersection(self.buffer.area);
        self.buffer.set_style(area, Style::new().bg(color));
    }

    /// Mark the row `line` as the one selected with the keyboard, keeping what is drawn on it.
    pub fn select_row(&mut self, line: Rect) {
        self.tint(line, theme::SELECTION);
        self.hits.select(line);
    }

    /// Draw `line` from `x`, `y`, cut at `columns`; the columns it took.
    pub fn text(&mut self, x: u16, y: u16, columns: u16, line: &str, style: impl Into<Style>) -> u16 {
        let shown = text::fit(line, usize::from(columns));
        self.cells(Rect { x, y, width: columns, height: 1 }, 0, &shown, style.into()) as u16
    }

    /// Draw `line` so that it ends before `right`; the column it starts at.
    pub fn text_before(&mut self, right: u16, y: u16, line: &str, style: impl Into<Style>) -> u16 {
        let x = right.saturating_sub(text::width(line) as u16);
        self.text(x, y, right - x, line, style);
        x
    }

    /// Draw `line` in the row `area` as if it started `skipped` columns before it, with its
    /// tabs as spaces; the columns it takes, those skipped included.
    pub fn cells(&mut self, area: Rect, skipped: usize, line: &str, style: Style) -> usize {
        self.cells_from(area, skipped, 0, line, style)
    }

    /// As [`Self::cells`], for a part of a line that starts at column `at` of it; the
    /// column it ends at.
    pub fn cells_from(&mut self, area: Rect, skipped: usize, mut at: usize, part: &str, style: Style) -> usize {
        let area = area.intersection(self.buffer.area);
        let (from, to) = (skipped, skipped + usize::from(area.width));
        for c in part.chars() {
            let columns = text::char_width(c, at);
            let shown = at >= from && at + columns <= to && !area.is_empty();
            if shown && columns > 0 {
                let position = Position { x: area.x + (at - from) as u16, y: area.y };
                let mut bytes = [0; 4];
                let symbol = match c {
                    '\t' => " ",
                    c => &*c.encode_utf8(&mut bytes),
                };
                self.buffer[position].set_symbol(symbol).set_style(style);
                for after in 1..columns as u16 {
                    let cell = &mut self.buffer[Position { x: position.x + after, ..position }];
                    cell.reset();
                    cell.set_style(style);
                }
            } else if shown && at > from && !c.is_control() {
                self.append(area.x + (at - from) as u16 - 1, area.y, c);
            }
            at += columns;
        }
        at
    }

    /// Draw the parts of `line`, each in its style, in the row `area`.
    pub fn line(&mut self, area: Rect, line: &[(Style, String)]) {
        line.iter().fold(0, |at, (style, part)| self.cells_from(area, 0, at, part, *style));
    }

    /// Add `c`, which takes no column of its own (an accent), to the cell before it.
    fn append(&mut self, x: u16, y: u16, c: char) {
        let cell = &mut self.buffer[Position { x, y }];
        let symbol = format!("{}{c}", cell.symbol());
        cell.set_symbol(&symbol);
    }

    /// Draw a button `label` that does `action`; the columns it took.
    pub fn button(&mut self, x: u16, y: u16, label: &str, style: impl Into<Style>, action: impl Into<T>) -> u16 {
        let area = Rect { x, y, width: text::width(label) as u16, height: 1 };
        let mut style = style.into();
        if self.is_hovered(area) {
            style = style.bg(theme::ACTIVE).fg(theme::BRIGHT);
        }
        self.text(x, y, area.width, label, style);
        self.hits.add(area, action);
        area.width
    }

    /// As [`Self::button`], ending before `right`; the column it starts at.
    pub fn button_before(&mut self, right: u16, y: u16, label: &str, style: impl Into<Style>, action: impl Into<T>) -> u16 {
        let x = right.saturating_sub(text::width(label) as u16);
        self.button(x, y, label, style, action);
        x
    }

    /// A frame around `area`, inside it, on what is drawn there.
    pub fn frame(&mut self, area: Rect, color: Color) {
        if area.width < 2 || area.height < 2 {
            return;
        }
        let style = Style::new().fg(color);
        let across = "─".repeat(usize::from(area.width - 2));
        let (right, bottom) = (area.right() - 1, area.bottom() - 1);
        self.text(area.x, area.y, area.width, &format!("╭{across}╮"), style);
        self.text(area.x, bottom, area.width, &format!("╰{across}╯"), style);
        for y in area.y + 1..bottom {
            self.text(area.x, y, 1, "│", style);
            self.text(right, y, 1, "│", style);
        }
    }

    /// Where of `len` rows the first of the `height` that show is, at the right edge of
    /// `area`; nothing when all of them show.
    pub fn scrollbar(&mut self, area: Rect, first: usize, len: usize) {
        let height = usize::from(area.height);
        if len <= height || area.is_empty() {
            return;
        }
        let thumb = (height * height / len).max(1);
        let top = first * (height - thumb) / (len - height);
        for row in top..(top + thumb).min(height) {
            self.text(area.right() - 1, area.y + row as u16, 1, "▐", theme::BORDER);
        }
    }
}
