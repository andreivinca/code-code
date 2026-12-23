//! What changed in a file, as `git diff` tells it: the lines before and after, with the
//! numbers they had and have.

use std::path::Path;

use code_code_tui_kit::highlight::{LineState, Part, syntax_of};
use code_code_tui_kit::theme::{self, rgb};
use ratatui::crossterm::event::{KeyCode, KeyEvent};
use ratatui::layout::Rect;
use ratatui::style::{Color, Style};

use crate::app::Action;
use crate::ui::{ListState, Painter};

const ADDED: Color = rgb(0x203a2a);
const REMOVED: Color = rgb(0x48262a);
const HUNK: Color = rgb(0x26303f);
/// Longer diffs are drawn without the colors of their code.
const MOST_COLORED: usize = 8000;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Kind {
    /// The header of a hunk, or what git says of the file.
    Hunk,
    Same,
    Added,
    Removed,
}

struct Row {
    kind: Kind,
    /// Its one-based numbers in the file before and after.
    old: Option<usize>,
    new: Option<usize>,
    text: String,
    parts: Vec<Part>,
}

#[derive(Default)]
pub struct Diff {
    rows: Vec<Row>,
    pub list: ListState,
    /// The columns scrolled past.
    left: usize,
}

/// The first numbers of `@@ -old,count +new,count @@`.
fn starts(header: &str) -> Option<(usize, usize)> {
    let mut words = header.strip_prefix("@@ -")?.split(' ');
    let first = |word: &str| word.split(',').next()?.parse().ok();
    Some((first(words.next()?)?, first(words.next()?.strip_prefix('+')?)?))
}

impl Diff {
    /// The rows of `patch`, of the file at `path`.
    pub fn parse(patch: &str, path: &Path) -> Self {
        let mut rows = Vec::new();
        let syntax = syntax_of(path);
        let colored = patch.lines().count() <= MOST_COLORED;
        let mut numbers: Option<(usize, usize)> = None;
        let (mut before, mut after) = (LineState::start(syntax), LineState::start(syntax));
        for line in patch.lines() {
            if let Some(start) = starts(line) {
                numbers = Some(start);
                (before, after) = (LineState::start(syntax), LineState::start(syntax));
                rows.push(Row::says(line));
                continue;
            }
            let Some((old, new)) = &mut numbers else {
                if line.starts_with("Binary") {
                    rows.push(Row::says(line));
                }
                continue;
            };
            let (kind, text) = match line.split_at_checked(1) {
                Some(("+", text)) => (Kind::Added, text),
                Some(("-", text)) => (Kind::Removed, text),
                Some((" ", text)) => (Kind::Same, text),
                Some(("\\", _)) => {
                    rows.push(Row::says(line));
                    continue;
                }
                // The header of another file.
                Some(_) => {
                    numbers = None;
                    continue;
                }
                None => (Kind::Same, ""),
            };
            let parts = match (colored, kind) {
                (false, _) => vec![(Style::new().fg(theme::FOREGROUND), text.len())],
                (true, Kind::Removed) => before.parts(text),
                (true, Kind::Added) => after.parts(text),
                (true, _) => {
                    before.parts(text);
                    after.parts(text)
                }
            };
            let row = Row { kind, old: (kind != Kind::Added).then_some(*old), new: (kind != Kind::Removed).then_some(*new), text: text.to_string(), parts };
            *old += usize::from(row.old.is_some());
            *new += usize::from(row.new.is_some());
            rows.push(row);
        }
        Self { rows, ..Self::default() }
    }

    /// The line of the file as it is now that row `ix` shows, or the nearest one after it.
    pub fn line_of(&self, ix: usize) -> Option<usize> {
        self.rows.get(ix..)?.iter().find_map(|row| row.new)
    }

    pub fn key(&mut self, key: KeyEvent) -> Option<Action> {
        let len = self.rows.len();
        match key.code {
            KeyCode::Up => self.list.move_by(-1, len),
            KeyCode::Down => self.list.move_by(1, len),
            KeyCode::PageUp => self.list.move_by(-20, len),
            KeyCode::PageDown => self.list.move_by(20, len),
            KeyCode::Home => self.list.select(0),
            KeyCode::End => self.list.move_by(len as isize, len),
            KeyCode::Left => self.left = self.left.saturating_sub(8),
            KeyCode::Right => self.left += 8,
            KeyCode::Char('n') => self.step_hunk(true),
            KeyCode::Char('p') => self.step_hunk(false),
            KeyCode::Enter => return Some(Action::OpenDiffLine(self.list.selected)),
            _ => {}
        }
        None
    }

    /// Select the header of the next hunk, or of the one before.
    fn step_hunk(&mut self, forward: bool) {
        let at = self.list.selected;
        let is_header = |ix: &usize| self.rows[*ix].kind == Kind::Hunk;
        let next = match forward {
            true => (at + 1..self.rows.len()).find(is_header),
            false => (0..at).rev().find(is_header),
        };
        if let Some(ix) = next {
            self.list.select(ix);
        }
    }

    pub fn draw(&mut self, painter: &mut Painter, area: Rect, has_keyboard: bool) {
        if self.rows.is_empty() {
            painter.text(area.x + 2, area.y, area.width.saturating_sub(2), "No changes to show", theme::MUTED);
            return;
        }
        let shown = self.list.visible(self.rows.len(), area.height);
        let digits = self.rows.iter().rev().find_map(|row| row.new.or(row.old)).unwrap_or_default().to_string().len().max(3) as u16;
        for (line, ix) in shown.clone().enumerate() {
            let line = Rect { y: area.y + line as u16, height: 1, width: area.width.saturating_sub(1), ..area };
            self.rows[ix].draw(painter, line, digits, self.left);
            if has_keyboard && self.list.selected == ix {
                painter.tint(Rect { width: line.width.min(2 * digits + 3), ..line }, theme::SELECTION);
            }
            painter.hits.add(line, Action::OpenDiffLine(ix));
        }
        painter.scrollbar(area, shown.start, self.rows.len());
    }
}

impl Row {
    fn says(line: &str) -> Self {
        Self { kind: Kind::Hunk, old: None, new: None, text: line.to_string(), parts: vec![(Style::new().fg(theme::MUTED), line.len())] }
    }

    fn draw(&self, painter: &mut Painter, line: Rect, digits: u16, left: usize) {
        let (mark, background) = match self.kind {
            Kind::Hunk => (" ", Some(HUNK)),
            Kind::Same => (" ", None),
            Kind::Added => ("+", Some(ADDED)),
            Kind::Removed => ("-", Some(REMOVED)),
        };
        if let Some(color) = background {
            painter.tint(line, color);
        }
        let mut x = line.x + 1;
        if self.kind != Kind::Hunk {
            for number in [self.old, self.new] {
                painter.text_before(x + digits, line.y, &number.map(|number| number.to_string()).unwrap_or_default(), theme::FAINT);
                x += digits + 1;
            }
            painter.text(x, line.y, 1, mark, theme::MUTED);
            x += 2;
        }
        let area = Rect { x, width: line.right().saturating_sub(x), ..line };
        let (mut at, mut byte) = (0, 0);
        for (style, len) in &self.parts {
            at = painter.cells_from(area, left, at, &self.text[byte..byte + len], *style);
            byte += len;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_patch_numbers_its_lines_before_and_after() {
        let patch = "diff --git a/a.rs b/a.rs\nindex 1..2 100644\n--- a/a.rs\n+++ b/a.rs\n@@ -3,3 +3,3 @@ fn a()\n same\n-old\n+new\n end\n\\ No newline at end of file\n";
        let diff = Diff::parse(patch, Path::new("a.rs"));
        let shown: Vec<_> = diff.rows.iter().map(|row| (row.kind, row.old, row.new, row.text.as_str())).collect();
        assert_eq!(shown[1..5], [
            (Kind::Same, Some(3), Some(3), "same"),
            (Kind::Removed, Some(4), None, "old"),
            (Kind::Added, None, Some(4), "new"),
            (Kind::Same, Some(5), Some(5), "end"),
        ]);
        assert_eq!((shown.len(), diff.line_of(2), diff.line_of(0)), (6, Some(4), Some(3)));
    }
}
