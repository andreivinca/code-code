//! The test runs of a workspace: a command run in its project's folder, which waits for
//! its turn in the machine's queue, and the tests read from what it prints. A run ends
//! with its workspace. One on a test machine ([`there`]) is the same here, but for where its
//! lines come from.

mod output;
mod plain;
mod process;
mod report;
mod search;
mod there;
mod told;

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use smol::channel::{Receiver, Sender};

pub use output::{TestOutput, TestOutputChange, TestOutputPart, TestOutputRead};
pub use report::{TestCase, TestCounts, TestEnding, TestReport, TestRow, TestRun, TestRunEnd, TestRunState, TestRunSummary};
pub use search::{CommandProgress, FoundSummary, TestSearchStage, TestSearchStatus};
pub use there::TestMachine;

use super::{Content, Document, Session, Workspace};
use crate::events::TestRunId;
use crate::plugin::remote::TestsHeard;
use crate::plugin::{TestName, TestReader};
use crate::runtime::{self, Task, WeakModel};
use crate::state::AddedTestCommands;
use crate::terminal::Exit;
use crate::test_queue::{TestQueue, Turn};
use output::CommandOutput;
use plain::plain_text;
use process::{Heard, TestProcess};
use search::TestFinder;

/// How many runs that ended are kept.
const ENDED_KEPT: usize = 20;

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
    /// Those `command` runs, the one chosen for the project when `None`: all of them, or only those of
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
    /// The top folder of the copy each test machine keeps of the project's files, by its name.
    copies: BTreeMap<String, String>,
}

/// A run that waits or runs. Dropping it ends its process and its turn.
struct ActiveRun {
    id: TestRunId,
    process: Option<TestProcess>,
    /// Where another machine hears of it, when it runs for one.
    heard: Option<Sender<TestsHeard>>,
    /// Its turn here; `None` for one on a test machine, which takes it there.
    _turn: Option<Turn>,
    _task: Task<()>,
}

/// What of a run is for the machine that sent the project's files.
pub(crate) struct ForAnother {
    /// Makes the files here as they were sent, off the engine's thread, once the run's turn came.
    pub copy: Box<dyn FnOnce() -> anyhow::Result<()> + Send>,
    /// The top folder of the files, which one run at a time uses.
    pub root: PathBuf,
    /// Where that machine hears of the run; it is stopped once nobody hears it there.
    pub heard: Sender<TestsHeard>,
}

impl TestRuns {
    pub(super) fn new(queue: TestQueue) -> Self {
        Self { queue, runs: Vec::new(), active: Vec::new(), finder: TestFinder::default(), copies: BTreeMap::new() }
    }

    fn run_mut(&mut self, id: TestRunId) -> Option<&mut TestRun> {
        self.runs.iter_mut().find(|run| run.id() == id)
    }

    fn active_mut(&mut self, id: TestRunId) -> Option<&mut ActiveRun> {
        self.active.iter_mut().find(|active| active.id == id)
    }

    /// Whether the test machine `machine` keeps a copy that no run uses.
    fn leave_copy_on(&self, machine: &str) -> bool {
        self.copies.contains_key(machine) && !self.runs.iter().any(|run| run.machine() == Some(machine) && run.end().is_none())
    }

    /// Tell the machine that asked for run `id` what it is to hear of it, if another one did.
    fn tell(&self, id: TestRunId, news: impl FnOnce() -> TestsHeard) {
        if let Some(heard) = self.active.iter().find(|active| active.id == id).and_then(|active| active.heard.as_ref()) {
            let _ = heard.try_send(news());
        }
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
        for active in std::mem::take(&mut self.active) {
            if let Some(heard) = &active.heard {
                let _ = heard.try_send(TestsHeard::Ended(TestRunEnd::Stopped));
            }
        }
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

    /// The test machine the project's tests run on, by its name from this one; `None` for this
    /// one. All the project's workspaces run theirs there.
    pub fn test_machine(&self) -> Option<String> {
        self.state.borrow().project(self.path_tested()?)?.test_machine.clone()
    }

    /// The commands that run the project's tests, as its plugin knows them, the usual one first.
    pub fn test_commands(&self) -> Vec<String> {
        self.project.as_ref().map(|project| project.model().test_commands()).unwrap_or_default()
    }

    /// The commands the user added to those, and the one that runs unless a run names another.
    /// All the project's workspaces have the same.
    pub fn added_test_commands(&self) -> AddedTestCommands {
        let state = self.state.borrow();
        self.path_tested().and_then(|path| state.project(path)).map(|project| project.test_commands.clone()).unwrap_or_default()
    }

    /// The command that runs the project's tests unless a run names another, if one is known.
    pub fn test_command(&self) -> Option<String> {
        self.added_test_commands().chosen.or_else(|| self.test_commands().into_iter().next())
    }

    /// The path the choices about the project's tests are kept under, for all its workspaces.
    fn path_tested(&self) -> Option<&Path> {
        let own = self.project.as_ref()?.path();
        Some(match &self.session {
            Session::Checkout { of } => of,
            Session::Project | Session::Instance { .. } | Session::TestCopy => own,
        })
    }

    /// The test runs asked for here, the oldest first, as lists show them.
    pub fn test_run_summaries(&self) -> Vec<TestRunSummary> {
        let leaves_copy = |run: &TestRun| run.machine().is_some_and(|machine| self.test_runs.leave_copy_on(machine));
        self.test_runs.runs.iter().map(|run| run.summary(self.runs_single_tests(run), leaves_copy(run))).collect()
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

    /// The details of `test`: as it ended in run `id`, or, when `None`, as it ended last, if it
    /// ran.
    pub fn test_report(&self, id: Option<TestRunId>, test: &TestName) -> anyhow::Result<TestReport> {
        match id {
            Some(id) => self.ended_test_report(id, test),
            None => self.found_test_report(test),
        }
    }

    /// Show the details of `test`, as [`Self::test_report`] has them, in its tab. The tab then
    /// shows how the test ends in the runs to come.
    pub fn open_test(&mut self, id: Option<TestRunId>, test: &TestName) -> anyhow::Result<()> {
        let report = self.test_report(id, test)?;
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

    /// The output of run or search `id` as a tab shows it, and the text that is kept of it.
    fn printed_by(&self, id: TestRunId) -> anyhow::Result<(TestOutput, &CommandOutput)> {
        let of_run = self.test_run(id).map(|run| (run.shown_output(), run.printed()));
        of_run.or_else(|| self.test_runs.finder.output_of(id)).ok_or_else(|| anyhow::anyhow!("That output is kept no more"))
    }

    /// The output of run or search `id`, from the byte numbered `from` on, as much as goes at once.
    pub fn test_output_part(&self, id: TestRunId, from: usize) -> anyhow::Result<TestOutputPart> {
        Ok(self.printed_by(id)?.1.part(from))
    }

    /// Show what the command of run or search `id` printed, and goes on printing, in the tab
    /// for that. The tab then shows the output of the runs to come.
    pub fn open_test_output(&mut self, id: TestRunId) -> anyhow::Result<()> {
        let (output, _) = self.printed_by(id)?;
        let ix = match self.docs.tabs.position(|doc| doc.test_output().is_some()) {
            Some(ix) => {
                *self.docs[ix].content_mut() = Content::TestOutput(output);
                ix
            }
            None => self.docs.tabs.push(Document::of_test_output(self.base_dir(), output)),
        };
        self.activate_document(ix, true);
        Ok(())
    }

    /// Have the tabs of the tests' output show that of run `id`, which starts.
    fn follow_output_of(&mut self, id: TestRunId) {
        self.show_output(id, |_| true);
    }

    /// The command of run or search `id` printed more: so do the tabs that show its output.
    fn show_printed(&mut self, id: TestRunId) {
        self.show_output(id, |shown| shown.id == id);
    }

    /// Show the output of run or search `id`, as it is now, in every frontend's tab whose output
    /// `is_replaced` says.
    fn show_output(&mut self, id: TestRunId, is_replaced: impl Fn(&TestOutput) -> bool) {
        let Ok((output, _)) = self.printed_by(id) else {
            return;
        };
        for doc in self.docs.iter_mut().filter(|doc| doc.test_output().is_some_and(&is_replaced)) {
            *doc.content_mut() = Content::TestOutput(output.clone());
        }
    }

    /// Run `command`, the one chosen for the project when `None`, in the project's folder
    /// once the machine's queue lets it. Documents are saved first, as building does.
    pub fn run_tests(&mut self, command: Option<&str>) -> anyhow::Result<TestRunId> {
        let run = self.new_test_run(command)?;
        let id = run.id();
        let (turn, places) = self.test_runs.queue.enter(run.dir());
        let task = runtime::spawn(carry_out(self.this.clone(), id, places, None));
        Ok(self.begin_test_run(run, ActiveRun { id, process: None, heard: None, _turn: Some(turn), _task: task }))
    }

    /// Run `command`, as it comes from another machine with the files it is for, in the
    /// project's folder, which is a copy of them: as `another` says, once the machine's queue
    /// lets it.
    pub(crate) fn run_sent_tests(&mut self, command: &str, another: ForAnother) -> anyhow::Result<TestRunId> {
        let run = self.new_test_run(Some(command))?;
        let id = run.id();
        let ForAnother { copy, root, heard } = another;
        let (turn, places) = self.test_runs.queue.enter(&root);
        let (this, hears) = (self.this.clone(), heard.clone());
        let task = runtime::spawn(async move {
            let unheard = async {
                hears.closed().await;
                let _ = this.update(|workspace| workspace.end_test_run(id, |run| run.finish(TestRunEnd::Stopped)));
            };
            smol::future::or(carry_out(this.clone(), id, places, Some(Copying { copy, root })), unheard).await;
        });
        Ok(self.begin_test_run(run, ActiveRun { id, process: None, heard: Some(heard), _turn: Some(turn), _task: task }))
    }

    /// A run of `command`, the one chosen for the project when `None`, to begin once what runs is
    /// what the editors show.
    fn new_test_run(&mut self, command: Option<&str>) -> anyhow::Result<TestRun> {
        let project = self.project.as_ref().filter(|project| project.model().has_terminals()).ok_or_else(|| anyhow::anyhow!("There is no project of files to test here"))?;
        let command = self.test_command_or_chosen(command)?;
        let dir = project.dir().to_path_buf();
        let scope = self.scope_of(&command);
        self.save_before_running()?;
        Ok(TestRun::new(command, dir).of(scope))
    }

    /// Keep `run`, which `active` carries out from now on; its id.
    fn begin_test_run(&mut self, run: TestRun, active: ActiveRun) -> TestRunId {
        let id = active.id;
        self.test_runs.active.push(active);
        self.test_runs.runs.push(run);
        self.changed();
        id
    }

    /// `command`, or the one chosen for the project.
    fn test_command_or_chosen(&self, command: Option<&str>) -> anyhow::Result<String> {
        match command.map(str::trim) {
            Some("") => anyhow::bail!("The command cannot be empty"),
            Some(command) => Ok(command.to_string()),
            None => self.test_command().ok_or_else(|| {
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
        let is_copy = self.test_runs.active_mut(id)?.heard.is_some();
        let model = self.project.as_ref()?.model();
        let run = self.test_runs.run_mut(id)?;
        let (reader, tools) = (model.test_reader(run.command()), model.tool_dirs());
        let command = match is_copy {
            true => model.test_command_on_a_copy(run.command()),
            false => run.command().to_string(),
        };
        run.start();
        let started = TestProcess::start(&command, run.dir(), &tools, model.test_env());
        let (process, heard) = match started {
            Ok(started) => started,
            Err(error) => {
                self.end_test_run(id, |run| run.finish(TestRunEnd::NotStarted(format!("{error:#}"))));
                return None;
            }
        };
        self.test_runs.active_mut(id)?.process = Some(process);
        self.follow_output_of(id);
        self.changed();
        Some(Started { heard, reader })
    }

    /// `before` others go before run `id`.
    fn test_run_waits(&mut self, id: TestRunId, before: usize) {
        if let Some(run) = self.test_runs.run_mut(id) {
            run.wait_for(before);
            self.test_runs.tell(id, || TestsHeard::Waits(before));
            self.changed();
        }
    }

    /// The command of run `id` printed `lines`, which `reader` finds its tests in.
    fn test_run_printed(&mut self, id: TestRunId, reader: &mut Option<Box<dyn TestReader>>, lines: Vec<String>) {
        for line in &lines {
            let readings = reader.as_mut().map(|reader| reader.read(&plain_text(line))).unwrap_or_default();
            let shown = reader.as_ref().map_or_else(|| format!("{line}\n"), |reader| reader.shown(line));
            if let Some(run) = self.test_runs.run_mut(id) {
                run.heard(&plain_text(&shown), readings);
            }
        }
        self.test_runs.tell(id, || TestsHeard::Printed(lines));
        self.show_printed(id);
        self.show_ended_tests(id);
        self.changed();
    }

    /// The command of run `id` printed all it had to: `reader` tells what it still knows.
    fn test_run_printed_all(&mut self, id: TestRunId, reader: &mut Option<Box<dyn TestReader>>) {
        let readings = reader.as_mut().map(|reader| reader.end()).unwrap_or_default();
        if let Some(run) = self.test_runs.run_mut(id) {
            run.heard("", readings);
        }
        self.show_ended_tests(id);
    }

    /// The command of run `id` ended by itself.
    fn test_run_exited(&mut self, id: TestRunId, exit: Exit) {
        if let Some(process) = self.test_runs.active_mut(id).and_then(|active| active.process.take()) {
            process.ended();
        }
        self.end_test_run(id, |run| run.exited(exit));
    }

    /// Run `id` ended, as `end` says: the next in the queue can go.
    fn end_test_run(&mut self, id: TestRunId, end: impl FnOnce(&mut TestRun)) {
        if let Some(run) = self.test_runs.run_mut(id) {
            end(run);
        }
        if let Some(end) = self.test_run(id).and_then(TestRun::end).cloned() {
            self.test_runs.tell(id, || TestsHeard::Ended(end));
        }
        self.test_runs.active.retain(|active| active.id != id);
        self.learn_tests_of(id);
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

/// What a run for another machine does first, once its turn came.
struct Copying {
    copy: Box<dyn FnOnce() -> anyhow::Result<()> + Send>,
    /// The top folder of the files it makes.
    root: PathBuf,
}

/// Run `id` of `workspace` from its turn to its end, after `copying` when it is for another
/// machine; `places` says how many go before it.
async fn carry_out(workspace: WeakModel<Workspace>, id: TestRunId, places: Receiver<usize>, copying: Option<Copying>) {
    if !wait_for_turn(places, |before| workspace.update(|workspace| workspace.test_run_waits(id, before)).is_ok()).await {
        return;
    }
    if let Some(Copying { copy, root }) = copying {
        let copied = runtime::background(copy).await;
        let _ = workspace.update(|workspace| match copied {
            Ok(()) => workspace.test_runs.tell(id, || TestsHeard::Started { root: root.to_string_lossy().into_owned() }),
            Err(error) => workspace.end_test_run(id, |run| run.finish(TestRunEnd::NotStarted(format!("{error:#}")))),
        });
    }
    let Ok(Some(Started { heard, mut reader })) = workspace.update(|workspace| workspace.start_test_run(id)) else {
        return;
    };
    while let Ok(first) = heard.recv().await {
        let (mut lines, mut end) = (Vec::new(), None);
        for heard in std::iter::once(first).chain(std::iter::from_fn(|| heard.try_recv().ok())) {
            match heard {
                Heard::Line(line) => lines.push(line),
                Heard::Ended(exit) => end = Some(exit),
            }
        }
        let taken = workspace.update(|workspace| {
            if !lines.is_empty() {
                workspace.test_run_printed(id, &mut reader, lines);
            }
            if let Some(exit) = end {
                workspace.test_run_printed_all(id, &mut reader);
                workspace.test_run_exited(id, exit);
            }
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

    use super::{TestOutput, TestRunEnd, TestRunState, TestsAgain};
    use crate::events::{FrontendId, TestRunId};
    use crate::plugin::TestOutcome;
    use crate::project::Project;
    use crate::runtime::{self, Model};
    use crate::workspace::{Unsaved, Workspace};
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
    fn what_a_run_prints_shows_in_one_tab_that_goes_on_to_the_next_run() {
        let dir = scratch_dir("test-run-output");
        let workspace = opened(&dir);
        let window = FrontendId::next();
        workspace.update(|w| w.attach_editors(window));
        let shown = || workspace.read().editor_snapshot(Some(window)).0.iter().filter_map(|doc| doc.test_output().cloned()).collect::<Vec<_>>();
        let ended = workspace.update(|w| w.run_tests(Some("echo ok first; exit 3")).unwrap());
        wait(&workspace, |w| w.test_run(ended).unwrap().end().is_some());
        assert!(shown().is_empty(), "a tab opens only when it is asked for");
        assert!(workspace.read().test_run_summaries()[0].has_output);
        for _ in 0..2 {
            workspace.update(|w| w.with_editors(Some(window), |w| w.open_test_output(ended))).unwrap();
        }
        assert_eq!(shown(), [TestOutput { id: ended, command: "echo ok first; exit 3".into(), printed: 9 }]);
        assert_eq!(workspace.read().test_output_part(ended, 3).unwrap().text, "first\n");

        let next = workspace.update(|w| w.run_tests(Some("echo ok second; sleep 60")).unwrap());
        wait(&workspace, |w| w.test_run(next).unwrap().counts().passed == 1);
        assert_eq!(shown().iter().map(|output| (output.id, output.printed)).collect::<Vec<_>>(), [(next, 10)]);
        let id = workspace.read().editor_snapshot(Some(window)).0[0].id();
        workspace.update(|w| w.with_editors(Some(window), |w| w.close_document(id, Unsaved::Keep, window))).unwrap();
        assert_eq!(state(&workspace.read(), next), TestRunState::Running, "closing its output leaves the run");
        assert!(workspace.update(|w| w.open_test_output(TestRunId::next())).is_err());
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
