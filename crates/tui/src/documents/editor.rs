//! The editor of a text document: its lines with their numbers and breakpoints, the caret
//! and the selection.

use std::collections::BTreeSet;
use std::time::Duration;

use code_code_core::debugger::LineEdit;
use code_code_core::workspace::{Command, Document, TextSource};
use code_code_tui_kit::highlight::Highlighting;
use code_code_tui_kit::{Buffer, Place, Replaced};
use code_code_tui_kit::theme::{self, rgb};
use lsp_types::{Position as LspPosition, Range as LspRange};
use ratatui::crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use ratatui::layout::{Position, Rect};
use ratatui::style::Style;

use crate::app::Action;
use crate::ui::{Painter, Spot, text};

/// How long one drawing may look for colors; the rest are found in the next ones.
const COLORING: Duration = Duration::from_millis(12);
/// The columns left between the caret and the left and right edges of the text.
const SIDE_ROOM: usize = 4;
/// The column of the breakpoints, before the line numbers.
const MARKS: u16 = 2;
const CURRENT_LINE: ratatui::style::Color = rgb(0x282828);
const CURRENT_STATEMENT: ratatui::style::Color = rgb(0x5a5424);
const FOUND: ratatui::style::Color = rgb(0x613214);

/// Where the text shows from the next time it is drawn.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Reveal {
    /// As it was scrolled.
    No,
    /// Just far enough for the caret to show.
    Caret,
    /// With the caret in the middle, when it did not show.
    Middle,
}

pub struct Editor {
    pub buffer: Buffer,
    highlighting: Highlighting,
    /// The version of the document's text the buffer holds.
    version: u64,
    /// The last time the engine moved the caret that was followed.
    cursor_revision: u64,
    /// The caret and selection the engine was told last.
    told: Option<(LspPosition, Option<LspRange>)>,
    top: usize,
    /// The columns scrolled past.
    left: usize,
    reveal: Reveal,
    /// How many rows showed when it was drawn last.
    height: usize,
    /// The columns before the text when it was drawn last.
    gutter: u16,
}

/// What is drawn beside and behind an editor's text.
pub struct Marks<'a> {
    pub breakpoints: Option<&'a BTreeSet<usize>>,
    /// The line the program is paused at.
    pub statement: Option<usize>,
    /// The text to mark wherever it is.
    pub found: Option<&'a str>,
}

fn position(place: Place) -> LspPosition {
    LspPosition::new(place.line as u32, place.column as u32)
}

fn place(position: LspPosition) -> Place {
    Place::new(position.line as usize, position.character as usize)
}

/// `edit` as the engine follows it.
fn line_edit(edit: &Replaced) -> LineEdit {
    let (start, end) = (edit.range.start, edit.range.end);
    LineEdit { start_row: start.line, start_column: start.column, old_end_row: end.line, old_end_column: end.column, new_end_row: edit.last_line }
}

/// Where `query` is in `line`, in bytes, whatever its case.
pub fn matches_in(line: &str, query: &str) -> Vec<std::ops::Range<usize>> {
    let first: Vec<char> = query.chars().flat_map(char::to_lowercase).collect();
    if first.is_empty() {
        return Vec::new();
    }
    let mut found: Vec<std::ops::Range<usize>> = Vec::new();
    for (start, _) in line.char_indices() {
        if found.last().is_some_and(|last| start < last.end) {
            continue;
        }
        let mut wanted = first.iter();
        let mut end = start;
        for c in line[start..].chars() {
            if wanted.len() == 0 || !c.to_lowercase().all(|c| wanted.next() == Some(&c)) {
                break;
            }
            end += c.len_utf8();
            if wanted.len() == 0 {
                found.push(start..end);
            }
        }
    }
    found
}

impl Editor {
    pub fn new(document: &Document, text: &str) -> Self {
        let mut buffer = Buffer::new(text);
        buffer.move_to(place(document.cursor()), false);
        Self {
            buffer,
            highlighting: Highlighting::new(&document.path),
            version: document.changes().version(),
            cursor_revision: document.cursor_revision(),
            told: None,
            top: 0,
            left: 0,
            reveal: Reveal::Middle,
            height: 20,
            gutter: 0,
        }
    }

    /// Follow what others did to `document`: its text, and where the caret was put.
    pub fn reconcile(&mut self, document: &Document, own: Option<TextSource>) {
        let changes = document.changes();
        let by_others = own.is_none_or(|own| changes.changed_by_others_since(self.version, own));
        if changes.version() != self.version && by_others
            && let Some(text) = document.text()
        {
            self.buffer.replace_all(text);
        }
        self.version = changes.version();
        if document.cursor_revision() != self.cursor_revision {
            self.cursor_revision = document.cursor_revision();
            self.buffer.move_to(place(document.cursor()), false);
            self.reveal = Reveal::Middle;
        }
    }

    /// What tells the engine of the edits and moves of the caret since the last time.
    pub fn news(&mut self, document: &Document) -> Vec<Command> {
        let id = document.id();
        let mut news = Vec::new();
        let edits: Vec<LineEdit> = self.buffer.take_edits().iter().map(line_edit).collect();
        if !edits.is_empty() {
            news.push(Command::FollowEdits { id, edits });
            news.push(Command::SetDocumentText { id, text: self.buffer.text() });
        }
        let selection = self.buffer.selection().map(|range| LspRange::new(position(range.start), position(range.end)));
        let caret = (position(self.buffer.caret()), selection);
        if self.told != Some(caret) {
            self.told = Some(caret);
            news.push(Command::SetCursor { id, position: caret.0, selection });
        }
        news
    }

    pub fn scroll(&mut self, rows: isize) {
        self.top = self.top.saturating_add_signed(rows).min(self.buffer.lines().len() - 1);
        self.reveal = Reveal::No;
    }

    /// Have the caret show the next time it is drawn.
    pub fn show_caret(&mut self) {
        self.reveal = Reveal::Caret;
    }

    pub fn key(&mut self, key: KeyEvent) -> Option<Action> {
        let ctrl = key.modifiers.contains(KeyModifiers::CONTROL);
        let page = self.height.saturating_sub(1).max(1) as isize;
        let buffer = &mut self.buffer;
        self.reveal = Reveal::Caret;
        match key.code {
            KeyCode::Char('c') if ctrl => return Some(Action::Copy(buffer.selected_text().unwrap_or_else(|| format!("{}\n", buffer.line())))),
            KeyCode::Char('x') if ctrl => return Some(Action::Copy(buffer.cut())),
            KeyCode::Enter => buffer.break_line(),
            KeyCode::Tab => buffer.indent_more(),
            KeyCode::BackTab => buffer.indent_less(),
            KeyCode::Up if ctrl => self.scroll(-1),
            KeyCode::Down if ctrl => self.scroll(1),
            KeyCode::Esc => buffer.move_to(buffer.caret(), false),
            _ => {
                buffer.key(key, page);
            }
        }
        None
    }

    /// The place of the text drawn in `area` at `at`, the nearest when none is.
    fn place_at(&self, area: Rect, at: Position) -> Place {
        let line = (self.top + usize::from(at.y.saturating_sub(area.y))).min(self.buffer.lines().len() - 1);
        let column = usize::from(at.x.saturating_sub(area.x + self.gutter)) + self.left;
        Place::new(line, text::char_at(&self.buffer.lines()[line], column))
    }

    /// Put the caret where the pointer pressed; a second press selects the word and a third
    /// the line. The line pressed beside, when it was in the gutter.
    pub fn press(&mut self, area: Rect, at: Position, count: u8, selecting: bool) -> Option<usize> {
        let place = self.place_at(area, at);
        if at.x < area.x + self.gutter {
            return Some(place.line);
        }
        match count {
            1 => self.buffer.move_to(place, selecting),
            2 => self.buffer.select_word(place),
            _ => self.buffer.select_line(place.line),
        }
        self.reveal = Reveal::No;
        None
    }

    /// Select up to the pointer, scrolling when it is past the edge of `area`.
    pub fn drag(&mut self, area: Rect, at: Position) {
        if at.y <= area.y {
            self.scroll(-1);
        } else if at.y + 1 >= area.bottom() {
            self.scroll(1);
        }
        self.buffer.move_to(self.place_at(area, at), true);
    }

    /// Scroll so that what is to show does, in `height` rows and `width` columns of text.
    fn follow_caret(&mut self, width: usize, height: usize) {
        let caret = self.buffer.caret();
        let shows = (self.top..self.top + height).contains(&caret.line);
        match self.reveal {
            Reveal::No => return,
            Reveal::Middle if !shows => self.top = caret.line.saturating_sub(height / 2),
            Reveal::Caret | Reveal::Middle => self.top = self.top.clamp((caret.line + 1).saturating_sub(height), caret.line),
        }
        let column = text::column_of(self.buffer.line(), caret.column);
        let first = (column + SIDE_ROOM + 1).saturating_sub(width);
        self.left = match column < width.saturating_sub(SIDE_ROOM) {
            true => 0,
            false => self.left.clamp(first, column.saturating_sub(SIDE_ROOM).max(first)),
        };
        self.reveal = Reveal::No;
    }

    /// Draw it in `area`; `false` when some of its colors are still to be found.
    pub fn draw(&mut self, painter: &mut Painter, area: Rect, has_keyboard: bool, marks: &Marks) -> bool {
        if area.is_empty() {
            return true;
        }
        let digits = self.buffer.lines().len().to_string().len().max(3) as u16;
        self.gutter = (MARKS + digits + 2).min(area.width);
        self.height = usize::from(area.height);
        let width = usize::from(area.width - self.gutter);
        self.follow_caret(width, self.height);
        if let Some(line) = self.buffer.take_changed_from() {
            self.highlighting.forget_from(line);
        }
        let colored = self.highlighting.advance(self.buffer.lines(), self.top + self.height, COLORING);
        painter.hits.add(area, Spot::Text);
        for row in 0..area.height {
            let line = self.top + usize::from(row);
            if line >= self.buffer.lines().len() {
                break;
            }
            let row = Rect { y: area.y + row, height: 1, ..area };
            self.draw_line(painter, row, line, digits, has_keyboard, marks);
        }
        painter.scrollbar(area, self.top, self.buffer.lines().len());
        colored
    }

    fn draw_line(&self, painter: &mut Painter, row: Rect, ix: usize, digits: u16, has_keyboard: bool, marks: &Marks) {
        let (caret, line) = (self.buffer.caret(), &self.buffer.lines()[ix]);
        let is_current = caret.line == ix;
        if marks.statement == Some(ix) {
            painter.tint(row, CURRENT_STATEMENT);
            painter.text(row.x + 1, row.y, 1, "➜", theme::GOLD);
        } else if is_current && has_keyboard && self.buffer.selection().is_none() {
            painter.tint(row, CURRENT_LINE);
        }
        if marks.breakpoints.is_some_and(|rows| rows.contains(&ix)) {
            painter.text(row.x, row.y, 1, "●", theme::ERROR);
        }
        let number = match is_current {
            true => theme::FOREGROUND,
            false => theme::FAINT,
        };
        painter.text_before(row.x + MARKS + digits, row.y, &(ix + 1).to_string(), number);
        let area = Rect { x: row.x + self.gutter, width: row.width - self.gutter, ..row };
        let plain = [(Style::new().fg(theme::FOREGROUND), line.len())];
        let (mut at, mut byte) = (0, 0);
        for (style, len) in self.highlighting.parts(ix).unwrap_or(&plain) {
            let end = (byte + len).min(line.len());
            at = painter.cells_from(area, self.left, at, &line[byte..end], *style);
            byte = end;
        }
        for found in marks.found.map(|query| matches_in(line, query)).unwrap_or_default() {
            self.tint_columns(painter, area, text::width_to(line, found.start)..text::width_to(line, found.end), FOUND);
        }
        if let Some(selected) = self.buffer.selection().filter(|range| (range.start.line..=range.end.line).contains(&ix)) {
            let start = match selected.start.line == ix {
                true => text::column_of(line, selected.start.column),
                false => 0,
            };
            let end = match selected.end.line == ix {
                true => text::column_of(line, selected.end.column),
                false => at + 1,
            };
            self.tint_columns(painter, area, start..end, theme::SELECTION);
        }
        let column = text::column_of(line, caret.column);
        if is_current && has_keyboard && (self.left..self.left + usize::from(area.width)).contains(&column) {
            painter.caret = Some(Position { x: area.x + (column - self.left) as u16, y: area.y });
        }
    }

    /// Give `columns` of the line drawn in `area` the background `color`.
    fn tint_columns(&self, painter: &mut Painter, area: Rect, columns: std::ops::Range<usize>, color: ratatui::style::Color) {
        let edge = self.left + usize::from(area.width);
        let (start, end) = (columns.start.clamp(self.left, edge), columns.end.clamp(self.left, edge));
        painter.tint(Rect { x: area.x + (start - self.left) as u16, width: (end - start) as u16, ..area }, color);
    }

    /// Select the next place `query` is at after the selection, or the one before it,
    /// going around the ends of the text.
    pub fn find(&mut self, query: &str, forward: bool) {
        let places: Vec<_> = self.places_of(query).collect();
        let from = self.buffer.selection().map_or(self.buffer.caret(), |range| range.start);
        let next = match forward {
            true => places.iter().find(|range| range.start > from || (range.start == from && self.buffer.selection().is_none())).or(places.first()),
            false => places.iter().rev().find(|range| range.start < from).or(places.last()),
        };
        if let Some(range) = next.cloned() {
            self.buffer.select(range);
            self.reveal = Reveal::Middle;
        }
    }

    /// Every place `query` is at.
    pub fn places_of<'a>(&'a self, query: &'a str) -> impl Iterator<Item = std::ops::Range<Place>> + 'a {
        self.buffer.lines().iter().enumerate().flat_map(move |(ix, line)| {
            let chars = |byte: usize| line[..byte].chars().count();
            matches_in(line, query).into_iter().map(move |found| Place::new(ix, chars(found.start))..Place::new(ix, chars(found.end)))
        })
    }
}

#[cfg(test)]
mod tests {
    use super::matches_in;

    #[test]
    fn text_is_found_whatever_its_case() {
        assert_eq!(matches_in("Éa éA aa", "éa"), [0..3, 4..7]);
        assert_eq!(matches_in("aaaa", "aa"), [0..2, 2..4]);
        assert!(matches_in("abc", "").is_empty() && matches_in("ab", "abc").is_empty());
    }
}
