//! What a machine asks of a test machine, and what it hears of it: the files its checkout has,
//! the command to run on them, and what that prints.

use std::rc::Rc;

use serde::{Deserialize, Serialize};
use smol::channel::Receiver;

use crate::runtime::LocalFuture;
use crate::sent_files::Piece;
use crate::workspace::TestRunEnd;

/// Tests a machine is asked to run on the files it was sent.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SentTests {
    /// The top folder of the files, where they come from: the same one is the same copy there.
    pub root: String,
    /// The path of the project from that folder, with `/` separators; empty for the folder itself.
    pub project: String,
    /// The kind of project: a plugin's, or a folder.
    pub kind: String,
    /// Its git branch; empty outside a repository.
    pub branch: String,
    /// The command line to run in the project's folder.
    pub command: String,
}

/// Whose project a test machine has a copy of, to run its tests: what tells the copy from the
/// machine's own projects, and from the other copies.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct TestsOf {
    /// The computer that sent it (`me@laptop`).
    pub computer: String,
    /// The top folder of its files there.
    pub root: String,
    /// The git branch it was sent from; empty outside a repository.
    pub branch: String,
}

impl TestsOf {
    /// What its row says under its name: the branch it was sent from and the computer.
    pub fn origin(&self) -> String {
        match self.branch.as_str() {
            "" => self.computer.clone(),
            branch => format!("{branch} · {}", self.computer),
        }
    }
}

/// What the user is told as they are asked whether a project leaves the Projects list: that
/// its files stay, unless it is a copy that tests run on, which is deleted.
pub fn removal_detail(tests_of: Option<&TestsOf>) -> String {
    match tests_of {
        Some(of) => format!("This copy, sent here to run tests on, is deleted. The project on {} stays as it is.", of.computer),
        None => "It only leaves the Projects list. Its files stay on disk.".to_string(),
    }
}

/// What is heard of tests from the machine that runs them.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum TestsHeard {
    /// This many runs of the machine go before them.
    Waits(usize),
    /// Their command started, on a copy of the files whose top folder is this one.
    Started { root: String },
    /// The command printed these lines.
    Printed(Vec<String>),
    /// The last of them.
    Ended(TestRunEnd),
}

/// The files of a checkout offered to a test machine.
pub struct OfferedTests {
    /// The hashes of what the machine lacks.
    pub missing: Vec<String>,
    pub tests: Rc<dyn TestsThere>,
}

/// Tests on their way to a test machine, or running there. Dropping it ends them.
pub trait TestsThere {
    /// Send parts of the files it lacks, those of each file in their order.
    fn send(&self, pieces: Vec<Piece>) -> LocalFuture<anyhow::Result<()>>;

    /// Run `tests` on the files, all sent: what is heard of them, until they ended or the
    /// machine is no longer reached.
    fn run(&self, tests: SentTests) -> LocalFuture<anyhow::Result<Receiver<TestsHeard>>>;
}
