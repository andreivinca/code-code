//! What the command of a test run or of a search for the tests printed, under that command. It
//! comes from the workspace in parts, and stays at its end while it goes on, unless the user
//! scrolled up.

use code_code_core::events::TestRunId;
use code_code_core::workspace::{Command, Reply, TestOutput, TestOutputRead};
use code_code_tui_kit::theme;
use ratatui::crossterm::event::{KeyCode, KeyEvent};
use ratatui::layout::Rect;
use ratatui::style::Style;

use crate::ui::{ListState, Painter};

pub struct Output {
    text: String,
    /// Where each line of the text starts.
    starts: Vec<usize>,
    read: TestOutputRead,
    pub list: ListState,
    /// Whether the last line showed when it was drawn last.
    is_at_end: bool,
    /// The columns scrolled past.
    left: usize,
}

impl Default for Output {
    fn default() -> Self {
        Self { text: String::new(), starts: Vec::new(), read: TestOutputRead::default(), list: ListState::default(), is_at_end: true, left: 0 }
    }
}

impl Output {
    /// What asks the workspace for what is missing here of `output`, if anything.
    pub fn ask(&mut self, output: &TestOutput) -> Option<Command> {
        self.read.ask(output)
    }

    /// Show `answer`, a part of the output of `run`; whether it was one.
    pub fn take(&mut self, run: TestRunId, answer: anyhow::Result<Reply>) -> bool {
        let Ok(Reply::TestOutput(part)) = answer else {
            self.read.failed();
            return false;
        };
        let change = self.read.take(run, part);
        let lines_dropped = self.starts.partition_point(|start| *start < change.dropped);
        self.text.drain(..change.dropped);
        self.text.push_str(&change.added);
        self.starts = self.text.split_inclusive('\n').scan(0, |at, line| Some(std::mem::replace(at, *at + line.len()))).collect();
        self.list.scroll(match self.is_at_end {
            true => isize::MAX,
            false => -(lines_dropped as isize),
        });
        true
    }

    pub fn key(&mut self, key: KeyEvent) {
        match key.code {
            KeyCode::Up => self.list.scroll(-1),
            KeyCode::Down => self.list.scroll(1),
            KeyCode::PageUp => self.list.scroll(-20),
            KeyCode::PageDown | KeyCode::Char(' ') => self.list.scroll(20),
            KeyCode::Home => self.list.select(0),
            KeyCode::End => self.list.scroll(isize::MAX),
            KeyCode::Left => self.left = self.left.saturating_sub(8),
            KeyCode::Right => self.left += 8,
            _ => {}
        }
    }

    pub fn draw(&mut self, painter: &mut Painter, area: Rect, command: &str) {
        if area.is_empty() {
            return;
        }
        painter.fill(Rect { height: 1, ..area }, theme::POPOVER);
        painter.text(area.x + 2, area.y, area.width.saturating_sub(4), command, theme::MUTED);
        let body = Rect { y: area.y + 1, height: area.height - 1, ..area };
        let shown = self.list.visible(self.starts.len(), body.height);
        self.is_at_end = shown.end == self.starts.len();
        painter.scrollbar(body, shown.start, self.starts.len());
        for (row, ix) in shown.enumerate() {
            let end = self.starts.get(ix + 1).copied().unwrap_or(self.text.len());
            let line = Rect { x: body.x + 2, y: body.y + row as u16, width: body.width.saturating_sub(4), height: 1 };
            painter.cells_from(line, self.left, 0, self.text[self.starts[ix]..end].trim_end(), Style::new().fg(theme::FOREGROUND));
        }
    }
}

#[cfg(test)]
mod tests {
    use code_code_core::workspace::TestOutputPart;

    use super::*;

    fn part(from: usize, text: &str, kept_from: usize) -> anyhow::Result<Reply> {
        Ok(Reply::TestOutput(TestOutputPart { from, text: text.into(), kept_from }))
    }

    #[test]
    fn an_output_stays_at_its_end_unless_it_was_scrolled_up() {
        let (mut output, run) = (Output::default(), serde_json::from_str("1").unwrap());
        let shown = |output: &mut Output| {
            let shown = output.list.visible(output.starts.len(), 2);
            output.is_at_end = shown.end == output.starts.len();
            shown
        };
        assert!(output.take(run, part(0, "one\ntwo\nthree\n", 0)));
        assert_eq!(shown(&mut output), 1..3);
        assert!(output.take(run, part(14, "four\n", 0)));
        assert_eq!(shown(&mut output), 2..4);
        output.list.scroll(-1);
        assert_eq!(shown(&mut output), 1..3);
        assert!(output.take(run, part(19, "five\n", 4)));
        assert_eq!(shown(&mut output), 0..2, "the same lines show");
        assert_eq!(output.text, "two\nthree\nfour\nfive\n");
        assert!(!output.take(run, Ok(Reply::Done)));
    }
}
