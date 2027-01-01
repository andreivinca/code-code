//! A test run as it stands: what was asked, how far it is, its tests and its output.

use std::path::PathBuf;
use std::time::{Duration, Instant};

use crate::events::TestRunId;
use crate::plugin::{TestName, TestOutcome, TestReading};
use crate::terminal::Exit;

/// How much of a run's output is kept: its end, where tools say what failed.
const OUTPUT_KEPT: usize = 4 * 1024 * 1024;

/// How a run ended.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum TestRunEnd {
    /// The command said that all is well.
    Passed,
    /// The command failed, with its exit code when it has one.
    Failed(Option<i32>),
    /// Someone stopped it.
    Stopped,
    /// It could not start, for this reason.
    NotStarted(String),
}

/// Where a run is.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum TestRunState {
    /// It waits for its turn in the machine's queue.
    Queued,
    Running,
    Ended(TestRunEnd),
}

/// A test of a run that ended.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TestCase {
    pub test: TestName,
    pub outcome: TestOutcome,
    /// What it printed, when it failed.
    pub details: String,
}

/// How many tests of a run ended, each way.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct TestCounts {
    pub passed: usize,
    pub failed: usize,
    pub ignored: usize,
}

impl TestCounts {
    pub fn ended(self) -> usize {
        self.passed + self.failed + self.ignored
    }
}

/// The tests of a checkout, run once with one command.
#[derive(Debug)]
pub struct TestRun {
    id: TestRunId,
    command: String,
    dir: PathBuf,
    state: TestRunState,
    cases: Vec<TestCase>,
    /// How many tests the command said it runs, as far as it did.
    expected: usize,
    output: String,
    /// Whether the start of the output was let go.
    output_cut: bool,
    started: Option<Instant>,
    took: Option<Duration>,
}

impl TestRun {
    pub(super) fn new(command: String, dir: PathBuf) -> Self {
        Self {
            id: TestRunId::next(),
            command,
            dir,
            state: TestRunState::Queued,
            cases: Vec::new(),
            expected: 0,
            output: String::new(),
            output_cut: false,
            started: None,
            took: None,
        }
    }

    pub fn id(&self) -> TestRunId {
        self.id
    }

    /// The command line it runs.
    pub fn command(&self) -> &str {
        &self.command
    }

    /// The folder it runs in.
    pub fn dir(&self) -> &std::path::Path {
        &self.dir
    }

    pub fn state(&self) -> &TestRunState {
        &self.state
    }

    /// How it ended; `None` while it waits or runs.
    pub fn end(&self) -> Option<&TestRunEnd> {
        match &self.state {
            TestRunState::Ended(end) => Some(end),
            TestRunState::Queued | TestRunState::Running => None,
        }
    }

    /// The tests that ended, in their order; none when the command's output is not one
    /// the project's plugin reads.
    pub fn cases(&self) -> &[TestCase] {
        &self.cases
    }

    /// How many tests the command runs, as far as it said; never fewer than ended.
    pub fn expected(&self) -> usize {
        self.expected.max(self.cases.len())
    }

    pub fn counts(&self) -> TestCounts {
        let mut counts = TestCounts::default();
        for case in &self.cases {
            match case.outcome {
                TestOutcome::Passed => counts.passed += 1,
                TestOutcome::Failed => counts.failed += 1,
                TestOutcome::Ignored => counts.ignored += 1,
            }
        }
        counts
    }

    /// What the command printed: its end, when it is long ([`Self::is_output_cut`]).
    pub fn output(&self) -> &str {
        &self.output
    }

    /// Whether [`Self::output`] lacks its start.
    pub fn is_output_cut(&self) -> bool {
        self.output_cut
    }

    /// How long it runs or ran; `None` when it has not started.
    pub fn took(&self) -> Option<Duration> {
        self.took.or_else(|| self.started.map(|started| started.elapsed()))
    }

    /// Its turn came.
    pub(super) fn start(&mut self) {
        self.state = TestRunState::Running;
        self.started = Some(Instant::now());
    }

    /// The command printed `line`, which told `readings`.
    pub(super) fn heard(&mut self, line: &str, readings: Vec<TestReading>) {
        self.output.push_str(line);
        self.output.push('\n');
        if self.output.len() > OUTPUT_KEPT {
            self.cut_output();
        }
        for reading in readings {
            match reading {
                TestReading::Expected(more) => self.expected += more,
                TestReading::Ended { test, outcome } => self.cases.push(TestCase { test, outcome, details: String::new() }),
                TestReading::Details { test, text } => {
                    if let Some(case) = self.cases.iter_mut().rev().find(|case| case.test == test) {
                        case.details = text;
                    }
                }
            }
        }
    }

    /// Let the older half of the output go, up to the end of a line: cutting a little at
    /// each line would move all of it each time.
    fn cut_output(&mut self) {
        let half = self.output.len() / 2;
        let line_end = self.output.as_bytes()[half..].iter().position(|byte| *byte == b'\n').map_or(self.output.len(), |at| half + at + 1);
        self.output.drain(..line_end);
        self.output_cut = true;
    }

    /// The command ended by itself.
    pub(super) fn exited(&mut self, exit: Exit) {
        self.finish(match exit {
            Exit::Code(0) => TestRunEnd::Passed,
            exit => TestRunEnd::Failed(exit.code()),
        });
    }

    pub(super) fn finish(&mut self, end: TestRunEnd) {
        self.took = self.started.map(|started| started.elapsed());
        self.state = TestRunState::Ended(end);
    }
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use super::{OUTPUT_KEPT, TestRun, TestRunEnd};
    use crate::plugin::{TestName, TestOutcome, TestReading};
    use crate::terminal::Exit;

    fn run() -> TestRun {
        TestRun::new("check".into(), PathBuf::from("/p"))
    }

    #[test]
    fn a_long_output_keeps_its_end_in_whole_lines() {
        let mut run = run();
        let line = "é".repeat(500);
        for _ in 0..=OUTPUT_KEPT / line.len() {
            run.heard(&line, Vec::new());
        }
        run.heard("last", Vec::new());
        assert!(run.is_output_cut() && run.output().len() <= OUTPUT_KEPT);
        assert!(run.output().starts_with('é') && run.output().ends_with("é\nlast\n"));
    }

    #[test]
    fn the_exit_code_decides_whatever_the_tests_say() {
        let test = TestName { group: "g".into(), name: "t".into() };
        let passed = TestReading::Ended { test, outcome: TestOutcome::Passed };
        let mut run = run();
        run.heard("t ok", vec![TestReading::Expected(1), passed]);
        run.exited(Exit::Code(101));
        assert_eq!(run.counts().failed, 0);
        assert_eq!(run.end(), Some(&TestRunEnd::Failed(Some(101))));
    }
}
