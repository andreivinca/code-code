//! Line breakpoints: which rows of which files have one, and how they follow
//! the text when lines are inserted or removed above them.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::paths::{self, same_path};

/// Line breakpoints by file, as zero-based rows (the editor's numbering).
#[derive(Debug, Default, Clone, PartialEq, Serialize, Deserialize)]
pub struct Breakpoints {
    files: Vec<(PathBuf, BTreeSet<usize>)>,
}

/// One change to a file's text: the rows and columns of the replaced range, and
/// the row the new text ends on.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct LineEdit {
    pub start_row: usize,
    pub start_column: usize,
    pub old_end_row: usize,
    pub old_end_column: usize,
    pub new_end_row: usize,
}

impl Breakpoints {
    /// Breakpoints as the state file keeps them: one-based lines per file.
    pub fn from_saved(saved: &BTreeMap<PathBuf, Vec<usize>>) -> Self {
        let files = saved
            .iter()
            .map(|(path, lines)| (path.clone(), lines.iter().filter(|&&l| l > 0).map(|l| l - 1).collect::<BTreeSet<_>>()))
            .filter(|(_, rows)| !rows.is_empty())
            .collect();
        Self { files }
    }

    pub fn to_saved(&self) -> BTreeMap<PathBuf, Vec<usize>> {
        self.files.iter().map(|(path, rows)| (path.clone(), rows.iter().map(|r| r + 1).collect())).collect()
    }

    /// The rows of `path` that have a breakpoint.
    pub fn rows(&self, path: &Path) -> Option<&BTreeSet<usize>> {
        self.files.iter().find(|(p, _)| same_path(p, path)).map(|(_, rows)| rows)
    }

    pub fn files(&self) -> impl Iterator<Item = (&Path, &BTreeSet<usize>)> {
        self.files.iter().map(|(path, rows)| (path.as_path(), rows))
    }

    /// Add a breakpoint on `row`, or remove the one that is there.
    pub fn toggle(&mut self, path: &Path, row: usize) {
        match self.files.iter().position(|(p, _)| same_path(p, path)) {
            Some(ix) => {
                let rows = &mut self.files[ix].1;
                if !rows.remove(&row) {
                    rows.insert(row);
                }
                if rows.is_empty() {
                    self.files.remove(ix);
                }
            }
            None => self.files.push((path.to_path_buf(), BTreeSet::from([row]))),
        }
    }

    /// Replace `path`'s breakpoints with ones on `rows`.
    pub fn set(&mut self, path: &Path, rows: BTreeSet<usize>) {
        self.files.retain(|(p, _)| !same_path(p, path));
        if !rows.is_empty() {
            self.files.push((path.to_path_buf(), rows));
        }
    }

    /// Move the breakpoints of `from` (a file, or every file in a folder) to where it moved.
    /// Returns whether any moved.
    pub fn rename(&mut self, from: &Path, to: &Path) -> bool {
        let mut moved = false;
        for (path, _) in &mut self.files {
            if let Some(new_path) = paths::moved(path, from, to) {
                *path = new_path;
                moved = true;
            }
        }
        moved
    }

    /// Drop the breakpoints of `path` (a file, or every file in a folder). Returns whether any went.
    pub fn remove(&mut self, path: &Path) -> bool {
        let before = self.files.len();
        self.files.retain(|(p, _)| !p.starts_with(path));
        self.files.len() != before
    }

    /// Move `path`'s breakpoints along with its text after `edit`. Breakpoints on
    /// lines the edit removed are dropped. Returns whether any moved or went.
    pub fn apply_edit(&mut self, path: &Path, edit: LineEdit) -> bool {
        let Some(ix) = self.files.iter().position(|(p, _)| same_path(p, path)) else {
            return false;
        };
        let rows = &mut self.files[ix].1;
        let moved: BTreeSet<usize> = rows.iter().filter_map(|&row| edit.shift(row)).collect();
        if moved == *rows {
            return false;
        }
        *rows = moved;
        if rows.is_empty() {
            self.files.remove(ix);
        }
        true
    }
}

impl LineEdit {
    /// Where the text of `row` is after the edit; `None` when the edit removed that line.
    fn shift(self, row: usize) -> Option<usize> {
        if row < self.start_row {
            return Some(row);
        }
        if row > self.old_end_row {
            return Some(row + self.new_end_row - self.old_end_row);
        }
        let whole_lines_replaced = self.start_column == 0 && self.old_end_column == 0 && self.old_end_row > self.start_row;
        if row == self.start_row {
            if whole_lines_replaced {
                return None;
            }
            let inserted_before_line = self.start_column == 0 && self.old_end_row == self.start_row && self.old_end_column == 0;
            if inserted_before_line {
                return Some(self.new_end_row);
            }
            return Some(row);
        }
        // The line the replaced range ends at the start of is kept whole, after the new text.
        (row == self.old_end_row && self.old_end_column == 0).then_some(self.new_end_row)
    }
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeSet;
    use std::path::Path;

    use super::{Breakpoints, LineEdit};

    fn edit(start: (usize, usize), old_end: (usize, usize), new_end_row: usize) -> LineEdit {
        LineEdit { start_row: start.0, start_column: start.1, old_end_row: old_end.0, old_end_column: old_end.1, new_end_row }
    }

    fn with_rows(rows: &[usize]) -> Breakpoints {
        let mut breakpoints = Breakpoints::default();
        for &row in rows {
            breakpoints.toggle(Path::new("a.cs"), row);
        }
        breakpoints
    }

    fn rows(breakpoints: &Breakpoints) -> Vec<usize> {
        breakpoints.rows(Path::new("a.cs")).map(|r| r.iter().copied().collect()).unwrap_or_default()
    }

    #[test]
    fn toggling_twice_removes_the_breakpoint_and_the_file() {
        let mut breakpoints = with_rows(&[3]);
        breakpoints.toggle(Path::new("a.cs"), 3);
        assert_eq!(breakpoints.files().count(), 0);
    }

    #[test]
    fn setting_replaces_the_rows_and_setting_none_removes_the_file() {
        let mut breakpoints = with_rows(&[3, 8]);
        breakpoints.set(Path::new("a.cs"), BTreeSet::from([1, 8]));
        assert_eq!(rows(&breakpoints), [1, 8]);
        breakpoints.set(Path::new("a.cs"), BTreeSet::new());
        assert_eq!(breakpoints.files().count(), 0);
    }

    #[test]
    fn removing_a_folder_drops_the_breakpoints_of_its_files() {
        let mut breakpoints = Breakpoints::default();
        breakpoints.toggle(Path::new("/r/Models/Order.cs"), 2);
        breakpoints.toggle(Path::new("/r/Program.cs"), 4);
        assert!(breakpoints.remove(Path::new("/r/Models")));
        assert_eq!(breakpoints.files().map(|(p, _)| p.to_path_buf()).collect::<Vec<_>>(), [Path::new("/r/Program.cs")]);
        assert!(!breakpoints.remove(Path::new("/r/Models")));
    }

    #[test]
    fn typing_on_the_line_keeps_it() {
        let mut breakpoints = with_rows(&[5]);
        assert!(!breakpoints.apply_edit(Path::new("a.cs"), edit((5, 4), (5, 4), 5)));
        assert_eq!(rows(&breakpoints), [5]);
    }

    #[test]
    fn new_lines_above_move_it_down() {
        let mut breakpoints = with_rows(&[5]);
        breakpoints.apply_edit(Path::new("a.cs"), edit((2, 7), (2, 7), 4));
        assert_eq!(rows(&breakpoints), [7]);
    }

    #[test]
    fn enter_at_the_start_of_its_line_moves_it_with_the_text() {
        let mut breakpoints = with_rows(&[5]);
        breakpoints.apply_edit(Path::new("a.cs"), edit((5, 0), (5, 0), 6));
        assert_eq!(rows(&breakpoints), [6]);
    }

    #[test]
    fn deleting_lines_above_moves_it_up() {
        let mut breakpoints = with_rows(&[5]);
        breakpoints.apply_edit(Path::new("a.cs"), edit((1, 0), (3, 0), 1));
        assert_eq!(rows(&breakpoints), [3]);
    }

    #[test]
    fn joining_its_line_to_the_one_above_keeps_it_on_the_joined_line() {
        let mut breakpoints = with_rows(&[5]);
        breakpoints.apply_edit(Path::new("a.cs"), edit((4, 12), (5, 0), 4));
        assert_eq!(rows(&breakpoints), [4]);
    }

    #[test]
    fn deleting_its_line_removes_it() {
        let mut breakpoints = with_rows(&[5, 9]);
        breakpoints.apply_edit(Path::new("a.cs"), edit((5, 0), (6, 0), 5));
        assert_eq!(rows(&breakpoints), [8]);
        breakpoints.apply_edit(Path::new("a.cs"), edit((7, 3), (9, 2), 7));
        assert_eq!(rows(&breakpoints), Vec::<usize>::new());
    }

    #[test]
    fn saved_lines_are_one_based() {
        let breakpoints = with_rows(&[0, 4]);
        let saved = breakpoints.to_saved();
        assert_eq!(saved.values().next().unwrap(), &vec![1, 5]);
        assert_eq!(Breakpoints::from_saved(&saved), breakpoints);
    }
}
