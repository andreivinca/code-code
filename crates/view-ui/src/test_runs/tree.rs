//! The tests of a run as the rows of a tree: those that failed first, then what runs now,
//! then the other tests by their package; with them those that were found and did not run.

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
    /// How many tests are under it, whether they show, and whether some are still to run.
    Branch { branch: Branch, count: usize, open: bool, waits: bool },
    /// The package whose tests run now, and how many of them ended.
    Package { name: String, ended: usize },
    /// A test, by its index among those of the run.
    Test(usize),
    /// A test that was found and did not run, by its package's index among those found and its
    /// own there.
    Found(usize, usize),
}

/// The tests of one package, as they are put together.
#[derive(Default)]
struct Package {
    /// Those of the run that did not fail, then those that did not run.
    rows: Vec<Row>,
    /// Whether only running it tells its tests.
    is_unknown: bool,
}

/// The packages in the order they were first named.
#[derive(Default)]
struct Packages<'a> {
    in_order: Vec<(&'a str, Package)>,
    /// Each one's index there.
    by_name: HashMap<&'a str, usize>,
}

impl<'a> Packages<'a> {
    fn named(&mut self, name: &'a str) -> &mut Package {
        let ix = *self.by_name.entry(name).or_insert_with(|| {
            self.in_order.push((name, Package::default()));
            self.in_order.len() - 1
        });
        &mut self.in_order[ix].1
    }
}

/// The rows of `tests`, of a run that still goes on or not (`running`), and of those `found`
/// that are not among them; `toggled` are the branches the user opened or closed.
pub fn rows(found: &[TestGroup], tests: &[TestRow], running: bool, toggled: &HashSet<Branch>) -> Vec<Row> {
    let current = tests.last().filter(|_| running).map(|row| row.test.group.as_str());
    let mut packages = Packages::default();
    // Packages keep the order they were found in, so that they stay in place while they run.
    for group in found {
        packages.named(&group.name).is_unknown = group.tests.is_empty();
    }
    let mut failed = Vec::new();
    for (ix, row) in tests.iter().enumerate() {
        match row.outcome {
            TestOutcome::Failed => failed.push(Row::Test(ix)),
            TestOutcome::Passed | TestOutcome::Ignored => packages.named(&row.test.group).rows.push(Row::Test(ix)),
        }
    }
    let ran: HashSet<(&str, &str)> = tests.iter().map(|row| (row.test.group.as_str(), row.test.name.as_str())).collect();
    for (group_ix, group) in found.iter().enumerate() {
        let waiting = group.tests.iter().enumerate().filter(|(_, test)| !ran.contains(&(group.name.as_str(), test.as_str())));
        packages.named(&group.name).rows.extend(waiting.map(|(ix, _)| Row::Found(group_ix, ix)));
    }
    let is_open = |branch: &Branch| branch.starts_open() != toggled.contains(branch);
    let mut rows = Vec::new();
    let mut add = |branch: Branch, under: Vec<Row>| {
        let open = is_open(&branch) && !under.is_empty();
        let waits = under.is_empty() || under.iter().any(|row| matches!(row, Row::Found(..)));
        rows.push(Row::Branch { branch, count: under.len(), open, waits });
        if open {
            rows.extend(under);
        }
    };
    if !failed.is_empty() {
        add(Branch::Failed, failed);
    }
    if let Some(name) = current {
        let ended = tests.iter().filter(|row| row.test.group == name).count();
        add(Branch::Running, vec![Row::Package { name: name.to_string(), ended }]);
    }
    for (name, package) in packages.in_order.into_iter().filter(|(name, _)| Some(*name) != current) {
        if package.is_unknown || !package.rows.is_empty() {
            add(Branch::Package(name.to_string()), package.rows);
        }
    }
    rows
}

#[cfg(test)]
mod tests {
    use std::collections::HashSet;

    use code_code_core::plugin::{TestGroup, TestName, TestOutcome};
    use code_code_core::workspace::TestRow;

    use super::{Branch, Row, rows};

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

    /// A package some of whose tests are still to run.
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
        assert_eq!(rows(&[], &some_tests(), false, &HashSet::new()), wanted);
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
        assert_eq!(rows(&[], &some_tests(), true, &HashSet::new()), wanted);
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
        assert_eq!(rows(&[], &some_tests(), false, &toggled), wanted);
    }

    fn found(name: &str, tests: &[&str]) -> TestGroup {
        TestGroup { name: name.into(), tests: tests.iter().map(|test| test.to_string()).collect() }
    }

    #[test]
    fn tests_that_did_not_run_wait_in_their_packages_which_keep_their_order() {
        let all = [found("chat", &["sends"]), found("mcp", &["answers"]), found("core", &["adds", "removes", "sorts"])];
        let toggled = HashSet::from([Branch::Package("core".into())]);
        let wanted = [
            branch(Branch::Failed, 1, true),
            Row::Test(1),
            branch(Branch::Package("chat".into()), 1, false),
            waiting("mcp", 1, false),
            waiting("core", 3, true),
            Row::Test(0),
            Row::Test(2),
            Row::Found(2, 2),
        ];
        assert_eq!(rows(&all, &some_tests(), false, &toggled), wanted);
    }

    #[test]
    fn a_file_whose_tests_are_not_known_shows_while_others_run() {
        let all = [found("core", &[]), found("returns.js", &[])];
        assert_eq!(rows(&all, &[], false, &HashSet::new()), [waiting("core", 0, false), waiting("returns.js", 0, false)]);
        let wanted = [
            branch(Branch::Failed, 1, true),
            Row::Test(1),
            branch(Branch::Package("core".into()), 2, false),
            waiting("returns.js", 0, false),
            branch(Branch::Package("chat".into()), 1, false),
        ];
        assert_eq!(rows(&all, &some_tests(), false, &HashSet::new()), wanted);
    }
}
