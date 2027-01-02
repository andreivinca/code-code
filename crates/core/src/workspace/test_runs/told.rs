//! The tests only runs tell of: those of the files whose tool lists no more than the files.

use std::collections::{HashMap, HashSet};

use crate::plugin::{TestGroup, TestGroups, TestName};

/// Which of the project's tests a run is of, as far as its command says.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(super) enum Scope {
    All,
    /// Those of the group found under this name.
    Group(String),
    #[default]
    Some,
}

/// What the runs told of tests that the search does not name.
#[derive(Default)]
pub(super) struct ToldTests {
    /// The groups found without tests all of whose tests were told, each with the groups a run
    /// of it alone told those in.
    known: HashMap<String, Vec<String>>,
    tests: TestGroups,
}

impl ToldTests {
    /// A run of `scope` told of `tests`, of a project in which `found` are found.
    pub fn learn<'a>(&mut self, scope: &Scope, found: &[TestGroup], tests: impl Iterator<Item = &'a TestName>) {
        let mut told = TestGroups::default();
        tests.for_each(|test| told.add(&test.group, &test.name));
        if told.groups().is_empty() {
            return;
        }
        let unnamed: HashSet<&str> = found.iter().filter(|group| group.tests.is_empty()).map(|group| group.name.as_str()).collect();
        let named: Vec<&str> = told.groups().iter().map(|group| group.name.as_str()).filter(|name| unnamed.contains(name)).collect();
        let groups = || told.groups().iter().map(|group| group.name.clone()).collect::<Vec<_>>();
        // A tool that does not say which file a test is in told of those it was given.
        let known: Vec<(&str, Vec<String>)> = match scope {
            Scope::All if named.is_empty() => unnamed.into_iter().map(|name| (name, Vec::new())).collect(),
            Scope::Group(group) if named.is_empty() => unnamed.into_iter().filter(|name| name == group).map(|name| (name, groups())).collect(),
            Scope::All | Scope::Group(_) | Scope::Some => named.into_iter().map(|name| (name, vec![name.to_string()])).collect(),
        };
        if *scope == Scope::All {
            self.known.clear();
            self.tests = TestGroups::default();
        }
        self.known.extend(known.into_iter().map(|(name, groups)| (name.to_string(), groups)));
        for group in told.groups() {
            group.tests.iter().for_each(|test| self.tests.add(&group.name, test));
        }
    }

    /// The tests `found`, with those told of in place of the groups without any, and the others
    /// told of after them.
    pub fn with(&self, found: &[TestGroup]) -> Vec<TestGroup> {
        let mut all: Vec<TestGroup> = Vec::new();
        let mut placed: HashSet<&str> = found.iter().filter(|group| !group.tests.is_empty()).map(|group| group.name.as_str()).collect();
        for group in found {
            match self.known.get(&group.name).filter(|_| group.tests.is_empty()) {
                Some(told_in) => all.extend(self.tests.groups().iter().filter(|told| told_in.contains(&told.name) && placed.insert(&told.name)).cloned()),
                None => all.push(group.clone()),
            }
        }
        all.extend(self.tests.groups().iter().filter(|told| placed.insert(&told.name)).cloned());
        all
    }
}

#[cfg(test)]
mod tests {
    use super::{Scope, ToldTests};
    use crate::plugin::{TestGroup, TestName};

    fn group(name: &str, tests: &[&str]) -> TestGroup {
        TestGroup { name: name.into(), tests: tests.iter().map(|test| test.to_string()).collect() }
    }

    fn learn(told: &mut ToldTests, scope: Scope, found: &[TestGroup], tests: &[(&str, &str)]) {
        let tests: Vec<TestName> = tests.iter().map(|(group, name)| TestName { group: (*group).into(), name: (*name).into() }).collect();
        told.learn(&scope, found, tests.iter());
    }

    #[test]
    fn a_file_stays_until_a_run_of_it_told_its_tests() {
        let found = [group("a.test.js", &[]), group("b.test.js", &[]), group("c.test.js", &[])];
        let mut told = ToldTests::default();
        learn(&mut told, Scope::Group("b.test.js".into()), &found, &[("cart", "adds")]);
        assert_eq!(told.with(&found), [group("a.test.js", &[]), group("cart", &["adds"]), group("c.test.js", &[])]);
        learn(&mut told, Scope::Some, &found, &[("order", "ships")]);
        assert_eq!(told.with(&found).len(), 4, "what it ran is not known, so no file goes");
        learn(&mut told, Scope::Group("a.test.js".into()), &found, &[]);
        assert_eq!(told.with(&found).len(), 4, "it told of nothing");
    }

    #[test]
    fn the_tests_of_all_files_stay_when_one_runs_alone_and_new_files_come() {
        let found = [group("a.test.js", &[]), group("b.test.js", &[])];
        let mut told = ToldTests::default();
        learn(&mut told, Scope::Some, &found, &[("cart", "was removed since")]);
        learn(&mut told, Scope::All, &found, &[("cart", "adds"), ("cart", "removes"), ("order", "ships")]);
        let all = [group("cart", &["adds", "removes"]), group("order", &["ships"])];
        assert_eq!(told.with(&found), all);
        learn(&mut told, Scope::Some, &found, &[("cart", "adds")]);
        assert_eq!(told.with(&found), all);
        let more = [found[0].clone(), found[1].clone(), group("new.test.js", &[])];
        assert_eq!(told.with(&more)[0], group("new.test.js", &[]));
    }

    #[test]
    fn a_tool_that_names_the_files_has_their_tests_in_their_place() {
        let found = [group("a.test.js", &[]), group("broken.test.js", &[]), group("c.test.js", &[])];
        let mut told = ToldTests::default();
        learn(&mut told, Scope::All, &found, &[("c.test.js", "ships"), ("a.test.js", "adds")]);
        assert_eq!(told.with(&found), [group("a.test.js", &["adds"]), group("broken.test.js", &[]), group("c.test.js", &["ships"])]);
    }
}
