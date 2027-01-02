//! Tests as the rows of a tree: those of a run, which has those that failed first, then what
//! runs now, then the other tests by their package; or those that were found, by their package.

use std::collections::{HashMap, HashSet};

use code_code_core::plugin::{TestGroup, TestOutcome};
use code_code_core::workspace::TestRow;

/// A row with others under it.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum Branch {
    Failed,
    Running,
    Package(String),
}

impl Branch {
    /// Whether it shows what is under it until the user says otherwise.
    fn starts_open(&self) -> bool {
        !matches!(self, Branch::Package(_))
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Row {
    /// How many tests are under it, whether they show, and whether they only wait to be run.
    Branch { branch: Branch, count: usize, open: bool, waits: bool },
    /// The package whose tests run now, and how many of them ended.
    Package { name: String, ended: usize },
    /// A test, by its index among those of the run.
    Test(usize),
    /// A test that was found, by its package's index among those found and its
    /// own there.
    Found(usize, usize),
}

/// The branches with what is under them, as rows; `toggled` are those the user opened or closed.
struct Tree<'a> {
    toggled: &'a HashSet<Branch>,
    rows: Vec<Row>,
}

impl<'a> Tree<'a> {
    fn new(toggled: &'a HashSet<Branch>) -> Self {
        Self { toggled, rows: Vec::new() }
    }

    /// Add `branch` with `under`, which ran unless it `waits`.
    fn add(&mut self, branch: Branch, under: Vec<Row>, waits: bool) {
        let open = branch.starts_open() != self.toggled.contains(&branch) && !under.is_empty();
        self.rows.push(Row::Branch { branch, count: under.len(), open, waits });
        if open {
            self.rows.extend(under);
        }
    }
}

/// The rows of the tests `found`, whether they ran or not.
pub fn found_rows(found: &[TestGroup], toggled: &HashSet<Branch>) -> Vec<Row> {
    let mut tree = Tree::new(toggled);
    for (group_ix, group) in found.iter().enumerate() {
        let tests = (0..group.tests.len()).map(|ix| Row::Found(group_ix, ix)).collect();
        tree.add(Branch::Package(group.name.clone()), tests, true);
    }
    tree.rows
}

/// The rows of `tests`, of a run that still goes on or not (`running`).
pub fn run_rows(tests: &[TestRow], running: bool, toggled: &HashSet<Branch>) -> Vec<Row> {
    let current = tests.last().filter(|_| running).map(|row| row.test.group.as_str());
    let mut failed = Vec::new();
    // The packages in the order they ran, and each one's index there.
    let mut packages: Vec<(&str, Vec<Row>)> = Vec::new();
    let mut by_name: HashMap<&str, usize> = HashMap::new();
    for (ix, row) in tests.iter().enumerate() {
        match row.outcome {
            TestOutcome::Failed => failed.push(Row::Test(ix)),
            TestOutcome::Passed | TestOutcome::Ignored => {
                let name = row.test.group.as_str();
                let package = *by_name.entry(name).or_insert_with(|| {
                    packages.push((name, Vec::new()));
                    packages.len() - 1
                });
                packages[package].1.push(Row::Test(ix));
            }
        }
    }
    let mut tree = Tree::new(toggled);
    if !failed.is_empty() {
        tree.add(Branch::Failed, failed, false);
    }
    if let Some(name) = current {
        let ended = tests.iter().filter(|row| row.test.group == name).count();
        tree.add(Branch::Running, vec![Row::Package { name: name.to_string(), ended }], false);
    }
    for (name, tests) in packages.into_iter().filter(|(name, _)| Some(*name) != current) {
        tree.add(Branch::Package(name.to_string()), tests, false);
    }
    tree.rows
}

#[cfg(test)]
mod tests {
    use std::collections::HashSet;

    use code_code_core::plugin::{TestGroup, TestName, TestOutcome};
    use code_code_core::workspace::TestRow;

    use super::{Branch, Row, found_rows, run_rows};

    fn row(group: &str, name: &str, outcome: TestOutcome) -> TestRow {
        TestRow { test: TestName { group: group.into(), name: name.into() }, outcome }
    }

    fn some_tests() -> Vec<TestRow> {
        vec![
            row("core", "adds", TestOutcome::Passed),
            row("core", "removes", TestOutcome::Failed),
            row("core", "clones", TestOutcome::Ignored),
            row("chat", "sends", TestOutcome::Passed),
        ]
    }

    fn branch(branch: Branch, count: usize, open: bool) -> Row {
        Row::Branch { branch, count, open, waits: false }
    }

    /// A package of those found.
    fn waiting(package: &str, count: usize, open: bool) -> Row {
        Row::Branch { branch: Branch::Package(package.into()), count, open, waits: true }
    }

    #[test]
    fn the_failed_tests_come_first_and_the_others_wait_in_their_packages() {
        let wanted = [
            branch(Branch::Failed, 1, true),
            Row::Test(1),
            branch(Branch::Package("core".into()), 2, false),
            branch(Branch::Package("chat".into()), 1, false),
        ];
        assert_eq!(run_rows(&some_tests(), false, &HashSet::new()), wanted);
    }

    #[test]
    fn the_package_that_runs_shows_how_many_of_its_tests_ended() {
        let wanted = [
            branch(Branch::Failed, 1, true),
            Row::Test(1),
            branch(Branch::Running, 1, true),
            Row::Package { name: "chat".into(), ended: 1 },
            branch(Branch::Package("core".into()), 2, false),
        ];
        assert_eq!(run_rows(&some_tests(), true, &HashSet::new()), wanted);
    }

    #[test]
    fn a_branch_toggled_shows_or_hides_its_tests() {
        let toggled = HashSet::from([Branch::Failed, Branch::Package("core".into())]);
        let wanted = [
            branch(Branch::Failed, 1, false),
            branch(Branch::Package("core".into()), 2, true),
            Row::Test(0),
            Row::Test(2),
            branch(Branch::Package("chat".into()), 1, false),
        ];
        assert_eq!(run_rows(&some_tests(), false, &toggled), wanted);
    }

    fn found(name: &str, tests: &[&str]) -> TestGroup {
        TestGroup { name: name.into(), tests: tests.iter().map(|test| test.to_string()).collect() }
    }

    #[test]
    fn the_tests_found_are_in_their_packages_and_a_file_without_known_tests_shows_too() {
        let all = [found("core", &["adds", "removes"]), found("returns.js", &[]), found("chat", &["sends"])];
        let toggled = HashSet::from([Branch::Package("core".into())]);
        let wanted = [waiting("core", 2, true), Row::Found(0, 0), Row::Found(0, 1), waiting("returns.js", 0, false), waiting("chat", 1, false)];
        assert_eq!(found_rows(&all, &toggled), wanted);
    }
}
