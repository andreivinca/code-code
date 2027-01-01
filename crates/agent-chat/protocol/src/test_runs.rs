//! code-code's test runs, as the chat shows them: each is an item of the thread the runs
//! of another thread go to (`Request::OpenTests`), which its agent is not asked about.

use serde::{Deserialize, Serialize};

/// Where a test run is, and how it ended.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum TestRunState {
    /// It waits for its turn on the machine it runs on.
    Queued,
    Running,
    Passed,
    Failed,
    /// Someone stopped it.
    Stopped,
    /// The code-code that ran it ended meanwhile.
    Interrupted,
    /// Its command could not start.
    NotStarted,
}

impl TestRunState {
    pub fn has_ended(self) -> bool {
        !matches!(self, TestRunState::Queued | TestRunState::Running)
    }
}

/// How far a test run is.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct TestProgress {
    /// Names the run to the code-code that runs it.
    pub run_id: String,
    /// The machine it runs on; `None` for the one its project is on.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub place: Option<String>,
    pub state: TestRunState,
    /// How many tests ended, each way.
    pub passed: u32,
    pub failed: u32,
    pub ignored: u32,
    /// How many tests there are, as far as the command said; 0 when it does not say.
    pub expected: u32,
}

/// A test run: what was asked, and its report once it ended.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct TestRun {
    #[serde(flatten)]
    pub progress: TestProgress,
    /// The command line it runs.
    pub command: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub exit_code: Option<i32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub took_ms: Option<u64>,
    /// The tests that failed; not all of them when many did (`TestProgress::failed` counts them).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub failures: Vec<FailedTest>,
    /// Why it did not pass when no test says so: why it could not start, or the end of
    /// what the command printed (a build that failed).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
}

/// A test that failed.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct FailedTest {
    /// What its tool runs it with others of (a package, a class).
    pub group: String,
    pub name: String,
    /// What it printed, its start when it is long.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub details: String,
}

/// What a thread for test runs says of them, where threads are listed.
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
pub struct ThreadTests {
    /// The runs that have not ended, the oldest first.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub under_way: Vec<TestProgress>,
    /// The run that ended last.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last: Option<TestProgress>,
}

impl ThreadTests {
    /// Take in how far a run is now.
    pub fn note(&mut self, progress: TestProgress) {
        let known = self.under_way.iter().position(|run| run.run_id == progress.run_id);
        match (known, progress.state.has_ended()) {
            (Some(ix), false) => self.under_way[ix] = progress,
            (None, false) => self.under_way.push(progress),
            (known, true) => {
                if let Some(ix) = known {
                    self.under_way.remove(ix);
                }
                self.last = Some(progress);
            }
        }
    }
}
