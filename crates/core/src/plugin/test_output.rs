//! What a plugin reads of the tests a command runs, from what the command prints.

use std::path::PathBuf;

use serde::{Deserialize, Serialize};

/// How a test ended.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum TestOutcome {
    Passed,
    Failed,
    /// Left out by the one who wrote it.
    Ignored,
}

/// A test, as its tool names it.
#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct TestName {
    /// What its tool runs it with others of: a package, a class, a file.
    pub group: String,
    pub name: String,
}

/// A line of a file, where a test failed.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct TestPlace {
    /// As the command printed it: from the folder it ran in, unless it is absolute.
    pub path: PathBuf,
    /// Counted from one.
    pub line: usize,
}

/// What a line of a command's output says of its tests.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum TestReading {
    /// This many more tests are about to run.
    Expected(usize),
    Ended { test: TestName, outcome: TestOutcome },
    /// What a failed test printed, which can come after the end of others.
    Details { test: TestName, text: String, place: Option<TestPlace> },
}

/// Reads the tests from a command's output. It only tells of tests: whether the command
/// succeeded is what its exit code says, whatever was read.
pub trait TestReader {
    /// What `line`, the next of the output, tells.
    fn read(&mut self, line: &str) -> Vec<TestReading>;
}
