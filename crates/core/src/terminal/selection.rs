//! Selecting a terminal's text: from where a frontend's pointer presses and drags
//! (by characters, words or whole lines), or by lines of the output, as agents
//! name them; and reading what is selected. The emulator keeps the selection on
//! the same text while output scrolls it.

use alacritty_terminal::grid::Dimensions;
use alacritty_terminal::index::{Column, Line, Point, Side};
use alacritty_terminal::selection::{Selection, SelectionType};
use alacritty_terminal::term::Term;
use serde::{Deserialize, Serialize};

use super::{Listener, Terminal, logical_lines};

/// What a selection grows by as it is dragged.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum SelectionUnit {
    Character,
    Word,
    Line,
}

/// A cell of the screen as shown: its row from the top of the view, its column, and
/// whether the pointer is on its right half (which decides whether the cell is in).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ScreenCell {
    pub row: usize,
    pub column: usize,
    pub right_half: bool,
}

impl Terminal {
    /// Start a new selection at `at`, growing by `unit`.
    pub fn start_selection(&self, at: ScreenCell, unit: SelectionUnit) {
        let mut term = self.term.lock();
        let (point, side) = grid_point(&term, at);
        let ty = match unit {
            SelectionUnit::Character => SelectionType::Simple,
            SelectionUnit::Word => SelectionType::Semantic,
            SelectionUnit::Line => SelectionType::Lines,
        };
        term.selection = Some(Selection::new(ty, point, side));
    }

    /// Move the selection's moving end to `to`.
    pub fn extend_selection(&self, to: ScreenCell) {
        let mut term = self.term.lock();
        let (point, side) = grid_point(&term, to);
        if let Some(selection) = &mut term.selection {
            selection.update(point, side);
        }
    }

    pub fn clear_selection(&self) {
        self.term.lock().selection = None;
    }

    /// The selected text; `None` when nothing is.
    pub fn selected_text(&self) -> Option<String> {
        self.term.lock().selection_to_string().filter(|text| !text.is_empty())
    }

    /// Select lines `first` to `last` of the output (1-based, as [`Terminal::text_lines`]
    /// numbers them), scroll the first into view, and return the text selected.
    pub fn select_lines(&self, first: usize, last: usize) -> anyhow::Result<String> {
        anyhow::ensure!(first >= 1 && first <= last, "Lines must be 1-based with first_line <= last_line");
        let mut term = self.term.lock();
        let lines = logical_lines(term.grid());
        anyhow::ensure!(last <= lines.len(), "The output has {} lines", lines.len());
        let (start, end) = (*lines[first - 1].start(), *lines[last - 1].end());
        let last_column = Column(term.columns() - 1);
        let mut selection = Selection::new(SelectionType::Lines, Point::new(start, Column(0)), Side::Left);
        selection.update(Point::new(end, last_column), Side::Right);
        term.selection = Some(selection);
        term.scroll_to_point(Point::new(start, Column(0)));
        Ok(term.selection_to_string().unwrap_or_default())
    }
}

/// The grid point under `cell`, kept on the screen, and the side of it the pointer is on.
fn grid_point(term: &Term<Listener>, cell: ScreenCell) -> (Point, Side) {
    let row = cell.row.min(term.screen_lines() - 1) as i32;
    let line = Line(row - term.grid().display_offset() as i32);
    let column = Column(cell.column.min(term.columns() - 1));
    let side = match cell.right_half {
        true => Side::Right,
        false => Side::Left,
    };
    (Point::new(line, column), side)
}

#[cfg(test)]
mod tests {
    use super::{ScreenCell, SelectionUnit};
    use crate::terminal::{Terminal, TerminalKind};

    fn cell(row: usize, column: usize, right_half: bool) -> ScreenCell {
        ScreenCell { row, column, right_half }
    }

    #[test]
    fn selects_characters_words_and_lines_from_the_pointer() {
        let mut terminal = Terminal::output(TerminalKind::Build, "Build");
        terminal.feed("hello brave world\nsecond line\n");
        terminal.start_selection(cell(0, 6, false), SelectionUnit::Character);
        terminal.extend_selection(cell(0, 10, true));
        assert_eq!(terminal.selected_text().as_deref(), Some("brave"));
        terminal.start_selection(cell(0, 13, false), SelectionUnit::Word);
        assert_eq!(terminal.selected_text().as_deref(), Some("world"));
        terminal.start_selection(cell(1, 3, false), SelectionUnit::Line);
        assert_eq!(terminal.selected_text().as_deref(), Some("second line\n"));
        terminal.clear_selection();
        assert_eq!(terminal.selected_text(), None);
    }

    #[test]
    fn a_click_without_a_drag_selects_nothing() {
        let mut terminal = Terminal::output(TerminalKind::Build, "Build");
        terminal.feed("hello\n");
        terminal.start_selection(cell(0, 2, false), SelectionUnit::Character);
        assert_eq!(terminal.selected_text(), None);
    }

    #[test]
    fn selects_output_lines_as_text_lines_numbers_them() {
        let mut terminal = Terminal::output(TerminalKind::Build, "Build");
        terminal.feed("one\ntwo\nthree\n");
        assert_eq!(terminal.select_lines(2, 3).unwrap(), "two\nthree\n");
        assert_eq!(terminal.selected_text().as_deref(), Some("two\nthree\n"));
        assert!(terminal.select_lines(0, 1).is_err());
        assert!(terminal.select_lines(3, 2).is_err());
        assert!(terminal.select_lines(1, 1000).is_err());
    }
}
