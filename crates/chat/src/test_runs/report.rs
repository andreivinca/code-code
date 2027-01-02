//! A test run as agents are told of it, and how it stands in a line for people.

use agent_chat_model::items::human_duration;
use code_code_core::workspace::{TestRun as EngineRun, TestRunEnd, TestRunState as EngineState, TestRunSummary};
use serde::Serialize;

use crate::standing::cut;

/// How many failed tests a report holds.
const FAILURES_KEPT: usize = 50;

/// How many of the last lines a command printed say why it failed, when no test does.
const REASON_LINES: usize = 40;

/// Where a test run is, and how it ended.
#[derive(Debug, Clone, Copy, Serialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum TestRunState {
    /// The project's files go to the test machine it runs on.
    Sending,
    /// It waits for its turn on the machine it runs on.
    Queued,
    Running,
    Passed,
    Failed,
    /// Someone stopped it.
    Stopped,
    /// Its command could not start.
    NotStarted,
    /// The test machine it ran on was lost before it ended.
    Interrupted,
}

impl TestRunState {
    pub fn has_ended(self) -> bool {
        !matches!(self, TestRunState::Sending | TestRunState::Queued | TestRunState::Running)
    }

    fn said(self) -> &'static str {
        match self {
            TestRunState::Sending => "Sending the files",
            TestRunState::Queued => "Queued",
            TestRunState::Running => "Running",
            TestRunState::Passed => "Passed",
            TestRunState::Failed => "Failed",
            TestRunState::Stopped => "Stopped",
            TestRunState::NotStarted => "Could not start",
            TestRunState::Interrupted => "Interrupted",
        }
    }
}

/// How far a test run is.
#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub struct TestProgress {
    /// Names the run to the code-code that runs it.
    pub run_id: String,
    pub state: TestRunState,
    /// How many tests ended, each way.
    pub passed: usize,
    pub failed: usize,
    pub ignored: usize,
    /// How many tests there are, as far as the command said; 0 when it does not say.
    pub expected: usize,
}

/// A test run: what was asked, and its report once it ended.
#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub struct TestRun {
    #[serde(flatten)]
    pub progress: TestProgress,
    /// The command line it runs.
    pub command: String,
    /// The test machine it runs on, by its host from the project's; left out on the project's own.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub on: Option<String>,
    /// How much of the files that machine lacked is there, of a hundred, while they are sent.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub sent_percent: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub exit_code: Option<i32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub took_ms: Option<u64>,
    /// The tests that failed; not all of them when many did (`TestProgress::failed` counts them).
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub failures: Vec<FailedTest>,
    /// Why it did not pass when no test says so: why it could not start or go on, or the end of
    /// what the command printed (a build that failed).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
}

/// A test that failed.
#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub struct FailedTest {
    /// What its tool runs it with others of (a package, a class).
    pub group: String,
    pub name: String,
    /// What it printed, its start when it is long.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub details: String,
}

impl FailedTest {
    /// Its name, with what it ran with.
    pub fn full_name(&self) -> String {
        match self.group.is_empty() {
            true => self.name.clone(),
            false => format!("{} › {}", self.group, self.name),
        }
    }
}

/// `run` as agents are told of it.
pub fn described(run: &EngineRun) -> TestRun {
    let ended = run.end().is_some();
    let failures = run.failed().take(if ended { FAILURES_KEPT } else { 0 });
    let reason = match run.end() {
        Some(TestRunEnd::NotStarted(reason) | TestRunEnd::Interrupted(reason)) => Some(reason.clone()),
        Some(TestRunEnd::Failed(_)) if run.counts().failed == 0 => Some(last_lines(run.output(), REASON_LINES)),
        _ => None,
    };
    TestRun {
        failures: failures.map(|case| FailedTest { group: case.test.group.clone(), name: case.test.name.clone(), details: cut(&case.details) }).collect(),
        reason,
        ..summarized(&run.summary(false, false))
    }
}

/// `run` as agents are told of it, without the tests that failed and why.
pub fn summarized(run: &TestRunSummary) -> TestRun {
    let (state, exit_code) = match &run.state {
        EngineState::Sending { .. } => (TestRunState::Sending, None),
        EngineState::Queued => (TestRunState::Queued, None),
        EngineState::Running => (TestRunState::Running, None),
        EngineState::Ended(end) => (state_of(end), exit_code(end)),
    };
    let sent_percent = match run.state {
        EngineState::Sending { sent, total } => (sent * 100).checked_div(total),
        _ => None,
    };
    TestRun {
        progress: TestProgress {
            run_id: run.id.to_string(),
            state,
            passed: run.counts.passed,
            failed: run.counts.failed,
            ignored: run.counts.ignored,
            expected: run.expected,
        },
        command: run.command.clone(),
        on: run.on.clone(),
        sent_percent,
        exit_code,
        took_ms: run.took_ms,
        failures: Vec::new(),
        reason: None,
    }
}

fn exit_code(end: &TestRunEnd) -> Option<i32> {
    match end {
        TestRunEnd::Passed => Some(0),
        TestRunEnd::Failed(code) => *code,
        TestRunEnd::Stopped | TestRunEnd::NotStarted(_) | TestRunEnd::Interrupted(_) => None,
    }
}

/// The state of a run that ended so, as agents are told of it.
pub fn state_of(end: &TestRunEnd) -> TestRunState {
    match end {
        TestRunEnd::Passed => TestRunState::Passed,
        TestRunEnd::Failed(_) => TestRunState::Failed,
        TestRunEnd::Stopped => TestRunState::Stopped,
        TestRunEnd::NotStarted(_) => TestRunState::NotStarted,
        TestRunEnd::Interrupted(_) => TestRunState::Interrupted,
    }
}

/// The last `count` lines of `text`.
pub fn last_lines(text: &str, count: usize) -> String {
    let lines: Vec<&str> = text.lines().collect();
    lines[lines.len().saturating_sub(count)..].join("\n")
}

/// How the run stands, in one line: `Running · 212 of 840`, `Failed · 3 of 840 · 1m 20s`.
/// Not every tool says how many tests it is about to run: then `Running · 212`.
pub fn headline(run: &TestRun) -> String {
    let TestProgress { state, passed, failed, ignored, expected, .. } = run.progress;
    let ended = passed + failed + ignored;
    let count = match state {
        TestRunState::Sending => run.sent_percent.map(|percent| format!("{percent}%")),
        TestRunState::Running if expected > ended => Some(format!("{ended} of {expected}")),
        TestRunState::Running if ended > 0 => Some(ended.to_string()),
        TestRunState::Passed if ended > 0 => Some(format!("{ended} tests")),
        TestRunState::Failed if failed > 0 => Some(format!("{failed} of {ended}")),
        TestRunState::Failed => run.exit_code.map(|code| format!("exit code {code}")),
        _ => None,
    };
    let took = run.took_ms.filter(|_| state.has_ended()).map(|ms| human_duration(ms as i64));
    let parts = [Some(state.said().to_string()), count, took];
    parts.into_iter().flatten().collect::<Vec<_>>().join(" · ")
}

#[cfg(test)]
mod tests {
    use super::{TestProgress, TestRun, TestRunState, headline, last_lines};

    #[test]
    fn the_last_lines_are_all_of_a_short_text() {
        assert_eq!(last_lines("a\nb\nc\n", 2), "b\nc");
        assert_eq!(last_lines("a", 2), "a");
    }

    #[test]
    fn a_headline_says_how_the_run_stands() {
        let run = |state, passed, failed, exit_code, took_ms| TestRun {
            progress: TestProgress { run_id: "1".into(), state, passed, failed, ignored: 0, expected: 40 },
            command: "cargo test".into(),
            on: None,
            sent_percent: None,
            exit_code,
            took_ms,
            failures: Vec::new(),
            reason: None,
        };
        assert_eq!(headline(&run(TestRunState::Queued, 0, 0, None, None)), "Queued");
        assert_eq!(headline(&TestRun { sent_percent: Some(45), ..run(TestRunState::Sending, 0, 0, None, None) }), "Sending the files · 45%");
        assert_eq!(headline(&run(TestRunState::Running, 11, 1, None, Some(5000))), "Running · 12 of 40");
        assert_eq!(headline(&run(TestRunState::Running, 39, 1, None, None)), "Running · 40");
        assert_eq!(headline(&run(TestRunState::Passed, 40, 0, Some(0), None)), "Passed · 40 tests");
        assert_eq!(headline(&run(TestRunState::Failed, 37, 3, Some(101), None)), "Failed · 3 of 40");
        assert_eq!(headline(&run(TestRunState::Failed, 0, 0, Some(101), None)), "Failed · exit code 101");
    }
}
