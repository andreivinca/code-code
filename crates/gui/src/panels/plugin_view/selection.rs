//! What is selected in a grid, and how clicks and keys change it.

use std::collections::BTreeSet;

use gpui_kit::Modifiers;

/// What is selected in a grid: a cell, and rows.
#[derive(Default)]
pub(super) struct Selection {
    /// The cell selected: its row and column.
    pub(super) cell: Option<(usize, usize)>,
    /// The rows selected whole (their numbers clicked, or picked with Shift or Ctrl); empty
    /// while only the cell is.
    pub(super) rows: BTreeSet<usize>,
    /// The row a range of rows picked with Shift starts from.
    anchor: usize,
}

impl Selection {
    /// The rows Delete and Copy act on: those selected whole, else the selected cell's.
    pub(super) fn chosen_rows(&self) -> Vec<usize> {
        match self.rows.is_empty() {
            true => self.cell.map(|(row, _)| row).into_iter().collect(),
            false => self.rows.iter().copied().collect(),
        }
    }

    /// Select the cell `at`, and its row as `pick` says; `whole_row` when the row's number
    /// was clicked.
    pub(super) fn select(&mut self, at: (usize, usize), whole_row: bool, pick: RowPick) {
        let row = at.0;
        match pick {
            RowPick::Range => {
                self.rows = (self.anchor.min(row)..=self.anchor.max(row)).collect();
            }
            RowPick::Toggle => {
                if self.rows.is_empty()
                    && let Some((current, _)) = self.cell
                {
                    self.rows.insert(current);
                }
                if !self.rows.remove(&row) {
                    self.rows.insert(row);
                }
                self.anchor = row;
            }
            RowPick::Only => {
                self.rows = match whole_row {
                    true => BTreeSet::from([row]),
                    false => BTreeSet::new(),
                };
                self.anchor = row;
            }
        }
        self.cell = Some(at);
    }

    /// Select every one of `count` rows.
    pub(super) fn select_all(&mut self, count: usize) {
        self.rows = (0..count).collect();
        self.anchor = 0;
    }
}

/// How a click or a key picks rows.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum RowPick {
    /// Only the row clicked, or none when a cell was.
    Only,
    /// The rows from the anchor to this one (Shift).
    Range,
    /// This row too, or no longer (Ctrl).
    Toggle,
}

impl RowPick {
    pub(super) fn of(modifiers: Modifiers) -> Self {
        if modifiers.shift {
            RowPick::Range
        } else if modifiers.control || modifiers.platform {
            RowPick::Toggle
        } else {
            RowPick::Only
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{RowPick, Selection};

    fn rows(selection: &Selection) -> Vec<usize> {
        selection.rows.iter().copied().collect()
    }

    #[test]
    fn a_cell_alone_acts_on_its_row() {
        let mut selection = Selection::default();
        selection.select((3, 1), false, RowPick::Only);
        assert!(selection.rows.is_empty());
        assert_eq!(selection.chosen_rows(), [3]);
    }

    #[test]
    fn shift_picks_the_rows_from_the_anchor() {
        let mut selection = Selection::default();
        selection.select((5, 0), true, RowPick::Only);
        selection.select((2, 0), false, RowPick::Range);
        assert_eq!(rows(&selection), [2, 3, 4, 5]);
        selection.select((7, 0), true, RowPick::Range);
        assert_eq!(rows(&selection), [5, 6, 7]);
    }

    #[test]
    fn ctrl_adds_and_removes_rows() {
        let mut selection = Selection::default();
        selection.select((1, 0), false, RowPick::Only);
        selection.select((4, 0), false, RowPick::Toggle);
        assert_eq!(rows(&selection), [1, 4]);
        selection.select((1, 0), true, RowPick::Toggle);
        assert_eq!(rows(&selection), [4]);
        selection.select((6, 0), false, RowPick::Range);
        assert_eq!(rows(&selection), [1, 2, 3, 4, 5, 6]);
    }

    #[test]
    fn a_plain_click_drops_the_rows() {
        let mut selection = Selection::default();
        selection.select_all(10);
        selection.select((8, 2), false, RowPick::Only);
        assert!(selection.rows.is_empty());
        selection.select((8, 2), true, RowPick::Only);
        assert_eq!(rows(&selection), [8]);
    }
}
