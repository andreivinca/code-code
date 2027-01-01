//! The test runs of a workspace: a command run in its project's folder, which waits for
//! its turn in the machine's queue, and the tests read from what it prints. A run ends
//! with its workspace.

mod plain;
mod process;
mod report;
mod search;

use smol::channel::Receiver;

pub use report::{TestCase, TestCounts, TestEnding, TestReport, TestRow, TestRun, TestRunEnd, TestRunState, TestRunSummary};
pub use search::{CommandProgress, FoundSummary, TestSearchStage, TestSearchStatus};

use super::{Content, Document, Workspace};
use crate::events::{TerminalId, TestRunId};
use crate::plugin::{TestName, TestReader};
use crate::runtime::{self, Task, WeakModel};
use crate::terminal::{Exit, TerminalKind};
use crate::test_queue::{TestQueue, Turn};
use plain::plain_text;
use process::{Heard, TestProcess};
use search::TestFinder;

/// How many runs that ended are kept.
const ENDED_KEPT: usize = 20;

/// What the tab with a run's output is called.
const OUTPUT_TITLE: &str = "Tests";

/// Which tests of a run to run again.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum TestsAgain {
    All,
    Failed,
    /// Those of this name.
    Named(String),
}

/// Which tests of a project to run.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum TestsAsked {
    /// Those `command` runs, the project's usual one when `None`: all of them, or only those of
    /// `group`, or only `test` of it.
    Of { command: Option<String>, group: Option<String>, test: Option<String> },
    /// Those of a run, again.
    Again(TestRunId, TestsAgain),
}

/// The runs of a workspace, and what those that have not ended hold.
pub(super) struct TestRuns {
    queue: TestQueue,
    /// The oldest first.
    runs: Vec<TestRun>,
    active: Vec<ActiveRun>,
    finder: TestFinder,
    /// The run or the search whose output a tab of the terminal panel shows, and the tab.
    shown: Option<(TestRunId, TerminalId)>,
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
        Self { queue, runs: Vec::new(), active: Vec::new(), finder: TestFinder::default(), shown: None }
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

    /// End those that have not ended, and the search for the tests.
    pub(super) fn stop_all(&mut self) {
        self.active.clear();
        self.finder.stop();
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

    /// The test runs asked for here, the oldest first, as lists show them.
    pub fn test_run_summaries(&self) -> Vec<TestRunSummary> {
        self.test_runs.runs.iter().map(|run| run.summary(self.runs_single_tests(run))).collect()
    }

    /// Whether some of the tests of `run` can be run without the others.
    fn runs_single_tests(&self, run: &TestRun) -> bool {
        run.cases().first().is_some_and(|case| self.command_for_tests(run, std::slice::from_ref(&case.test)).is_some())
    }

    fn command_for_tests(&self, run: &TestRun, tests: &[TestName]) -> Option<String> {
        self.project.as_ref()?.model().command_for_tests(run.command(), tests)
    }

    /// The command that runs `tests` of run `id` again.
    pub fn command_to_test_again(&self, id: TestRunId, tests: &TestsAgain) -> anyhow::Result<String> {
        let run = self.known_test_run(id)?;
        let tests: Vec<TestName> = match tests {
            TestsAgain::All => return Ok(run.command().to_string()),
            TestsAgain::Failed => run.failed().map(|case| case.test.clone()).collect(),
            TestsAgain::Named(name) => run.cases().iter().filter(|case| case.test.name == *name).map(|case| case.test.clone()).take(1).collect(),
        };
        anyhow::ensure!(!tests.is_empty(), "The run has no such test");
        self.command_for_tests(run, &tests).ok_or_else(|| anyhow::anyhow!("code-code cannot run only some of the tests of `{}`", run.command()))
    }

    fn known_test_run(&self, id: TestRunId) -> anyhow::Result<&TestRun> {
        self.test_run(id).ok_or_else(|| anyhow::anyhow!("There is no such test run here"))
    }

    /// The tests of run `id` that ended, from the one numbered `from` on.
    pub fn tests_since(&self, id: TestRunId, from: usize) -> anyhow::Result<Vec<TestRow>> {
        let cases = self.known_test_run(id)?.cases().iter().skip(from);
        Ok(cases.map(|case| TestRow { test: case.test.clone(), outcome: case.outcome }).collect())
    }

    /// The details of `test` as it ended in run `id`.
    fn ended_test_report(&self, id: TestRunId, test: &TestName) -> anyhow::Result<TestReport> {
        let run = self.known_test_run(id)?;
        let ending = run.ending(test).ok_or_else(|| anyhow::anyhow!("{} is no test of that run", test.name))?;
        let runs_alone = self.command_for_tests(run, std::slice::from_ref(test)).is_some();
        Ok(TestReport { test: test.clone(), ending: Some(ending), runs_alone })
    }

    /// The details of `test`, which was found: as it ended last, if it ran.
    fn found_test_report(&self, test: &TestName) -> anyhow::Result<TestReport> {
        if let Some(run) = self.test_runs.runs.iter().rev().find(|run| run.ending(test).is_some()) {
            return self.ended_test_report(run.id(), test);
        }
        let is_found = self.found_tests().iter().any(|group| group.name == test.group && group.tests.contains(&test.name));
        anyhow::ensure!(is_found, "No test {} was found", test.name);
        let runs_alone = self.command_to_test(None, Some(&test.group), Some(&test.name)).is_ok();
        Ok(TestReport { test: test.clone(), ending: None, runs_alone })
    }

    /// Show the details of `test` in its tab: as it ended in run `id`, or, when `None`, as it
    /// ended last, if it ran. The tab then shows how the test ends in the runs to come.
    pub fn open_test(&mut self, id: Option<TestRunId>, test: &TestName) -> anyhow::Result<()> {
        let report = match id {
            Some(id) => self.ended_test_report(id, test)?,
            None => self.found_test_report(test)?,
        };
        let ix = match self.docs.tabs.position(|doc| doc.test().is_some_and(|open| open.test == *test)) {
            Some(ix) => {
                *self.docs[ix].content_mut() = Content::Test(report);
                ix
            }
            None => self.docs.tabs.push(Document::of_test(self.base_dir(), report)),
        };
        self.activate_document(ix, true);
        Ok(())
    }

    /// Show in the tabs of tests how those of run `id` ended.
    fn show_ended_tests(&mut self, id: TestRunId) {
        for ix in 0..self.docs.len() {
            let report = self.docs[ix].test().and_then(|open| self.ended_test_report(id, &open.test).ok());
            if let Some(report) = report {
                *self.docs[ix].content_mut() = Content::Test(report);
            }
        }
    }

    /// Show the output of run or search `id` in a tab of its own, in place of the one before: selected
    /// if that one was.
    fn show_test_output(&mut self, id: TestRunId) {
        let before = self.test_runs.shown.take().map(|(_, tab)| tab);
        let was_selected = before.is_some() && self.terminals.active().map(|terminal| terminal.id()) == before;
        if let Some(before) = before {
            self.close_terminal_tab(before);
        }
        let tab = self.add_output_terminal(TerminalKind::Tests, OUTPUT_TITLE);
        if let Some(ix) = self.terminals.position(|terminal| was_selected && terminal.id() == tab) {
            self.terminals.activate(ix);
        }
        self.test_runs.shown = Some((id, tab));
    }

    /// The tab that shows the output of run or search `id`, while it shows.
    fn test_output_tab(&self, id: TestRunId) -> Option<TerminalId> {
        self.test_runs.shown.filter(|(shown, _)| *shown == id).map(|(_, tab)| tab)
    }

    /// Add `output` to the tab that shows that of run or search `id`, if one does.
    fn feed_test_output(&mut self, id: TestRunId, output: &str) {
        if let Some(tab) = self.test_output_tab(id) {
            self.feed_terminal(tab, output);
        }
    }

    /// The command of run or search `id` ended, as `exit` says: so does the tab with its output.
    fn finish_test_output(&mut self, id: TestRunId, exit: Exit) {
        if let Some(tab) = self.test_output_tab(id) {
            self.finish_terminal(tab, exit);
        }
    }

    /// The tab with the tests' output ended: closed while its run or search goes on, it ends that.
    pub(super) fn test_output_ended(&mut self) {
        if self.test_runs.shown.is_some_and(|(id, _)| self.test_runs.finder.goes_on(id)) {
            self.stop_finding_tests();
            return;
        }
        let running = self.test_runs.shown.and_then(|(id, _)| self.test_runs.active.iter().find(|active| active.id == id));
        if let Some(id) = running.map(|active| active.id) {
            self.end_test_run(id, |run| run.finish(TestRunEnd::Stopped));
        }
    }

    /// Run `command`, the usual one of the project's when `None`, in the project's folder
    /// once the machine's queue lets it. Documents are saved first, as building does.
    pub fn run_tests(&mut self, command: Option<&str>) -> anyhow::Result<TestRunId> {
        let project = self.project.as_ref().filter(|project| project.model().has_terminals()).ok_or_else(|| anyhow::anyhow!("There is no project of files to test here"))?;
        let command = self.test_command_or_usual(command)?;
        let dir = project.dir().to_path_buf();
        self.save_before_running()?;
        let run = TestRun::new(command, dir);
        let id = run.id();
        let (turn, places) = self.test_runs.queue.enter(run.dir());
        let task = runtime::spawn(carry_out(self.this.clone(), id, places));
        self.test_runs.active.push(ActiveRun { id, process: None, _turn: turn, _task: task });
        self.test_runs.runs.push(run);
        self.changed();
        Ok(id)
    }

    /// `command`, or the project's usual one.
    fn test_command_or_usual(&self, command: Option<&str>) -> anyhow::Result<String> {
        match command.map(str::trim) {
            Some("") => anyhow::bail!("The command cannot be empty"),
            Some(command) => Ok(command.to_string()),
            None => self.test_commands().into_iter().next().ok_or_else(|| {
                let project = self.project.as_ref().map_or("this", |project| project.name());
                anyhow::anyhow!("code-code knows no command that tests {project}; give one")
            }),
        }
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
    fn start_test_run(&mut self, id: TestRunId) -> Option<Started> {
        let model = self.project.as_ref()?.model();
        let run = self.test_runs.run_mut(id)?;
        let (reader, tools) = (model.test_reader(run.command()), model.tool_dirs());
        run.start();
        let started = TestProcess::start(run.command(), run.dir(), &tools, model.test_env());
        let (process, heard) = match started {
            Ok(started) => started,
            Err(error) => {
                self.end_test_run(id, |run| run.finish(TestRunEnd::NotStarted(format!("{error:#}"))));
                return None;
            }
        };
        self.test_runs.active.iter_mut().find(|active| active.id == id)?.process = Some(process);
        self.show_test_output(id);
        self.changed();
        Some(Started { heard, reader })
    }

    /// `before` others go before run `id`.
    fn test_run_waits(&mut self, id: TestRunId, before: usize) {
        if let Some(run) = self.test_runs.run_mut(id) {
            run.wait_for(before);
            self.changed();
        }
    }

    /// The command of run `id` ended by itself.
    fn test_run_exited(&mut self, id: TestRunId, exit: Exit) {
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
        self.finish_test_output(id, self.test_run(id).map_or(Exit::Killed, exit_of));
        self.test_runs.forget_old();
        self.changed();
    }
}

/// What a run whose command started gives.
struct Started {
    heard: Receiver<Heard>,
    /// What finds the tests in the output; `None` when the project knows no way to.
    reader: Option<Box<dyn TestReader>>,
}

/// How the process of `run`, which ended, did.
fn exit_of(run: &TestRun) -> Exit {
    match run.end() {
        Some(TestRunEnd::Passed) => Exit::Code(0),
        Some(TestRunEnd::Failed(Some(code))) => Exit::Code(*code),
        _ => Exit::Killed,
    }
}

/// Wait until `places` says that none goes before; meanwhile `waits` is told how many do, and
/// says whether to go on waiting. Whether the turn came.
async fn wait_for_turn(places: Receiver<usize>, waits: impl Fn(usize) -> bool) -> bool {
    while let Ok(before) = places.recv().await {
        if before == 0 {
            return true;
        }
        if !waits(before) {
            return false;
        }
    }
    false
}

/// Run `id` of `workspace` from its turn to its end; `places` says how many go before it.
async fn carry_out(workspace: WeakModel<Workspace>, id: TestRunId, places: Receiver<usize>) {
    if !wait_for_turn(places, |before| workspace.update(|workspace| workspace.test_run_waits(id, before)).is_ok()).await {
        return;
    }
    let Ok(Some(Started { heard, mut reader })) = workspace.update(|workspace| workspace.start_test_run(id)) else {
        return;
    };
    while let Ok(first) = heard.recv().await {
        let mut batch = vec![first];
        while let Ok(more) = heard.try_recv() {
            batch.push(more);
        }
        let taken = workspace.update(|workspace| {
            let mut output = String::new();
            let mut end = None;
            for heard in batch {
                match heard {
                    Heard::Line(line) => {
                        let readings = reader.as_mut().map(|reader| reader.read(&plain_text(&line))).unwrap_or_default();
                        let shown = reader.as_ref().map_or_else(|| format!("{line}\n"), |reader| reader.shown(&line));
                        if let Some(run) = workspace.test_runs.run_mut(id) {
                            run.heard(&plain_text(&shown), readings);
                        }
                        output.push_str(&shown);
                    }
                    Heard::Ended(exit) => end = Some(exit),
                }
            }
            workspace.feed_test_output(id, &output);
            if let Some(exit) = end {
                let readings = reader.as_mut().map(|reader| reader.end()).unwrap_or_default();
                if let Some(run) = workspace.test_runs.run_mut(id) {
                    run.heard("", readings);
                }
                workspace.test_run_exited(id, exit);
            }
            workspace.show_ended_tests(id);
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

    use super::{TestRunEnd, TestRunState, TestsAgain};
    use crate::events::{FrontendId, TestRunId};
    use crate::plugin::TestOutcome;
    use crate::terminal::{Exit, TerminalKind};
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
        wait(&workspace, |w| w.test_run_summaries()[1].before == 1);
        assert!(workspace.read().work().describe().contains(&"The tests: echo ok begun; sleep 60".to_string()));

        workspace.update(|w| w.stop_test_run(first)).unwrap();
        assert_eq!(state(&workspace.read(), first), TestRunState::Ended(TestRunEnd::Stopped));
        wait(&workspace, |w| w.test_run(second).unwrap().end().is_some());
        assert_eq!(state(&workspace.read(), second), TestRunState::Ended(TestRunEnd::Passed));
        assert!(workspace.update(|w| w.stop_test_run(second)).is_err());
    }

    #[test]
    fn a_run_prints_in_a_tab_of_its_own_and_closing_that_stops_it() {
        let dir = scratch_dir("test-run-output");
        let workspace = opened(&dir);
        let output = |w: &Workspace| -> Vec<_> { w.terminals().iter().filter(|tab| tab.kind == TerminalKind::Tests).map(|tab| (tab.id(), tab.exit())).collect() };
        let ended = workspace.update(|w| w.run_tests(Some("echo ok first; exit 3")).unwrap());
        wait(&workspace, |w| w.test_run(ended).unwrap().end().is_some());
        let first = output(&workspace.read());
        assert_eq!(first.iter().map(|(_, exit)| *exit).collect::<Vec<_>>(), [Some(Exit::Code(3))]);

        let id = workspace.update(|w| w.run_tests(Some("echo ok second; sleep 60")).unwrap());
        wait(&workspace, |w| w.test_run(id).unwrap().counts().passed == 1);
        let second = output(&workspace.read());
        assert!(second.len() == 1 && second[0].0 != first[0].0, "the next run's output takes the place of the last one's");
        workspace.update(|w| w.close_terminal_tab(second[0].0));
        assert_eq!(state(&workspace.read(), id), TestRunState::Ended(TestRunEnd::Stopped));
    }

    #[test]
    fn a_test_opens_in_one_tab_and_the_tests_are_told_from_where_they_were_left() {
        let dir = scratch_dir("test-run-details");
        let workspace = opened(&dir);
        let id = workspace.update(|w| w.run_tests(Some("echo ok first; echo bad second")).unwrap());
        wait(&workspace, |w| w.test_run(id).unwrap().end().is_some());
        let rows = workspace.read().tests_since(id, 1).unwrap();
        assert_eq!(rows.iter().map(|row| (row.test.name.as_str(), row.outcome)).collect::<Vec<_>>(), [("second", TestOutcome::Failed)]);
        for _ in 0..2 {
            workspace.update(|w| w.open_test(Some(id), &rows[0].test)).unwrap();
        }
        let shown = || {
            let workspace = workspace.read();
            workspace.docs.iter().filter_map(|doc| doc.test()?.ending.clone()).map(|ending| (ending.run, ending.outcome)).collect::<Vec<_>>()
        };
        assert_eq!(shown(), [(id, TestOutcome::Failed)]);
        let fixed = workspace.update(|w| w.run_tests(Some("echo ok second")).unwrap());
        wait(&workspace, |w| w.test_run(fixed).unwrap().end().is_some());
        assert_eq!(shown(), [(fixed, TestOutcome::Passed)], "the tab follows its test");
        let read = workspace.read();
        assert_eq!(read.command_to_test_again(id, &TestsAgain::All).unwrap(), "echo ok first; echo bad second");
        assert!(read.command_to_test_again(id, &TestsAgain::Failed).is_err(), "the project cannot run only some of the tests");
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
