//! What the workspace's tests share: a workspace without a project, folders of
//! their own, and a project that builds with a program that does nothing.

use std::cell::RefCell;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::mpsc::Receiver;
use std::time::Duration;

use super::{Session, Workspace};
use crate::events::Events;
use crate::explorer::Node;
use crate::plugin::{BuildPlan, BuildScope, CommandLine, Diagnostic, ProjectModel, RunMenu, Scan, TestGroup, TestGroups, TestListReader, TestName, TestOutcome, TestReader, TestReading, TestSearch, TestSearchBy, TestSearchNeeds};
use crate::runtime::Model;
use crate::state::AppState;
use crate::test_queue::TestQueue;

/// A workspace with no project, whose state is kept in memory only.
pub(super) fn workspace() -> Model<Workspace> {
    Model::new_cyclic(|this| Workspace::new(this, None, Session::Project, Events::default(), Rc::new(RefCell::new(AppState::first())), TestQueue::default()))
}

/// An empty folder for one test, named after `name`.
pub(super) fn scratch_dir(name: &str) -> PathBuf {
    static NEXT: AtomicUsize = AtomicUsize::new(0);
    let dir = std::env::temp_dir().join(format!("code-code-test-{}-{}-{name}", std::process::id(), NEXT.fetch_add(1, Ordering::SeqCst)));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

/// A project of `dir` whose explorer root is labelled `new`. When `held` is given, the
/// first scan waits for a message on it and is labelled `old`. Its build tool prints an
/// error as `error: ` and the file, and its tests are the lines `ok NAME` and `bad NAME`.
pub(super) struct SampleProject {
    dir: PathBuf,
    held: RefCell<Option<Receiver<()>>>,
    /// The command that lists its tests, each a line of its group and its name, and what it needs.
    list_tests: Option<(String, TestSearchNeeds)>,
}

impl SampleProject {
    pub(super) fn new(dir: &Path, held: Option<Receiver<()>>) -> Self {
        Self { dir: dir.to_path_buf(), held: RefCell::new(held), list_tests: None }
    }

    /// It, with its tests listed by `command`, in the shell the tests of it are written for.
    #[cfg(unix)]
    pub(super) fn listing_tests(self, command: &str, needs: TestSearchNeeds) -> Self {
        Self { list_tests: Some((command.to_string(), needs)), ..self }
    }
}

impl ProjectModel for SampleProject {
    fn path(&self) -> &Path {
        &self.dir
    }

    fn dir(&self) -> &Path {
        &self.dir
    }

    fn name(&self) -> &str {
        "Sample"
    }

    fn noun(&self) -> &'static str {
        "Project"
    }

    fn explorer_title(&self) -> &'static str {
        "Sample"
    }

    fn scanner(&self) -> Box<dyn FnOnce() -> Scan + Send> {
        let held = self.held.borrow_mut().take();
        Box::new(move || {
            let label = match held {
                Some(release) => {
                    let _ = release.recv_timeout(Duration::from_secs(5));
                    "old"
                }
                None => "new",
            };
            Scan { root: Node { id: "root:".into(), label: label.into(), children: Vec::new() }, ignored: Vec::new(), ignored_files: Default::default() }
        })
    }

    fn run_menu(&self) -> Option<RunMenu> {
        Some(RunMenu { label: "Sample".into(), detail: String::new(), sections: Vec::new() })
    }

    fn build_plan(&self, _: &BuildScope, _: bool) -> anyhow::Result<BuildPlan> {
        Ok(BuildPlan { command: CommandLine::new("true", Vec::new()), dir: self.dir.clone() })
    }

    fn test_commands(&self) -> Vec<String> {
        vec!["echo ok usual".into()]
    }

    fn test_reader(&self, _command: &str) -> Option<Box<dyn TestReader>> {
        Some(Box::new(SampleReader))
    }

    /// Only for a project that lists its tests.
    fn command_for_tests(&self, command: &str, tests: &[TestName]) -> Option<String> {
        self.list_tests.as_ref()?;
        Some(tests.iter().fold(command.to_string(), |command, test| format!("{command}; echo ok {}", test.name)))
    }

    fn test_search(&self) -> Option<TestSearch> {
        let (line, needs) = self.list_tests.clone()?;
        Some(TestSearch { needs, by: TestSearchBy::Command { line, reader: Box::new(SampleListReader::default()) } })
    }

    fn parse_diagnostic(&self, line: &str) -> Option<Diagnostic> {
        let file = line.strip_prefix("error: ")?;
        Some(Diagnostic { file: self.dir.join(file), line: 1, column: 1, is_error: true, code: String::new(), message: String::new() })
    }
}

/// Reads the tests of a [`SampleProject`].
struct SampleReader;

impl TestReader for SampleReader {
    fn read(&mut self, line: &str) -> Vec<TestReading> {
        let outcome = |said: &str| match said {
            "ok" => Some(TestOutcome::Passed),
            "bad" => Some(TestOutcome::Failed),
            _ => None,
        };
        let ended = line.split_once(' ').and_then(|(said, name)| Some(TestReading::Ended { test: TestName { group: "sample".into(), name: name.into() }, outcome: outcome(said)? }));
        ended.into_iter().collect()
    }
}

/// Reads the tests a [`SampleProject`] lists: a group and a name a line, or a file, `FILE:`, whose
/// tests are not known.
#[derive(Default)]
struct SampleListReader(TestGroups);

impl TestListReader for SampleListReader {
    fn read(&mut self, line: &str) {
        if let Some((group, test)) = line.split_once(' ') {
            self.0.add(group, test);
        } else if let Some(file) = line.strip_suffix(':') {
            self.0.group(file);
        }
    }

    fn found(self: Box<Self>) -> Vec<TestGroup> {
        self.0.into_groups()
    }
}
