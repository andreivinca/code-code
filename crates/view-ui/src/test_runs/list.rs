//! What a page that lists a project's tests has of them: what is known of them all, the run
//! shown, and its tests as far as the workspace told of them. Either all the tests found are
//! open, or those of that run.

use std::collections::HashSet;
use std::time::{Duration, Instant};

use code_code_chat::test_runs::ProjectTests;
use code_code_core::events::TestRunId;
use code_code_core::plugin::{TestGroup, TestName, TestSearchNeeds};
use code_code_core::workspace::{CommandProgress, TestRow, TestRunState, TestRunSummary, TestSearchStage};

use super::tree::{self, Branch, Row};

/// The tests of a project, as a page lists them.
#[derive(Default)]
pub struct TestList {
    known: ProjectTests,
    /// When that was last read, from which the time a command has run goes on.
    known_at: Option<Instant>,
    /// The tests found, and when the list they are of was made.
    found: Vec<TestGroup>,
    found_at: Option<i64>,
    /// Whether the page had the tests found by itself, which it does once.
    found_unasked: bool,
    /// Whether the user chose to see all the tests found, over those of a run.
    all_chosen: bool,
    /// The run the user chose to see; `None` for the one that goes on, or the last.
    chosen: Option<TestRunId>,
    /// The run shown, and its tests as far as the workspace told of them.
    shown: Option<TestRunId>,
    tests: Vec<TestRow>,
    /// The branches the user opened or closed.
    toggled: HashSet<Branch>,
    rows: Vec<Row>,
}

impl TestList {
    pub fn known(&self) -> &ProjectTests {
        &self.known
    }

    /// The project's tests are `known` so now; whether that is new.
    pub fn know(&mut self, known: ProjectTests) -> bool {
        if known == self.known {
            return false;
        }
        self.known = known;
        self.known_at = Some(Instant::now());
        self.show_current();
        true
    }

    pub fn rows(&self) -> &[Row] {
        &self.rows
    }

    /// The test numbered `ix` of those of the run shown that ended.
    pub fn test(&self, ix: usize) -> &TestRow {
        &self.tests[ix]
    }

    /// Whether a test of the run shown is known.
    pub fn has_ended_tests(&self) -> bool {
        !self.tests.is_empty()
    }

    /// The test `test` of the group `group` of those found.
    pub fn found_test(&self, group: usize, test: usize) -> TestName {
        let group = &self.found[group];
        TestName { group: group.name.clone(), name: group.tests[test].clone() }
    }

    pub fn run_shown(&self) -> Option<&TestRunSummary> {
        self.known.runs.iter().find(|run| Some(run.id) == self.shown)
    }

    /// The first of the runs that wait or run, if any does.
    pub fn run_under_way(&self) -> Option<&TestRunSummary> {
        self.known.runs.iter().find(|run| !run.state.has_ended())
    }

    pub fn is_shown(&self, run: &TestRunSummary) -> bool {
        Some(run.id) == self.shown
    }

    /// Whether all the tests found are open, rather than those of the run shown.
    pub fn all_are_open(&self) -> bool {
        self.known.found().is_some() && (self.all_chosen || self.shown.is_none())
    }

    /// Open all the tests found, once there are some, or close them over those of the run shown.
    pub fn open_all(&mut self, open: bool) {
        self.all_chosen = open;
        self.rebuild_rows();
    }

    /// The runs to choose among: those that wait or run besides the one shown, then all those
    /// that ended, the latest first, so that each keeps its place when another is chosen. None
    /// that ended while the one shown is the only one.
    pub fn runs_to_choose(&self) -> (Vec<&TestRunSummary>, Vec<&TestRunSummary>) {
        let (mut ended, mut going_on): (Vec<_>, Vec<_>) = self.known.runs.iter().partition(|run| run.state.has_ended());
        going_on.retain(|run| !self.is_shown(run));
        if ended.iter().all(|run| self.is_shown(run)) {
            ended.clear();
        }
        ended.reverse();
        (going_on, ended)
    }

    /// Show the run `id`, or the one that goes on, else the last, for `None`, with its tests open.
    pub fn choose(&mut self, id: Option<TestRunId>) {
        self.chosen = id;
        self.all_chosen = false;
        self.show_current();
    }

    /// Show the run the user chose, while it is kept, else the one that goes on, else the last.
    fn show_current(&mut self) {
        let runs = &self.known.runs;
        self.chosen = self.chosen.filter(|chosen| runs.iter().any(|run| run.id == *chosen));
        let current = self.chosen.or_else(|| self.run_under_way().or(self.known.runs.last()).map(|run| run.id));
        if current != self.shown {
            self.shown = current;
            self.tests.clear();
        }
        self.rebuild_rows();
    }

    /// Show what is under `branch`, or no longer.
    pub fn toggle(&mut self, branch: Branch) {
        if !self.toggled.remove(&branch) {
            self.toggled.insert(branch);
        }
        self.rebuild_rows();
    }

    fn rebuild_rows(&mut self) {
        let running = self.run_shown().is_some_and(|run| run.state == TestRunState::Running);
        self.rows = match self.all_are_open() {
            true => tree::found_rows(&self.found, &self.toggled),
            false => tree::run_rows(&self.tests, running, &self.toggled),
        };
    }

    /// The run whose tests the list lacks, and how many it has of them.
    pub fn lacks_tests(&self) -> Option<(TestRunId, usize)> {
        let run = self.run_shown()?;
        (run.counts.ended() > self.tests.len()).then_some((run.id, self.tests.len()))
    }

    /// Add `more`, the tests of the run `id` from the one numbered `from` on, as
    /// [`Self::lacks_tests`] had them asked for; whether the list still lacked them.
    pub fn take_tests(&mut self, (id, from): (TestRunId, usize), more: Vec<TestRow>) -> bool {
        if self.shown != Some(id) || self.tests.len() != from {
            return false;
        }
        self.tests.extend(more);
        self.rebuild_rows();
        true
    }

    /// When the tests were found that the list lacks.
    pub fn lacks_found(&self) -> Option<i64> {
        self.known.found().map(|found| found.at_ms).filter(|found_at| Some(*found_at) != self.found_at)
    }

    /// List `found`, the tests found at `found_at`.
    pub fn take_found(&mut self, found: Vec<TestGroup>, found_at: i64) {
        (self.found, self.found_at) = (found, Some(found_at));
        self.rebuild_rows();
    }

    /// Whether the page, which shows now, is to have the tests found: once, when that takes
    /// nothing but a moment.
    pub fn is_to_find(&mut self) -> bool {
        let is_wanted = self.known.search.as_ref().is_some_and(|search| {
            search.needs == TestSearchNeeds::Nothing && search.stage.is_none() && search.failure.is_none() && search.found.is_none()
        });
        is_wanted && !std::mem::replace(&mut self.found_unasked, true)
    }

    /// Whether the tests of `package` were found and can run without the others.
    pub fn runs_package(&self, package: &str) -> bool {
        self.known.found().is_some_and(|found| found.runs_groups) && self.found.iter().any(|group| group.name == package)
    }

    /// Whether a test that was found can run without the others.
    pub fn runs_found_tests(&self) -> bool {
        self.known.found().is_some_and(|found| found.runs_single_tests)
    }

    /// The run shown, once it ended, when the tests that failed in it can run without the others.
    pub fn run_to_repeat_failed(&self) -> Option<TestRunId> {
        self.run_shown().filter(|run| run.state.has_ended() && run.runs_single_tests).map(|run| run.id)
    }

    /// How far the command is that tells of no test yet: the run shown, or the search.
    pub fn command_progress(&self) -> Option<&CommandProgress> {
        let searching = self.known.search.as_ref().and_then(|search| match &search.stage {
            Some(TestSearchStage::Searching(progress)) => Some(progress),
            _ => None,
        });
        searching.or_else(|| self.run_shown().filter(|run| run.state == TestRunState::Running)?.starting.as_ref())
    }

    /// How long the command of `progress` has run by now.
    pub fn ran(&self, progress: &CommandProgress) -> Duration {
        Duration::from_millis(progress.ran_ms) + self.known_at.map(|at| at.elapsed()).unwrap_or_default()
    }
}

#[cfg(test)]
mod tests {
    use code_code_chat::test_runs::ProjectTests;
    use code_code_core::events::TestRunId;
    use code_code_core::plugin::{TestGroup, TestName, TestOutcome, TestSearchNeeds};
    use code_code_core::workspace::{FoundSummary, TestCounts, TestRow, TestRunEnd, TestRunState, TestRunSummary, TestSearchStatus};

    use super::{Row, TestList};

    fn run(id: TestRunId, state: TestRunState, passed: usize) -> TestRunSummary {
        TestRunSummary {
            id,
            command: "cargo test".into(),
            on: None,
            state,
            before: 0,
            counts: TestCounts { passed, failed: 0, ignored: 0 },
            expected: 0,
            ended_at_ms: None,
            took_ms: None,
            starting: None,
            runs_single_tests: false,
            has_output: false,
            leaves_copy: false,
        }
    }

    fn passed(name: &str) -> TestRow {
        TestRow { test: TestName { group: "core".into(), name: name.into() }, outcome: TestOutcome::Passed }
    }

    #[test]
    fn the_run_that_goes_on_shows_unless_the_user_chose_another_that_is_kept() {
        let ended = || TestRunState::Ended(TestRunEnd::Passed);
        let (first, second) = (TestRunId::next(), TestRunId::next());
        let mut list = TestList::default();
        assert!(list.know(ProjectTests { runs: vec![run(first, ended(), 2), run(second, TestRunState::Running, 1)], ..ProjectTests::default() }));
        assert_eq!(list.lacks_tests(), Some((second, 0)));
        assert!(list.take_tests((second, 0), vec![passed("adds")]));
        assert_eq!(list.lacks_tests(), None);

        list.choose(Some(first));
        assert_eq!(list.lacks_tests(), Some((first, 0)), "the tests of the other are let go");
        assert!(!list.take_tests((second, 1), vec![passed("removes")]), "an answer that comes late is for another run");
        let (going_on, _) = list.runs_to_choose();
        assert_eq!(going_on.iter().map(|run| run.id).collect::<Vec<_>>(), [second]);

        list.know(ProjectTests { runs: vec![run(second, ended(), 1)], ..ProjectTests::default() });
        assert_eq!(list.run_shown().map(|run| run.id), Some(second), "the one chosen is kept no more");
    }

    #[test]
    fn the_runs_that_ended_keep_their_places_whichever_shows() {
        let ended = |id| run(id, TestRunState::Ended(TestRunEnd::Passed), 1);
        let (first, second, third) = (TestRunId::next(), TestRunId::next(), TestRunId::next());
        let listed = |list: &TestList| list.runs_to_choose().1.iter().map(|run| (run.id, list.is_shown(run))).collect::<Vec<_>>();
        let mut list = TestList::default();
        list.know(ProjectTests { runs: vec![ended(first)], ..ProjectTests::default() });
        assert_eq!(listed(&list), [], "there is no other to choose");
        list.know(ProjectTests { runs: vec![ended(first), ended(second), ended(third)], ..ProjectTests::default() });
        assert_eq!(listed(&list), [(third, true), (second, false), (first, false)]);
        list.choose(Some(second));
        assert_eq!(listed(&list), [(third, false), (second, true), (first, false)]);
    }

    #[test]
    fn all_the_tests_found_open_over_the_run_when_asked_until_others_run() {
        let found = FoundSummary { at_ms: 7, tests: 2, groups: 1, lacks_tests: false, runs_single_tests: true, runs_groups: true };
        let search = TestSearchStatus { needs: TestSearchNeeds::Nothing, stage: None, failure: None, found: Some(found), output: None };
        let id = TestRunId::next();
        let mut list = TestList::default();
        list.know(ProjectTests { search: Some(search.clone()), ..ProjectTests::default() });
        list.take_found(vec![TestGroup { name: "core".into(), tests: vec!["adds".into(), "removes".into()] }], 7);
        assert!(list.all_are_open(), "nothing ran yet");
        let counted = |list: &TestList| list.rows().iter().map(|row| matches!(row, Row::Branch { count: 2, .. })).collect::<Vec<_>>();
        assert_eq!(counted(&list), [true]);

        list.know(ProjectTests { search: Some(search), runs: vec![run(id, TestRunState::Ended(TestRunEnd::Passed), 1)], ..ProjectTests::default() });
        list.take_tests((id, 0), vec![passed("adds")]);
        assert_eq!((list.all_are_open(), counted(&list)), (false, vec![false]), "only what ran is under the run");
        list.open_all(true);
        assert_eq!((list.all_are_open(), counted(&list)), (true, vec![true]));
        assert_eq!(list.run_shown().map(|run| run.id), Some(id), "the run keeps its place");
        assert!(list.run_under_way().is_none(), "it ended");
        list.choose(None);
        assert!(!list.all_are_open());
        list.open_all(true);
        list.open_all(false);
        assert_eq!(counted(&list), [false]);
    }

    #[test]
    fn a_page_finds_the_tests_by_itself_once_and_lists_each_search_s_own() {
        let search = TestSearchStatus { needs: TestSearchNeeds::Nothing, stage: None, failure: None, found: None, output: None };
        let found = FoundSummary { at_ms: 7, tests: 1, groups: 1, lacks_tests: false, runs_single_tests: true, runs_groups: false };
        let mut list = TestList::default();
        list.know(ProjectTests { search: Some(search.clone()), ..ProjectTests::default() });
        assert!(list.is_to_find() && !list.is_to_find());
        list.know(ProjectTests { search: Some(TestSearchStatus { found: Some(found), ..search }), ..ProjectTests::default() });
        assert_eq!(list.lacks_found(), Some(7));
        list.take_found(vec![TestGroup { name: "core".into(), tests: vec!["adds".into()] }], 7);
        assert_eq!((list.lacks_found(), list.rows().len()), (None, 1));
        assert!(list.runs_found_tests() && !list.runs_package("core"));
    }
}
