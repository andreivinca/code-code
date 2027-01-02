//! Finding the project's tests before they run, the way its plugin does. A search that builds
//! or installs takes its turn among the machine's test runs, and keeps its output as they do.

use std::time::{Instant, SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};

use super::output::{CommandOutput, TestOutput};
use super::plain::plain_text;
use super::process::{Heard, TestProcess};
use super::report::TestRun;
use super::told::{Scope, ToldTests};
use super::{Workspace, wait_for_turn};
use crate::events::TestRunId;
use crate::plugin::{TestGroup, TestListReader, TestName, TestSearchBy, TestSearchNeeds};
use crate::runtime::{self, Task, WeakModel};
use crate::terminal::Exit;
use crate::test_queue::Turn;

/// How many of the last lines a search printed that are not empty say why it failed.
const REASON_LINES: usize = 40;

/// What a search that was stopped says in place of a reason.
const STOPPED: &str = "It was stopped.";

/// The tests found in the project, and the search for them that goes on.
#[derive(Default)]
pub(super) struct TestFinder {
    found: Option<FoundTests>,
    /// What the runs told of the tests that no search names.
    told: ToldTests,
    /// Why the last search did not find them all.
    failure: Option<String>,
    under_way: Option<Search>,
    /// What the command of the last search printed.
    output: Option<SearchOutput>,
}

/// What the command of a search printed.
struct SearchOutput {
    id: TestRunId,
    command: String,
    printed: CommandOutput,
}

/// What a search found.
struct FoundTests {
    by_search: Vec<TestGroup>,
    /// Those, with the tests that only runs told of.
    groups: Vec<TestGroup>,
    at_ms: i64,
}

/// A search that waits or goes on. Dropping it ends its process and its turn.
struct Search {
    /// What its output is known by, as a run's is.
    id: TestRunId,
    /// How many runs of the machine go before it.
    before: usize,
    /// When its command started.
    started: Option<Instant>,
    process: Option<TestProcess>,
    _turn: Option<Turn>,
    _task: Task<()>,
}

/// How far a command is that told of no test yet, most often because it builds first.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct CommandProgress {
    /// How long it has run, in milliseconds.
    pub ran_ms: u64,
    /// The last line it printed; empty before there is one.
    pub last_line: String,
}

/// Where a search is.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum TestSearchStage {
    /// This many runs of the machine go before it.
    Waiting(usize),
    Searching(CommandProgress),
}

/// The tests found, as lists head them.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct FoundSummary {
    /// When they were found, in milliseconds since the Unix epoch: another time is another list.
    pub at_ms: i64,
    /// How many tests have a name, and how many groups they and the others are in.
    pub tests: usize,
    pub groups: usize,
    /// Whether some of the groups have tests that only running them tells.
    #[serde(default)]
    pub lacks_tests: bool,
    /// Whether the project's command can run one of the tests, or one of the groups, alone.
    pub runs_single_tests: bool,
    pub runs_groups: bool,
}

/// What is known of the project's tests before they run.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct TestSearchStatus {
    pub needs: TestSearchNeeds,
    /// The search that goes on, if any.
    pub stage: Option<TestSearchStage>,
    /// Why the last search did not find them all.
    pub failure: Option<String>,
    pub found: Option<FoundSummary>,
    /// What the output of the last search is known by, when it has one.
    pub output: Option<TestRunId>,
}

impl TestFinder {
    /// End the search that goes on.
    pub(super) fn stop(&mut self) {
        if self.under_way.take().is_some() {
            self.failure = Some(STOPPED.to_string());
        }
    }

    /// The search `id`, while it goes on.
    fn search(&mut self, id: TestRunId) -> Option<&mut Search> {
        self.under_way.as_mut().filter(|search| search.id == id)
    }

    /// Where the search is that goes on, if any.
    fn stage(&self) -> Option<TestSearchStage> {
        let search = self.under_way.as_ref()?;
        Some(match search.started {
            None => TestSearchStage::Waiting(search.before),
            Some(started) => TestSearchStage::Searching(CommandProgress {
                ran_ms: started.elapsed().as_millis() as u64,
                last_line: self.output.as_ref().map(|output| output.printed.last_line().to_string()).unwrap_or_default(),
            }),
        })
    }

    /// The output of search `id`, while it is kept.
    fn output_mut(&mut self, id: TestRunId) -> Option<&mut SearchOutput> {
        self.output.as_mut().filter(|output| output.id == id)
    }

    /// The output of search `id` as a tab shows it, while it is kept, and the text of it.
    pub(super) fn output_of(&self, id: TestRunId) -> Option<(TestOutput, &CommandOutput)> {
        let output = self.output.as_ref().filter(|output| output.id == id)?;
        Some((TestOutput { id, command: output.command.clone(), printed: output.printed.printed() }, &output.printed))
    }

    /// The last search found `groups`.
    fn keep_found(&mut self, groups: Vec<TestGroup>) {
        self.found = Some(FoundTests { groups: self.told.with(&groups), by_search: groups, at_ms: now_ms() });
    }

    /// Learn from `run`, which ended, the tests that no search names.
    fn learn(&mut self, run: &TestRun) {
        let Some(found) = self.found.as_mut().filter(|found| found.by_search.iter().any(|group| group.tests.is_empty())) else {
            return;
        };
        self.told.learn(&run.scope_told(), &found.by_search, run.cases().iter().map(|case| &case.test));
        let groups = self.told.with(&found.by_search);
        if groups != found.groups {
            // Those who show the list know another one by its time.
            (found.groups, found.at_ms) = (groups, now_ms().max(found.at_ms + 1));
        }
    }

    /// Whether the search `id` goes on.
    fn goes_on(&self, id: TestRunId) -> bool {
        self.under_way.as_ref().is_some_and(|search| search.id == id)
    }
}

/// The time now, in milliseconds since the Unix epoch.
fn now_ms() -> i64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |now| now.as_millis() as i64)
}

impl SearchOutput {
    /// Why the command failed, as its last lines say.
    fn reason(&self) -> String {
        let mut last: Vec<&str> = self.printed.text().lines().rev().filter(|line| !line.trim().is_empty()).take(REASON_LINES).map(str::trim_end).collect();
        last.reverse();
        last.join("\n")
    }
}

impl Workspace {
    /// The tests the last search found, and those that the runs told of in the files it names no
    /// tests of; none before the first.
    pub fn found_tests(&self) -> &[TestGroup] {
        self.test_runs.finder.found.as_ref().map(|found| found.groups.as_slice()).unwrap_or_default()
    }

    /// What is known of the project's tests before they run; `None` when its plugin finds
    /// them only by running them.
    pub fn test_search_status(&self) -> Option<TestSearchStatus> {
        let needs = self.project.as_ref()?.model().test_search()?.needs;
        let finder = &self.test_runs.finder;
        Some(TestSearchStatus {
            needs,
            stage: finder.stage(),
            failure: finder.failure.clone(),
            found: finder.found.as_ref().map(|found| self.summary_of(found)),
            output: finder.output.as_ref().filter(|output| output.printed.printed() > 0).map(|output| output.id),
        })
    }

    fn summary_of(&self, found: &FoundTests) -> FoundSummary {
        let named = found.groups.iter().find_map(|group| Some((group.name.as_str(), group.tests.first()?.as_str())));
        let runs = |group: Option<&str>, test: Option<&str>| self.command_to_test(None, group, test).is_ok();
        FoundSummary {
            at_ms: found.at_ms,
            tests: found.groups.iter().map(|group| group.tests.len()).sum(),
            groups: found.groups.len(),
            lacks_tests: found.groups.iter().any(|group| group.tests.is_empty()),
            runs_single_tests: named.is_some_and(|(group, test)| runs(Some(group), Some(test))),
            runs_groups: found.groups.first().is_some_and(|group| runs(Some(&group.name), None)),
        }
    }

    /// The command that runs, of the tests `command` does (the one chosen for the project when
    /// `None`), only those of `group`, or only `test`: in `group`, or wherever it was found.
    pub fn command_to_test(&self, command: Option<&str>, group: Option<&str>, test: Option<&str>) -> anyhow::Result<String> {
        let command = self.test_command_or_chosen(command)?;
        let model = self.project.as_ref().ok_or_else(|| anyhow::anyhow!("There is no project to test here"))?.model();
        let found = self.found_tests();
        let only = match (group, test) {
            (None, None) => return Ok(command),
            (Some(group), None) => {
                let group = found.iter().find(|found| found.name == group).ok_or_else(|| anyhow::anyhow!("No tests were found in {group}"))?;
                model.command_for_group(&command, group)
            }
            (group, Some(test)) => {
                let holds = |found: &&TestGroup| found.tests.iter().any(|name| name == test);
                let group = group.or_else(|| found.iter().find(holds).map(|found| found.name.as_str())).ok_or_else(|| anyhow::anyhow!("No test {test} was found"))?;
                model.command_for_tests(&command, &[TestName { group: group.to_string(), name: test.to_string() }])
            }
        };
        only.ok_or_else(|| anyhow::anyhow!("code-code cannot run only some of the tests of `{command}`"))
    }

    /// Which of the project's tests `command` runs.
    pub(super) fn scope_of(&self, command: &str) -> Scope {
        if self.test_commands().iter().any(|all| all == command) {
            return Scope::All;
        }
        let runs_only = |group: &&TestGroup| self.command_to_test(None, Some(&group.name), None).is_ok_and(|only| only == command);
        let unnamed = self.found_tests().iter().filter(|group| group.tests.is_empty());
        unnamed.into_iter().find(runs_only).map_or(Scope::Some, |group| Scope::Group(group.name.clone()))
    }

    /// Run `id` ended: learn from it the tests that no search names.
    pub(super) fn learn_tests_of(&mut self, id: TestRunId) {
        if let Some(run) = self.test_runs.runs.iter().find(|run| run.id() == id) {
            self.test_runs.finder.learn(run);
        }
    }

    /// Find the project's tests, unless a search for them goes on. One that builds saves the
    /// documents first, as building does.
    pub fn find_tests(&mut self) -> anyhow::Result<()> {
        if self.test_runs.finder.under_way.is_some() {
            return Ok(());
        }
        let project = self.project.as_ref().ok_or_else(|| anyhow::anyhow!("There is no project to test here"))?;
        let search = project.model().test_search().ok_or_else(|| anyhow::anyhow!("code-code finds the tests of {} only by running them", project.name()))?;
        let dir = project.dir().to_path_buf();
        let takes_turns = search.needs != TestSearchNeeds::Nothing;
        if takes_turns {
            self.save_before_running()?;
        }
        let id = TestRunId::next();
        let (turn, places) = takes_turns.then(|| self.test_runs.queue.enter(&dir)).unzip();
        let this = self.this.clone();
        let task = runtime::spawn(async move {
            if let Some(places) = places
                && !wait_for_turn(places, |before| this.update(|workspace| workspace.test_search_waits(id, before)).is_ok()).await
            {
                return;
            }
            match search.by {
                TestSearchBy::Look(look) => {
                    let _ = this.update(|workspace| workspace.start_looking(id));
                    let groups = runtime::background(look).await;
                    let _ = this.update(|workspace| workspace.test_search_ended(id, groups, None));
                }
                TestSearchBy::Command { line, reader } => run_search(this, id, line, reader).await,
            }
        });
        let search = Search { id, before: 0, started: None, process: None, _turn: turn, _task: task };
        self.test_runs.finder.under_way = Some(search);
        self.test_runs.finder.output = None;
        self.changed();
        Ok(())
    }

    /// Stop the search for the project's tests, if one goes on.
    pub fn stop_finding_tests(&mut self) {
        if self.test_runs.finder.under_way.is_some() {
            self.test_runs.finder.stop();
            self.changed();
        }
    }

    /// `before` runs go before search `id`.
    fn test_search_waits(&mut self, id: TestRunId, before: usize) {
        if let Some(search) = self.test_runs.finder.search(id) {
            search.before = before;
            self.changed();
        }
    }

    fn start_looking(&mut self, id: TestRunId) {
        if let Some(search) = self.test_runs.finder.search(id) {
            search.started = Some(Instant::now());
            self.changed();
        }
    }

    /// Start the command `line` of search `id`.
    fn start_search_command(&mut self, id: TestRunId, line: &str) -> anyhow::Result<smol::channel::Receiver<Heard>> {
        self.test_runs.finder.output = Some(SearchOutput { id, command: line.to_string(), printed: CommandOutput::default() });
        let project = self.project.as_ref().ok_or_else(|| anyhow::anyhow!("The project was closed"))?;
        let (process, heard) = TestProcess::start(line, project.dir(), &project.model().tool_dirs(), project.model().test_env())?;
        if let Some(search) = self.test_runs.finder.search(id) {
            search.process = Some(process);
        }
        self.start_looking(id);
        Ok(heard)
    }

    /// Search `id` ended by itself, having found `groups`; `failure` says why not all of them.
    fn test_search_ended(&mut self, id: TestRunId, groups: Vec<TestGroup>, failure: Option<String>) {
        if !self.test_runs.finder.goes_on(id) {
            return;
        }
        let finder = &mut self.test_runs.finder;
        finder.under_way = None;
        if failure.is_none() || !groups.is_empty() {
            let is_first = finder.found.is_none();
            finder.keep_found(groups);
            if is_first {
                self.test_runs.runs.iter().filter(|run| run.end().is_some()).for_each(|run| finder.learn(run));
            }
        }
        if let Some(failure) = &failure
            && let Some(output) = finder.output_mut(id)
            && output.printed.printed() == 0
        {
            output.printed.push(&format!("{failure}\n"));
        }
        finder.failure = failure;
        self.show_printed(id);
        self.changed();
    }

    /// The command of search `id` printed `lines`.
    fn test_search_printed(&mut self, id: TestRunId, lines: &[String]) {
        if let Some(output) = self.test_runs.finder.output_mut(id) {
            lines.iter().for_each(|line| output.printed.push(&format!("{line}\n")));
        }
        self.show_printed(id);
        self.changed();
    }
}

/// Run the command `line` of search `id` of `workspace` to its end, for `reader`.
async fn run_search(workspace: WeakModel<Workspace>, id: TestRunId, line: String, mut reader: Box<dyn TestListReader>) {
    let heard = match workspace.update(|workspace| workspace.start_search_command(id, &line)) {
        Ok(Ok(heard)) => heard,
        Ok(Err(error)) => {
            let _ = workspace.update(|workspace| workspace.test_search_ended(id, Vec::new(), Some(format!("{error:#}"))));
            return;
        }
        Err(_) => return,
    };
    let mut exit = None;
    while let Ok(first) = heard.recv().await {
        let mut lines = Vec::new();
        for heard in std::iter::once(first).chain(std::iter::from_fn(|| heard.try_recv().ok())) {
            match heard {
                Heard::Line(line) => lines.push(plain_text(&line).into_owned()),
                Heard::Ended(end) => exit = Some(end),
            }
        }
        lines.iter().for_each(|line| reader.read(line));
        if workspace.update(|workspace| workspace.test_search_printed(id, &lines)).is_err() {
            return;
        }
    }
    let _ = workspace.update(|workspace| {
        let exit = exit.unwrap_or(Exit::Killed);
        let Some(search) = workspace.test_runs.finder.search(id) else {
            return;
        };
        if let Some(process) = search.process.take() {
            process.ended();
        }
        let printed = workspace.test_runs.finder.output_mut(id).map(|output| output.reason()).unwrap_or_default();
        let failure = (exit != Exit::Code(0)).then(|| format!("`{line}` failed.\n\n{printed}").trim_end().to_string());
        workspace.test_search_ended(id, reader.found(), failure);
    });
}

#[cfg(all(test, unix))]
mod tests {
    use std::time::Duration;

    use super::TestSearchStage;
    use crate::plugin::{TestGroup, TestSearchNeeds};
    use crate::project::Project;
    use crate::runtime::{self, Model};
    use crate::workspace::Workspace;
    use crate::workspace::test_support::{SampleProject, scratch_dir, workspace};

    /// A workspace whose project lists its tests with `command`.
    fn listing(name: &str, command: &str, needs: TestSearchNeeds) -> Model<Workspace> {
        let workspace = workspace();
        let sample = SampleProject::new(&scratch_dir(name), None).listing_tests(command, needs);
        workspace.update(|w| w.load_project(Project::new("sample", Box::new(sample))));
        workspace
    }

    fn until(workspace: &Model<Workspace>, ready: impl Fn(&Workspace) -> bool) {
        runtime::block_on(async {
            for _ in 0..2000 {
                if ready(&workspace.read()) {
                    return;
                }
                runtime::sleep(Duration::from_millis(5)).await;
            }
            panic!("{:?}", workspace.read().test_search_status());
        });
    }

    fn is_over(workspace: &Workspace) -> bool {
        workspace.test_search_status().is_some_and(|status| status.stage.is_none())
    }

    #[test]
    fn a_search_keeps_what_it_found_when_the_next_one_fails() {
        let dir_says = "test -e broken && { echo unbuildable; exit 1; }; echo cart adds; echo cart removes; echo order ships";
        let workspace = listing("find-tests", dir_says, TestSearchNeeds::Build);
        assert!(workspace.read().found_tests().is_empty());
        workspace.update(|w| w.find_tests()).unwrap();
        until(&workspace, is_over);
        let found = [("cart", vec!["adds", "removes"]), ("order", vec!["ships"])];
        let found = found.map(|(name, tests)| TestGroup { name: name.into(), tests: tests.into_iter().map(str::to_string).collect() });
        assert_eq!(workspace.read().found_tests(), found);
        let status = workspace.read().test_search_status().unwrap();
        assert_eq!((status.failure, status.found.map(|found| (found.tests, found.groups))), (None, Some((3, 2))));

        let dir = workspace.read().base_dir();
        std::fs::write(dir.join("broken"), "").unwrap();
        workspace.update(|w| w.find_tests()).unwrap();
        until(&workspace, is_over);
        let failure = workspace.read().test_search_status().unwrap().failure.unwrap();
        assert!(failure.ends_with("failed.\n\nunbuildable"), "{failure}");
        let output = workspace.read().test_search_status().unwrap().output.expect("what it printed is kept");
        assert_eq!(workspace.read().test_output_part(output, 0).unwrap().text, "unbuildable\n");
        assert_eq!(workspace.read().found_tests(), found);
    }

    #[test]
    fn a_search_that_builds_waits_for_the_run_before_it_and_one_that_only_looks_does_not() {
        let builds = listing("find-tests-queue", "echo cart adds", TestSearchNeeds::Build);
        let run = builds.update(|w| {
            let run = w.run_tests(Some("sleep 60")).unwrap();
            w.find_tests().unwrap();
            run
        });
        until(&builds, |w| w.test_search_status().unwrap().stage == Some(TestSearchStage::Waiting(1)));
        builds.update(|w| w.stop_test_run(run)).unwrap();
        until(&builds, is_over);
        assert_eq!(builds.read().found_tests().len(), 1);

        let looks = listing("find-tests-look", "echo cart adds", TestSearchNeeds::Nothing);
        looks.update(|w| {
            w.run_tests(Some("sleep 60")).unwrap();
            w.find_tests().unwrap();
        });
        until(&looks, is_over);
        assert_eq!(looks.read().found_tests().len(), 1);
    }

    #[test]
    fn a_search_is_stopped_with_its_command_and_says_so() {
        let workspace = listing("find-tests-stop", "echo compiling; sleep 60", TestSearchNeeds::Build);
        workspace.update(|w| w.find_tests()).unwrap();
        until(&workspace, |w| matches!(w.test_search_status().unwrap().stage, Some(TestSearchStage::Searching(progress)) if progress.last_line == "compiling"));
        workspace.update(Workspace::stop_finding_tests);
        let status = workspace.read().test_search_status().unwrap();
        assert_eq!((status.stage, status.failure.as_deref(), status.found), (None, Some("It was stopped."), None));
    }

    #[test]
    fn the_tests_of_a_file_that_only_runs_tell_stay_in_the_list() {
        let ran = |name: &str, tests: &[&str]| vec![TestGroup { name: name.into(), tests: tests.iter().map(|test| test.to_string()).collect() }];
        let run = |workspace: &Model<Workspace>, command: Option<&str>| {
            let id = workspace.update(|w| w.run_tests(command)).unwrap();
            until(workspace, |w| w.test_run(id).unwrap().end().is_some());
        };
        let workspace = listing("told-tests", "echo cart.js:", TestSearchNeeds::Nothing);
        run(&workspace, None);
        workspace.update(|w| w.find_tests()).unwrap();
        until(&workspace, is_over);
        assert_eq!(workspace.read().found_tests(), ran("sample", &["usual"]), "a run before the search told them");

        assert!(!workspace.read().test_search_status().unwrap().found.unwrap().lacks_tests);

        let found_at = || workspace.read().test_search_status().unwrap().found.unwrap().at_ms;
        let before = found_at();
        run(&workspace, Some("echo ok adds"));
        assert_eq!(workspace.read().found_tests(), ran("sample", &["usual", "adds"]));
        assert!(found_at() > before, "it is another list");
        workspace.update(|w| w.find_tests()).unwrap();
        until(&workspace, is_over);
        assert_eq!(workspace.read().found_tests(), ran("sample", &["usual", "adds"]), "finding them again loses none");
        run(&workspace, None);
        assert_eq!(workspace.read().found_tests(), ran("sample", &["usual"]), "a run of all tells which there are");
    }

    #[test]
    fn a_group_or_a_test_found_runs_without_the_others() {
        let workspace = listing("find-tests-run", "echo cart adds; echo order ships", TestSearchNeeds::Nothing);
        workspace.update(|w| w.find_tests()).unwrap();
        until(&workspace, is_over);
        let read = workspace.read();
        assert_eq!(read.command_to_test(None, Some("cart"), None).unwrap(), "echo ok usual; echo ok adds");
        assert_eq!(read.command_to_test(Some("true"), None, Some("ships")).unwrap(), "true; echo ok ships");
        assert_eq!(read.command_to_test(Some("true"), None, None).unwrap(), "true");
        assert!(read.command_to_test(None, Some("returns"), None).is_err() && read.command_to_test(None, None, Some("returns")).is_err());
    }
}
