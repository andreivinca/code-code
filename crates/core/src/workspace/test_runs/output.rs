//! What the command of a run or a search printed: the engine keeps its end, and the tab that
//! shows it takes it in parts, each from where the one before ended.

use std::ops::Range;

use serde::{Deserialize, Serialize};

use crate::events::TestRunId;
use crate::workspace::Command;

/// How much of an output is kept: its end, where tools say what failed.
const KEPT: usize = 4 * 1024 * 1024;

/// The most of an output to send at once.
const PART: usize = 256 * 1024;

/// What a command printed: its end, when it is long.
#[derive(Debug, Default)]
pub(super) struct CommandOutput {
    text: String,
    /// How many bytes before the text were let go.
    let_go: usize,
}

/// The output a tab shows, without its text.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct TestOutput {
    /// The run, or the search for the tests, that printed it.
    pub id: TestRunId,
    /// The command line that printed it.
    pub command: String,
    /// How many bytes it printed so far.
    pub printed: usize,
}

/// A part of an output. Its places count the bytes from the first one printed.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct TestOutputPart {
    /// Where the text starts.
    pub from: usize,
    pub text: String,
    /// Where what is kept of the output starts.
    pub kept_from: usize,
}

/// How much of an output a tab has, which asks for the rest in parts.
#[derive(Debug, Default)]
pub struct TestOutputRead {
    id: Option<TestRunId>,
    /// Which bytes of it the tab has.
    has: Range<usize>,
    is_asking: bool,
}

/// What a part of an output changes in the text a tab has.
#[derive(Debug, PartialEq, Eq)]
pub struct TestOutputChange {
    /// How many bytes go from the start of the text.
    pub dropped: usize,
    /// What comes at its end.
    pub added: String,
}

impl CommandOutput {
    pub(super) fn text(&self) -> &str {
        &self.text
    }

    /// Whether the text lacks its start.
    pub(super) fn is_cut(&self) -> bool {
        self.let_go > 0
    }

    /// How many bytes were printed.
    pub(super) fn printed(&self) -> usize {
        self.let_go + self.text.len()
    }

    /// The last line that is not empty; empty before there is one.
    pub(super) fn last_line(&self) -> &str {
        self.text.lines().rev().find(|line| !line.trim().is_empty()).unwrap_or_default()
    }

    pub(super) fn push(&mut self, printed: &str) {
        self.text.push_str(printed);
        if self.text.len() > KEPT {
            self.cut();
        }
    }

    /// Let the older half go, up to the end of a line: cutting a little at each line would
    /// move all of it each time.
    fn cut(&mut self) {
        let half = self.text.len() / 2;
        let line_end = self.text.as_bytes()[half..].iter().position(|byte| *byte == b'\n').map_or(self.text.len(), |at| half + at + 1);
        self.text.drain(..line_end);
        self.let_go += line_end;
    }

    /// What was printed from the byte numbered `from` on, as much as goes at once.
    pub(super) fn part(&self, from: usize) -> TestOutputPart {
        let start = self.text.floor_char_boundary(from.saturating_sub(self.let_go));
        let end = self.text.floor_char_boundary(start + PART);
        TestOutputPart { from: self.let_go + start, text: self.text[start..end].to_string(), kept_from: self.let_go }
    }
}

impl TestOutputRead {
    /// Where the part of the output of `id` starts that the tab lacks.
    pub fn next_from(&self, id: TestRunId) -> usize {
        match self.id == Some(id) {
            true => self.has.end,
            false => 0,
        }
    }

    /// What asks for the part of `output` the tab lacks; `None` when it has all of it, or asked
    /// already.
    pub fn ask(&mut self, output: &TestOutput) -> Option<Command> {
        let from = self.next_from(output.id);
        let is_wanted = !self.is_asking && (self.id != Some(output.id) || from < output.printed);
        is_wanted.then(|| {
            self.is_asking = true;
            Command::TestOutput { id: output.id, from }
        })
    }

    /// What `part` of the output of `id`, which the tab asked for, changes in its text.
    pub fn take(&mut self, id: TestRunId, part: TestOutputPart) -> TestOutputChange {
        self.is_asking = false;
        let had = self.has.clone();
        let dropped = match self.id.replace(id) == Some(id) {
            true => part.kept_from.saturating_sub(had.start).min(had.len()),
            false => had.len(),
        };
        let start = match dropped == had.len() {
            true => part.from,
            false => had.start + dropped,
        };
        self.has = start..part.from + part.text.len();
        TestOutputChange { dropped, added: part.text }
    }

    /// The part asked for did not come.
    pub fn failed(&mut self) {
        self.is_asking = false;
    }
}

#[cfg(test)]
mod tests {
    use super::{CommandOutput, KEPT, PART, TestOutput, TestOutputRead};
    use crate::events::TestRunId;
    use crate::workspace::Command;

    /// Bring `text`, what a tab has as `read` says, in line with `output` of `id`; how many parts
    /// that took.
    fn follow(read: &mut TestOutputRead, text: &mut String, id: TestRunId, output: &CommandOutput) -> usize {
        let shown = TestOutput { id, command: "check".into(), printed: output.printed() };
        let mut parts = 0;
        while let Some(Command::TestOutput { id, from }) = read.ask(&shown) {
            assert!(read.ask(&shown).is_none(), "it asks for one part at a time");
            let change = read.take(id, output.part(from));
            text.drain(..change.dropped);
            text.push_str(&change.added);
            parts += 1;
        }
        parts
    }

    #[test]
    fn a_long_output_keeps_its_end_in_whole_lines() {
        let mut output = CommandOutput::default();
        let line = format!("{}\n", "é".repeat(500));
        for _ in 0..=KEPT / line.len() {
            output.push(&line);
        }
        output.push("last\n\n");
        assert!(output.is_cut() && output.text().len() <= KEPT);
        assert!(output.text().starts_with('é') && output.text().ends_with("é\nlast\n\n"));
        assert_eq!(output.last_line(), "last");
    }

    #[test]
    fn a_tab_follows_an_output_in_parts_and_lets_go_what_is_not_kept() {
        let (mut output, mut read, mut text) = (CommandOutput::default(), TestOutputRead::default(), String::new());
        let id = TestRunId::next();
        let line = format!("{}\n", "é".repeat(500));
        let print = |output: &mut CommandOutput, bytes: usize| (0..=bytes / line.len()).for_each(|_| output.push(&line));
        print(&mut output, PART);
        assert_eq!(follow(&mut read, &mut text, id, &output), 2);
        assert_eq!(follow(&mut read, &mut text, id, &output), 0, "it has all of it");
        print(&mut output, KEPT - 2 * PART);
        follow(&mut read, &mut text, id, &output);
        assert!(!output.is_cut() && text == output.text());
        print(&mut output, 2 * PART);
        follow(&mut read, &mut text, id, &output);
        assert!(output.is_cut() && text == output.text(), "the start that is not kept goes here too");
        print(&mut output, 2 * KEPT);
        follow(&mut read, &mut text, id, &output);
        assert_eq!(text, output.text(), "what was let go before it was read is left out");

        let mut next = CommandOutput::default();
        follow(&mut read, &mut text, TestRunId::next(), &next);
        assert_eq!(text, "", "another output takes the place of the first");
        next.push("one\n");
        follow(&mut read, &mut text, TestRunId::next(), &next);
        assert_eq!(text, "one\n");
    }
}
