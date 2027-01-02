//! A test run as it stands: what was asked, how far it is, its tests and its output.

use std::path::PathBuf;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};

use crate::events::TestRunId;
use crate::plugin::{TestName, TestOutcome, TestPlace, TestReading};
use crate::terminal::Exit;
use super::told::Scope;
use super::output::{CommandOutput, TestOutput};
use super::search::CommandProgress;

/// How a run ended.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum TestRunEnd {
    /// The command said that all is well.
    Passed,
    /// The command failed, with its exit code when it has one.
    Failed(Option<i32>),
    /// Someone stopped it.
    Stopped,
    /// It could not start, for this reason.
    NotStarted(String),
    /// The test machine it ran on was lost before it ended, for this reason.
    Interrupted(String),
}

/// Where a run is.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum TestRunState {
    /// The project's files go to the test machine it runs on: so many bytes of so many.
    Sending { sent: u64, total: u64 },
    /// It waits for its turn in the machine's queue.
    Queued,
    Running,
    Ended(TestRunEnd),
}

impl TestRunState {
    pub fn has_ended(&self) -> bool {
        matches!(self, TestRunState::Ended(_))
    }
}

/// A test of a run that ended.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TestCase {
    pub test: TestName,
    pub outcome: TestOutcome,
    /// What it printed, when it failed.
    pub details: String,
    /// Where it failed, when what it printed says.
    pub place: Option<TestPlace>,
}

/// How many tests of a run ended, each way.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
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

/// A test run as the lists of a workspace's runs show it, without its tests.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct TestRunSummary {
    pub id: TestRunId,
    /// The command line it runs.
    pub command: String,
    /// The test machine it runs on, by its name from the project's; `None` for the project's own.
    pub on: Option<String>,
    pub state: TestRunState,
    /// How many runs of the machine go before it, while it waits.
    pub before: usize,
    pub counts: TestCounts,
    /// How many tests it runs, as far as the command said.
    pub expected: usize,
    /// When it ended, in milliseconds since the Unix epoch, and how long it ran.
    pub ended_at_ms: Option<i64>,
    pub took_ms: Option<u64>,
    /// How far its command is, while it runs and no test of it ended yet.
    pub starting: Option<CommandProgress>,
    /// Whether some of its tests can be run again without the others.
    pub runs_single_tests: bool,
    /// Whether its command printed something.
    pub has_output: bool,
    /// Whether the test machine it ran on keeps a copy of the project's files that can be deleted:
    /// no run there uses it.
    #[serde(default)]
    pub leaves_copy: bool,
}

/// A test as the list of a run's tests shows it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct TestRow {
    pub test: TestName,
    pub outcome: TestOutcome,
}

/// A test, as the tab with its details shows it.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct TestReport {
    pub test: TestName,
    /// How it ended; `None` while it was only found.
    pub ending: Option<TestEnding>,
    /// Whether it can be run without the others.
    pub runs_alone: bool,
}

/// How a test ended in a run.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct TestEnding {
    pub run: TestRunId,
    pub outcome: TestOutcome,
    /// What it printed, when it failed.
    pub details: String,
    /// Where it failed, when what it printed says; its path is absolute.
    pub place: Option<TestPlace>,
}

/// The tests of a checkout, run once with one command.
#[derive(Debug)]
pub struct TestRun {
    id: TestRunId,
    command: String,
    dir: PathBuf,
    on: Option<String>,
    scope: Scope,
    state: TestRunState,
    cases: Vec<TestCase>,
    /// How many tests the command said it runs, as far as it did.
    expected: usize,
    output: CommandOutput,
    started: Option<Instant>,
    took: Option<Duration>,
    /// How many runs of the machine go before it.
    before: usize,
    ended_at_ms: Option<i64>,
}

impl TestRun {
    pub(super) fn new(command: String, dir: PathBuf) -> Self {
        Self {
            id: TestRunId::next(),
            command,
            dir,
            on: None,
            scope: Scope::default(),
            state: TestRunState::Queued,
            cases: Vec::new(),
            expected: 0,
            output: CommandOutput::default(),
            started: None,
            took: None,
            before: 0,
            ended_at_ms: None,
        }
    }

    /// It, of the tests of `scope`.
    pub(super) fn of(self, scope: Scope) -> Self {
        Self { scope, ..self }
    }

    /// Which of the project's tests it told of: not all it is of when it did not get to its end.
    pub(super) fn scope_told(&self) -> Scope {
        match self.end() {
            Some(TestRunEnd::Passed | TestRunEnd::Failed(_)) => self.scope.clone(),
            _ => Scope::Some,
        }
    }

    /// It, on the test machine `machine`, where its files are still to go.
    pub(super) fn on(self, machine: &str) -> Self {
        Self { on: Some(machine.to_string()), state: TestRunState::Sending { sent: 0, total: 0 }, ..self }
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

    /// The test machine it runs on, by its name from the project's; `None` for the project's own.
    pub fn machine(&self) -> Option<&str> {
        self.on.as_deref()
    }

    pub fn state(&self) -> &TestRunState {
        &self.state
    }

    /// How it ended; `None` while it waits or runs.
    pub fn end(&self) -> Option<&TestRunEnd> {
        match &self.state {
            TestRunState::Ended(end) => Some(end),
            TestRunState::Sending { .. } | TestRunState::Queued | TestRunState::Running => None,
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
        self.output.text()
    }

    /// Whether [`Self::output`] lacks its start.
    pub fn is_output_cut(&self) -> bool {
        self.output.is_cut()
    }

    /// Its output as a tab shows it.
    pub(super) fn shown_output(&self) -> TestOutput {
        TestOutput { id: self.id, command: self.command.clone(), printed: self.output.printed() }
    }

    pub(super) fn printed(&self) -> &CommandOutput {
        &self.output
    }

    /// How long it runs or ran; `None` when it has not started.
    pub fn took(&self) -> Option<Duration> {
        self.took.or_else(|| self.started.map(|started| started.elapsed()))
    }

    /// `sent` bytes of the `total` of its files are on the test machine.
    pub(super) fn sends(&mut self, sent: u64, total: u64) {
        self.state = TestRunState::Sending { sent, total };
    }

    /// It waits for `before` others.
    pub(super) fn wait_for(&mut self, before: usize) {
        self.state = TestRunState::Queued;
        self.before = before;
    }

    /// Its failed tests.
    pub fn failed(&self) -> impl Iterator<Item = &TestCase> {
        self.cases.iter().filter(|case| case.outcome == TestOutcome::Failed)
    }

    /// It, without its tests; `runs_single_tests` says whether some of them can be run alone, and
    /// `leaves_copy` whether its test machine keeps a copy that can be deleted.
    pub fn summary(&self, runs_single_tests: bool, leaves_copy: bool) -> TestRunSummary {
        TestRunSummary {
            id: self.id,
            command: self.command.clone(),
            on: self.on.clone(),
            state: self.state.clone(),
            before: self.before,
            counts: self.counts(),
            expected: self.expected(),
            ended_at_ms: self.ended_at_ms,
            took_ms: self.took.map(|took| took.as_millis() as u64),
            starting: self.starting(),
            runs_single_tests,
            has_output: self.output.printed() > 0,
            leaves_copy,
        }
    }

    /// How far the command is, while it runs and no test ended yet.
    fn starting(&self) -> Option<CommandProgress> {
        let started = self.started.filter(|_| self.state == TestRunState::Running && self.cases.is_empty())?;
        Some(CommandProgress { ran_ms: started.elapsed().as_millis() as u64, last_line: self.output.last_line().to_string() })
    }

    /// How `test` ended, when it is one of its tests.
    pub(super) fn ending(&self, test: &TestName) -> Option<TestEnding> {
        let case = self.cases.iter().rev().find(|case| case.test == *test)?;
        let place = case.place.as_ref().map(|place| TestPlace { path: self.dir.join(&place.path), line: place.line });
        Some(TestEnding { run: self.id, outcome: case.outcome, details: case.details.clone(), place })
    }

    /// Its turn came.
    pub(super) fn start(&mut self) {
        self.state = TestRunState::Running;
        self.started = Some(Instant::now());
    }

    /// The command printed `text`, which told `readings`.
    pub(super) fn heard(&mut self, text: &str, readings: Vec<TestReading>) {
        self.output.push(text);
        for reading in readings {
            match reading {
                TestReading::Expected(more) => self.expected += more,
                TestReading::Ended { test, outcome } => self.cases.push(TestCase { test, outcome, details: String::new(), place: None }),
                TestReading::Details { test, text, place } => {
                    if let Some(case) = self.cases.iter_mut().rev().find(|case| case.test == test) {
                        case.details = text;
                        case.place = place;
                    }
                }
            }
        }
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
        self.ended_at_ms = SystemTime::now().duration_since(UNIX_EPOCH).ok().map(|now| now.as_millis() as i64);
        self.state = TestRunState::Ended(end);
    }
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use super::{TestRun, TestRunEnd};
    use crate::plugin::{TestName, TestOutcome, TestReading};
    use crate::terminal::Exit;

    fn run() -> TestRun {
        TestRun::new("check".into(), PathBuf::from("/p"))
    }

    #[test]
    fn the_exit_code_decides_whatever_the_tests_say() {
        let test = TestName { group: "g".into(), name: "t".into() };
        let passed = TestReading::Ended { test, outcome: TestOutcome::Passed };
        let mut run = run();
        run.heard("t ok\n", vec![TestReading::Expected(1), passed]);
        run.exited(Exit::Code(101));
        assert_eq!(run.counts().failed, 0);
        assert_eq!(run.end(), Some(&TestRunEnd::Failed(Some(101))));
    }
}
