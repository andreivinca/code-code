//! What a thread's agent reports of the task it was given ([`crate::Turn::result`]), for
//! whoever gave it: another thread's agent, which reads fields rather than guess from the
//! last reply. code-code's own, not Agentloft's.

use serde::{Deserialize, Serialize};

/// How a task ended, as the agent that carried it out reports it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TaskResult {
    pub outcome: TaskOutcome,
    /// What was done or found, in a few sentences.
    pub summary: String,
    /// The commits made, as Git names them.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub commits: Vec<String>,
    /// What was run to verify the work, and how it went.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub checks: Vec<TaskCheck>,
    /// What is left to do or to decide.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub open: Vec<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TaskOutcome {
    /// All that was asked.
    Done,
    /// Some of it; the rest is in [`TaskResult::open`].
    Partial,
    /// It cannot go on without something it does not have, said in [`TaskResult::open`].
    Blocked,
    Failed,
}

/// Something run to verify the work: a build, tests, a try in the app.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TaskCheck {
    pub name: String,
    pub passed: bool,
    /// What it said, when that matters.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub detail: Option<String>,
}
