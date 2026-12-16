//! Changes of a terminal's screen as they travel: the rows that changed, instead of
//! the whole screen after each key.

use code_code_core::terminal::{ScreenLine, TerminalScreen};
use serde::{Deserialize, Serialize};

/// What makes one screen of a terminal into the next: the rows that differ, and the
/// screen's state beyond its rows.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ScreenDelta {
    /// How many rows the screen has.
    pub lines: usize,
    /// The rows that changed, each after its index from the top.
    pub rows: Vec<(usize, ScreenLine)>,
    pub mode: u32,
    pub history: usize,
    pub scrolled_back: usize,
}

impl ScreenDelta {
    /// The change that makes `old` into `new`.
    pub fn between(old: &TerminalScreen, new: &TerminalScreen) -> Self {
        let rows = new.lines.iter().enumerate().filter(|(ix, line)| old.lines.get(*ix) != Some(line)).map(|(ix, line)| (ix, line.clone())).collect();
        Self { lines: new.lines.len(), rows, mode: new.mode, history: new.history, scrolled_back: new.scrolled_back }
    }

    /// Make the change to `screen`; fails when it does not fit it.
    pub fn apply(self, screen: &mut TerminalScreen) -> anyhow::Result<()> {
        anyhow::ensure!(self.rows.iter().all(|(ix, _)| *ix < self.lines), "The change does not fit the screen");
        screen.lines.resize_with(self.lines, ScreenLine::default);
        for (ix, line) in self.rows {
            screen.lines[ix] = line;
        }
        screen.mode = self.mode;
        screen.history = self.history;
        screen.scrolled_back = self.scrolled_back;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use code_code_core::terminal::{ScreenLine, TerminalScreen};

    use super::ScreenDelta;

    fn screen(rows: &[&str]) -> TerminalScreen {
        let lines = rows.iter().map(|text| ScreenLine { text: text.to_string(), runs: Vec::new() }).collect();
        TerminalScreen { lines, ..TerminalScreen::default() }
    }

    #[test]
    fn only_the_rows_that_changed_travel() {
        let old = screen(&["$ ls", "a b", "$ "]);
        let new = screen(&["$ ls", "a b", "$ g"]);
        let delta = ScreenDelta::between(&old, &new);
        assert_eq!(delta.rows.iter().map(|(ix, _)| *ix).collect::<Vec<_>>(), vec![2]);
        let mut copy = old.clone();
        delta.apply(&mut copy).unwrap();
        assert_eq!(copy, new);
    }

    #[test]
    fn a_screen_that_grows_or_shrinks_takes_its_new_size() {
        let small = screen(&["a", "b"]);
        let big = screen(&["a", "b", "c", "d"]);
        let mut copy = small.clone();
        ScreenDelta::between(&small, &big).apply(&mut copy).unwrap();
        assert_eq!(copy, big);
        ScreenDelta::between(&big, &small).apply(&mut copy).unwrap();
        assert_eq!(copy, small);
    }

    #[test]
    fn a_row_past_the_screen_does_not_fit() {
        let delta = ScreenDelta { lines: 1, rows: vec![(3, ScreenLine::default())], mode: 0, history: 0, scrolled_back: 0 };
        assert!(delta.apply(&mut TerminalScreen::default()).is_err());
    }
}
