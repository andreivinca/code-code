//! The tests in what the test runners of Node.js packages print: each its own way, with the
//! suites a test is in before it.

mod jest;
mod mocha;
mod node_test;
mod vitest;

use std::path::PathBuf;

use code_code_core::plugin::{TestName, TestPlace};

pub use jest::{JestListReader, JestReader};
pub use mocha::{MochaListReader, MochaReader};
pub use node_test::NodeTestReader;
pub use vitest::{VitestListReader, VitestReader};

/// What a test's name has between it and the suites it is in.
pub const SEPARATOR: &str = " > ";

/// The suites the next line is in, for the runners that indent what is in each.
#[derive(Default)]
struct Suites(Vec<String>);

impl Suites {
    /// The suite `title` starts, `depth` deep.
    fn enter(&mut self, depth: usize, title: &str) {
        self.0.truncate(depth);
        self.0.push(title.to_string());
    }

    /// Whether `title`, `depth` deep, is the suite that ends; it does then.
    fn leave(&mut self, depth: usize, title: &str) -> bool {
        let ends = self.0.get(depth).is_some_and(|suite| suite == title);
        if ends {
            self.0.truncate(depth);
        }
        ends
    }

    /// The suites and the test `title`, `depth` deep.
    fn path(&self, depth: usize, title: &str) -> Vec<String> {
        let suites = self.0.iter().take(depth).cloned();
        suites.chain([title.to_string()]).collect()
    }
}

/// The test at the end of `path`, its suites before it, in a run that names no files: in its
/// first suite, or in `root` when it is in none.
fn in_first_suite(path: &[String], root: &str) -> TestName {
    match path {
        [suite, rest @ ..] if !rest.is_empty() => TestName { group: suite.clone(), name: rest.join(SEPARATOR) },
        path => TestName { group: root.to_string(), name: path.join(SEPARATOR) },
    }
}

/// How many spaces `line` starts with.
fn indent(line: &str) -> usize {
    line.len() - line.trim_start_matches(' ').len()
}

/// `title` without the time a test took at its end: `adds (4 ms)`, `adds (1.2s)`, `adds 3ms`.
fn untimed(title: &str) -> &str {
    let is_time = |text: &str| {
        let number = text.trim_end_matches(char::is_alphabetic).trim_end();
        text.ends_with('s') && !number.is_empty() && number.chars().all(|c| c.is_ascii_digit() || c == '.')
    };
    let in_brackets = title.strip_suffix(')').and_then(|title| title.rsplit_once(" ("));
    in_brackets.or_else(|| title.rsplit_once(' ')).filter(|(_, took)| is_time(took)).map_or(title, |(title, _)| title)
}

/// The lines of `text` without the spaces they all start with, and the empty ones around them.
fn outdented(lines: &[String]) -> String {
    let common = lines.iter().filter(|line| !line.trim().is_empty()).map(|line| indent(line)).min().unwrap_or_default();
    let lines: Vec<&str> = lines.iter().map(|line| line.get(common..).unwrap_or_default().trim_end()).collect();
    lines.join("\n").trim_matches('\n').to_string()
}

/// The first line of the package's own code in the stack trace `text` holds.
fn place(text: &str) -> Option<TestPlace> {
    text.lines().find_map(|line| {
        let line = line.trim();
        let at = match line.strip_suffix(')') {
            Some(line) => line.rsplit_once('(')?.1,
            None => line.rsplit(' ').next()?,
        };
        let (at, column) = at.rsplit_once(':')?;
        let (path, line) = at.rsplit_once(':')?;
        let is_ours = !path.is_empty() && !path.starts_with("node:") && !path.contains("node_modules") && !path.starts_with("http");
        let line = line.parse().ok().filter(|_| is_ours && column.parse::<usize>().is_ok())?;
        Some(TestPlace { path: file_of(path), line })
    })
}

/// The file `path` names: a path, or the address modules have.
fn file_of(path: &str) -> PathBuf {
    let path = path.strip_prefix("file://").unwrap_or(path);
    let on_a_drive = path.strip_prefix('/').filter(|path| path.as_bytes().get(1) == Some(&b':'));
    PathBuf::from(on_a_drive.unwrap_or(path))
}

#[cfg(test)]
mod tests {
    use code_code_core::plugin::{TestListReader, TestName, TestOutcome, TestPlace, TestReader, TestReading};

    use super::{place, untimed};

    pub fn read(mut reader: impl TestReader, output: &str) -> Vec<TestReading> {
        let mut readings: Vec<TestReading> = output.lines().flat_map(|line| reader.read(line)).collect();
        readings.extend(reader.end());
        readings
    }

    fn test(group: &str, name: &str) -> TestName {
        TestName { group: group.into(), name: name.into() }
    }

    pub fn passed(group: &str, name: &str) -> TestReading {
        TestReading::Ended { test: test(group, name), outcome: TestOutcome::Passed }
    }

    pub fn failed(group: &str, name: &str) -> TestReading {
        TestReading::Ended { test: test(group, name), outcome: TestOutcome::Failed }
    }

    pub fn ignored(group: &str, name: &str) -> TestReading {
        TestReading::Ended { test: test(group, name), outcome: TestOutcome::Ignored }
    }

    pub fn details(group: &str, name: &str, text: &str, path: &str, line: usize) -> TestReading {
        TestReading::Details { test: test(group, name), text: text.into(), place: Some(TestPlace { path: path.into(), line }) }
    }

    /// The groups `reader` finds in `output`, each with its tests.
    pub fn listed(mut reader: impl TestListReader, output: &str) -> Vec<(String, Vec<String>)> {
        output.lines().for_each(|line| reader.read(line));
        Box::new(reader).found().into_iter().map(|group| (group.name, group.tests)).collect()
    }

    #[test]
    fn a_title_ends_before_its_time_only() {
        for (title, wanted) in [("adds (4 ms)", "adds"), ("adds 3ms", "adds"), ("adds (0.88ms)", "adds"), ("waits (1.2 s)", "waits"), ("adds (twice)", "adds (twice)"), ("keeps 3 items", "keeps 3 items"), ("adds", "adds")] {
            assert_eq!(untimed(title), wanted);
        }
    }

    #[test]
    fn a_stack_trace_places_the_first_line_of_the_package() {
        let at = |path: &str, line| Some(TestPlace { path: path.into(), line });
        assert_eq!(place("Error: no\n  at check (node_modules/expect/index.js:1:2)\n  at Object.<anonymous> (test/a.js:5:71)"), at("test/a.js", 5));
        assert_eq!(place("    at process.run (node:internal/x:1:2)\n    at file:///C:/w/a.mjs:7:1"), at("C:/w/a.mjs", 7));
        assert_eq!(place("expected 10:20 to be 11:20"), None);
    }
}
