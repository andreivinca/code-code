//! The test runs of a workspace: a command run in its project's folder, which waits for
//! its turn in the machine's queue, and the tests read from what it prints. A run ends
//! with its workspace.

mod process;
mod report;

use smol::channel::Receiver;

pub use report::{TestCase, TestCounts, TestRun, TestRunEnd, TestRunState};

use super::Workspace;
use crate::events::TestRunId;
use crate::plugin::TestReader;
use crate::runtime::{self, Task, WeakModel};
use crate::test_queue::{TestQueue, Turn};
use process::{Heard, TestProcess};

/// How many runs that ended are kept.
const ENDED_KEPT: usize = 20;

/// The runs of a workspace, and what those that have not ended hold.
pub(super) struct TestRuns {
    queue: TestQueue,
    /// The oldest first.
    runs: Vec<TestRun>,
    active: Vec<ActiveRun>,
}

/// A run that waits or runs. Dropping it ends its process and its turn.
struct ActiveRun {
    id: TestRunId,
    process: Option<TestProcess>,
    _turn: Turn,
    _task: Task<()>,
}

impl TestRuns {
    pub(super) fn new(queue: TestQueue) -> Self {
        Self { queue, runs: Vec::new(), active: Vec::new() }
    }

    fn run_mut(&mut self, id: TestRunId) -> Option<&mut TestRun> {
        self.runs.iter_mut().find(|run| run.id() == id)
    }

    /// Let the oldest of the ended runs go beyond those kept.
    fn forget_old(&mut self) {
        let ended = self.runs.iter().filter(|run| run.end().is_some()).count();
        for _ in ENDED_KEPT..ended {
            if let Some(oldest) = self.runs.iter().position(|run| run.end().is_some()) {
                self.runs.remove(oldest);
            }
        }
    }

    /// The commands of those that have not ended, for people.
    pub(super) fn active_commands(&self) -> impl Iterator<Item = &str> {
        self.runs.iter().filter(|run| run.end().is_none()).map(TestRun::command)
    }

    /// End those that have not ended.
    pub(super) fn stop_all(&mut self) {
        self.active.clear();
        for run in self.runs.iter_mut().filter(|run| run.end().is_none()) {
            run.finish(TestRunEnd::Stopped);
        }
    }
}

impl Workspace {
    /// The test runs asked for here, the oldest first; only the last of those that ended.
    pub fn test_runs(&self) -> &[TestRun] {
        &self.test_runs.runs
    }

    pub fn test_run(&self, id: TestRunId) -> Option<&TestRun> {
        self.test_runs.runs.iter().find(|run| run.id() == id)
    }

    /// The commands that run the project's tests, as its plugin knows them, the usual one first.
    pub fn test_commands(&self) -> Vec<String> {
        self.project.as_ref().map(|project| project.model().test_commands()).unwrap_or_default()
    }

    /// Run `command`, the usual one of the project's when `None`, in the project's folder
    /// once the machine's queue lets it. Documents are saved first, as building does.
    pub fn run_tests(&mut self, command: Option<&str>) -> anyhow::Result<TestRunId> {
        let project = self.project.as_ref().filter(|project| project.model().has_terminals()).ok_or_else(|| anyhow::anyhow!("There is no project of files to test here"))?;
        let command = match command.map(str::trim) {
            Some("") => anyhow::bail!("The command cannot be empty"),
            Some(command) => command.to_string(),
            None => self.test_commands().into_iter().next().ok_or_else(|| anyhow::anyhow!("code-code knows no command that tests {}; give one", project.name()))?,
        };
        let dir = project.dir().to_path_buf();
        self.save_before_running()?;
        let run = TestRun::new(command, dir);
        let id = run.id();
        let (turn, called) = self.test_runs.queue.enter(run.dir());
        let task = runtime::spawn(carry_out(self.this.clone(), id, called));
        self.test_runs.active.push(ActiveRun { id, process: None, _turn: turn, _task: task });
        self.test_runs.runs.push(run);
        self.changed();
        Ok(id)
    }

    /// Stop run `id`, with all it started, or take it out of the queue.
    pub fn stop_test_run(&mut self, id: TestRunId) -> anyhow::Result<()> {
        let run = self.test_runs.run_mut(id).ok_or_else(|| anyhow::anyhow!("There is no such test run here"))?;
        anyhow::ensure!(run.end().is_none(), "The test run has ended");
        self.end_test_run(id, |run| run.finish(TestRunEnd::Stopped));
        Ok(())
    }

    /// Stop the run `name` names, when it is one of those here that have not ended.
    pub(crate) fn stop_test_run_named(&mut self, name: &str) {
        let named = self.test_runs.active.iter().map(|active| active.id).find(|id| id.to_string() == name);
        if let Some(id) = named {
            self.end_test_run(id, |run| run.finish(TestRunEnd::Stopped));
        }
    }

    /// Run `id`'s turn came: start its command. `None` when it did not start, which ends it.
    fn start_test_run(&mut self, id: TestRunId) -> Option<(Receiver<Heard>, Option<Box<dyn TestReader>>)> {
        let model = self.project.as_ref()?.model();
        let (reader, tools) = (model.test_reader(), model.tool_dirs());
        let run = self.test_runs.run_mut(id)?;
        run.start();
        let started = TestProcess::start(run.command(), run.dir(), &tools);
        let (process, heard) = match started {
            Ok(started) => started,
            Err(error) => {
                self.end_test_run(id, |run| run.finish(TestRunEnd::NotStarted(format!("{error:#}"))));
                return None;
            }
        };
        self.test_runs.active.iter_mut().find(|active| active.id == id)?.process = Some(process);
        self.changed();
        Some((heard, reader))
    }

    /// The command of run `id` ended by itself.
    fn test_run_exited(&mut self, id: TestRunId, exit: crate::terminal::Exit) {
        if let Some(process) = self.test_runs.active.iter_mut().find(|active| active.id == id).and_then(|active| active.process.take()) {
            process.ended();
        }
        self.end_test_run(id, |run| run.exited(exit));
    }

    /// Run `id` ended, as `end` says: the next in the queue can go.
    fn end_test_run(&mut self, id: TestRunId, end: impl FnOnce(&mut TestRun)) {
        if let Some(run) = self.test_runs.run_mut(id) {
            end(run);
        }
        self.test_runs.active.retain(|active| active.id != id);
        self.test_runs.forget_old();
        self.changed();
    }
}

/// Run `id` of `workspace` from its turn, which `called` says, to its end.
async fn carry_out(workspace: WeakModel<Workspace>, id: TestRunId, called: Receiver<()>) {
    if called.recv().await.is_err() {
        return;
    }
    let Ok(Some((heard, mut reader))) = workspace.update(|workspace| workspace.start_test_run(id)) else {
        return;
    };
    while let Ok(first) = heard.recv().await {
        let mut batch = vec![first];
        while let Ok(more) = heard.try_recv() {
            batch.push(more);
        }
        let taken = workspace.update(|workspace| {
            for heard in batch {
                match heard {
                    Heard::Line(line) => {
                        let readings = reader.as_mut().map(|reader| reader.read(&line)).unwrap_or_default();
                        if let Some(run) = workspace.test_runs.run_mut(id) {
                            run.heard(&line, readings);
                        }
                    }
                    Heard::Ended(exit) => workspace.test_run_exited(id, exit),
                }
            }
            workspace.changed();
        });
        if taken.is_err() {
            return;
        }
    }
}

#[cfg(all(test, unix))]
mod tests {
    use std::fs;
    use std::path::Path;
    use std::time::{Duration, Instant};

    use super::{TestRunEnd, TestRunState};
    use crate::events::{FrontendId, TestRunId};
    use crate::plugin::TestOutcome;
    use crate::project::Project;
    use crate::runtime::{self, Model};
    use crate::workspace::Workspace;
    use crate::workspace::test_support::{SampleProject, scratch_dir, workspace};

    fn opened(dir: &Path) -> Model<Workspace> {
        let workspace = workspace();
        workspace.update(|w| w.load_project(Project::new("sample", Box::new(SampleProject::new(dir, None)))));
        workspace
    }

    fn wait(workspace: &Model<Workspace>, ready: impl Fn(&Workspace) -> bool) {
        runtime::block_on(async {
            let start = Instant::now();
            while !ready(&workspace.read()) {
                assert!(start.elapsed() < Duration::from_secs(10), "{:?}", workspace.read().test_runs());
                runtime::sleep(Duration::from_millis(5)).await;
            }
        });
    }

    fn state(workspace: &Workspace, id: TestRunId) -> TestRunState {
        workspace.test_run(id).unwrap().state().clone()
    }

    #[test]
    fn a_run_reads_its_tests_and_ends_as_its_command_does() {
        let dir = scratch_dir("test-run");
        let workspace = opened(&dir);
        let notes = dir.join("notes.txt");
        fs::write(&notes, "old").unwrap();
        let id = workspace.update(|w| {
            w.write_file(&notes, "ok saved".into(), false, FrontendId::next()).unwrap();
            w.run_tests(Some("cat notes.txt; echo; echo 'bad second' >&2; echo ok third; exit 3")).unwrap()
        });
        wait(&workspace, |w| w.test_run(id).unwrap().end().is_some());
        let read = workspace.read();
        let run = read.test_run(id).unwrap();
        assert_eq!(run.end(), Some(&TestRunEnd::Failed(Some(3))));
        assert_eq!(run.output(), "ok saved\nbad second\nok third\n");
        let cases: Vec<_> = run.cases().iter().map(|case| (case.test.name.as_str(), case.outcome)).collect();
        assert_eq!(cases, [("saved", TestOutcome::Passed), ("second", TestOutcome::Failed), ("third", TestOutcome::Passed)]);
    }

    #[test]
    fn a_run_waits_for_the_one_before_and_goes_when_that_is_stopped() {
        let dir = scratch_dir("test-run-queue");
        let workspace = opened(&dir);
        let (first, second) = workspace.update(|w| (w.run_tests(Some("echo ok begun; sleep 60")).unwrap(), w.run_tests(None).unwrap()));
        wait(&workspace, |w| w.test_run(first).unwrap().counts().passed == 1);
        assert_eq!(state(&workspace.read(), second), TestRunState::Queued);
        assert!(workspace.read().work().describe().contains(&"The tests: echo ok begun; sleep 60".to_string()));

        workspace.update(|w| w.stop_test_run(first)).unwrap();
        assert_eq!(state(&workspace.read(), first), TestRunState::Ended(TestRunEnd::Stopped));
        wait(&workspace, |w| w.test_run(second).unwrap().end().is_some());
        assert_eq!(state(&workspace.read(), second), TestRunState::Ended(TestRunEnd::Passed));
        assert!(workspace.update(|w| w.stop_test_run(second)).is_err());
    }

    #[test]
    fn closing_the_workspace_ends_its_runs_and_what_they_started() {
        let dir = scratch_dir("test-run-close");
        let workspace = opened(&dir);
        workspace.update(|w| w.run_tests(Some("(sleep 1; touch left) & wait")).unwrap());
        wait(&workspace, |w| w.test_runs()[0].state() == &TestRunState::Running);
        std::thread::sleep(Duration::from_millis(200));
        workspace.update(Workspace::shutdown);
        assert_eq!(workspace.read().test_runs()[0].end(), Some(&TestRunEnd::Stopped));
        std::thread::sleep(Duration::from_millis(1500));
        assert!(!dir.join("left").exists());
    }

    #[test]
    fn what_a_command_leaves_running_does_not_keep_the_run_going() {
        let dir = scratch_dir("test-run-background");
        let workspace = opened(&dir);
        let asked = Instant::now();
        let id = workspace.update(|w| w.run_tests(Some("sleep 8 & echo ok done")).unwrap());
        wait(&workspace, |w| w.test_run(id).unwrap().end().is_some());
        assert_eq!(state(&workspace.read(), id), TestRunState::Ended(TestRunEnd::Passed));
        assert!(asked.elapsed() < Duration::from_secs(6));
    }
}
