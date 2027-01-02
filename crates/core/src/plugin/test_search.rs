//! How a plugin finds the tests of its project before they run: each kind of project in its
//! own way, some with a look at the files, some only once they are built.

use serde::{Deserialize, Serialize};

/// Tests that are run with one another: a package's, a class's, a file's.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct TestGroup {
    /// What [`TestName::group`](super::TestName::group) says of its tests when they run.
    pub name: String,
    /// Their names; none when only running them tells, as of a file whose tool lists no more.
    pub tests: Vec<String>,
}

/// What finding the tests takes, which decides whether it is done unasked.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum TestSearchNeeds {
    /// A moment, and nothing that is not there.
    Nothing,
    Build,
    /// The project's dependencies, which are missing.
    Install,
}

/// A search for the tests of a project.
pub struct TestSearch {
    pub needs: TestSearchNeeds,
    pub by: TestSearchBy,
}

/// What a search does.
pub enum TestSearchBy {
    /// Runs the command `line` in the project's folder, and has `reader` read what it prints.
    Command { line: String, reader: Box<dyn TestListReader> },
    /// Looks at the project's files, off the engine's thread.
    Look(Box<dyn FnOnce() -> Vec<TestGroup> + Send>),
}

/// Reads the tests a command lists.
pub trait TestListReader {
    /// Take `line`, the next the command printed.
    fn read(&mut self, line: &str);

    /// The tests the lines read named.
    fn found(self: Box<Self>) -> Vec<TestGroup>;
}

/// Tests put in their groups as they are found, both in the order they came.
#[derive(Default)]
pub struct TestGroups(Vec<TestGroup>);

impl TestGroups {
    /// Add `test` to `group`, once.
    pub fn add(&mut self, group: &str, test: &str) {
        let group = self.group(group);
        if !group.tests.iter().any(|known| known == test) {
            group.tests.push(test.to_string());
        }
    }

    /// The group `name`, added when it is not there.
    pub fn group(&mut self, name: &str) -> &mut TestGroup {
        // Tools list a group's tests together, so it is most often the last.
        let ix = self.0.iter().rposition(|group| group.name == name).unwrap_or_else(|| {
            self.0.push(TestGroup { name: name.to_string(), tests: Vec::new() });
            self.0.len() - 1
        });
        &mut self.0[ix]
    }

    pub fn groups(&self) -> &[TestGroup] {
        &self.0
    }

    pub fn into_groups(self) -> Vec<TestGroup> {
        self.0
    }
}
