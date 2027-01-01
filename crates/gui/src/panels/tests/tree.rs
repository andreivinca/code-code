//! The tests of a run as the rows of a tree: those that failed first, then what runs now,
//! then the other tests by their package.

use std::collections::HashSet;

use code_code_core::plugin::TestOutcome;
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
    /// How many tests are under it, and whether they show.
    Branch { branch: Branch, count: usize, open: bool },
    /// The package whose tests run now, and how many of them ended.
    Package { name: String, ended: usize },
    /// A test, by its index among those of the run.
    Test(usize),
}

/// The rows of `tests`, of a run that still goes on or not (`running`); `toggled` are the
/// branches the user opened or closed.
pub fn rows(tests: &[TestRow], running: bool, toggled: &HashSet<Branch>) -> Vec<Row> {
    let current = tests.last().filter(|_| running).map(|row| row.test.group.as_str());
    let mut failed = Vec::new();
    let mut packages: Vec<(&str, Vec<usize>)> = Vec::new();
    for (ix, row) in tests.iter().enumerate() {
        if row.outcome == TestOutcome::Failed {
            failed.push(ix);
            continue;
        }
        let group = row.test.group.as_str();
        match packages.iter_mut().find(|(name, _)| *name == group) {
            Some((_, of_package)) => of_package.push(ix),
            None => packages.push((group, vec![ix])),
        }
    }
    let is_open = |branch: &Branch| branch.starts_open() != toggled.contains(branch);
    let mut rows = Vec::new();
    let mut add = |branch: Branch, count: usize, under: Vec<Row>| {
        let open = is_open(&branch);
        rows.push(Row::Branch { branch, count, open });
        if open {
            rows.extend(under);
        }
    };
    if !failed.is_empty() {
        add(Branch::Failed, failed.len(), failed.into_iter().map(Row::Test).collect());
    }
    if let Some(name) = current {
        let ended = tests.iter().filter(|row| row.test.group == name).count();
        add(Branch::Running, 1, vec![Row::Package { name: name.to_string(), ended }]);
    }
    for (name, of_package) in packages.into_iter().filter(|(name, _)| Some(*name) != current) {
        add(Branch::Package(name.to_string()), of_package.len(), of_package.into_iter().map(Row::Test).collect());
    }
    rows
}

#[cfg(test)]
mod tests {
    use std::collections::HashSet;

    use code_code_core::plugin::{TestName, TestOutcome};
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
        Row::Branch { branch, count, open }
    }

    #[test]
    fn the_failed_tests_come_first_and_the_others_wait_in_their_packages() {
        let wanted = [
            branch(Branch::Failed, 1, true),
            Row::Test(1),
            branch(Branch::Package("core".into()), 2, false),
            branch(Branch::Package("chat".into()), 1, false),
        ];
        assert_eq!(rows(&some_tests(), false, &HashSet::new()), wanted);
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
        assert_eq!(rows(&some_tests(), true, &HashSet::new()), wanted);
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
        assert_eq!(rows(&some_tests(), false, &toggled), wanted);
    }
}
