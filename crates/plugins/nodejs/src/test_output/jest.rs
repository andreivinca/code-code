//! What Jest prints with `--verbose`: each file's tests once they all ended, in their suites,
//! then why each that failed did.

use std::path::{Path, PathBuf};

use code_code_core::paths;
use code_code_core::plugin::{TestGroup, TestGroups, TestListReader, TestName, TestOutcome, TestReader, TestReading};

use super::{SEPARATOR, Suites, indent, outdented, place, untimed};

/// What Jest writes a test with, on each system, and how it ended.
const MARKS: [(&str, TestOutcome); 7] = [
    ("✓ ", TestOutcome::Passed),
    ("√ ", TestOutcome::Passed),
    ("✕ ", TestOutcome::Failed),
    ("× ", TestOutcome::Failed),
    ("○ skipped ", TestOutcome::Ignored),
    ("○ ", TestOutcome::Ignored),
    ("✎ todo ", TestOutcome::Ignored),
];

/// What Jest puts between a failed test and the suites it is in.
const JEST_SEPARATOR: &str = " › ";

pub struct JestReader {
    /// Whether all the tests run, so that those skipped are so by who wrote them.
    is_whole: bool,
    file: String,
    part: Part,
}

enum Part {
    /// Between files, where also what the tests printed is.
    Between,
    Tests(Suites),
    /// The test that failed, and why.
    Failure { name: String, lines: Vec<String> },
}

impl JestReader {
    pub fn new(is_whole: bool) -> Self {
        Self { is_whole, file: String::new(), part: Part::Between }
    }

    /// The test of a line under the file's name; any other line is a suite.
    fn read_test(&mut self, line: &str) -> Option<TestReading> {
        let Part::Tests(suites) = &mut self.part else {
            return None;
        };
        let depth = (indent(line) / 2).saturating_sub(1);
        let title = line.trim();
        let Some((title, outcome)) = MARKS.iter().find_map(|(mark, outcome)| Some((title.strip_prefix(mark)?, *outcome))) else {
            suites.enter(depth, title);
            return None;
        };
        let test = TestName { group: self.file.clone(), name: suites.path(depth, untimed(title)).join(SEPARATOR) };
        (self.is_whole || outcome != TestOutcome::Ignored).then_some(TestReading::Ended { test, outcome })
    }

    /// Why the test before failed was all told.
    fn end_failure(&mut self) -> Vec<TestReading> {
        let Part::Failure { name, lines } = std::mem::replace(&mut self.part, Part::Between) else {
            return Vec::new();
        };
        let text = outdented(&lines);
        vec![TestReading::Details { test: TestName { group: self.file.clone(), name }, place: place(&text), text }]
    }
}

impl TestReader for JestReader {
    fn read(&mut self, line: &str) -> Vec<TestReading> {
        if let Some(name) = line.strip_prefix("  ● ") {
            let readings = self.end_failure();
            self.part = Part::Failure { name: name.replace(JEST_SEPARATOR, SEPARATOR), lines: Vec::new() };
            return readings;
        }
        if let Some(file) = file(line) {
            let readings = self.end_failure();
            self.file = file.to_string();
            self.part = Part::Tests(Suites::default());
            return readings;
        }
        match &mut self.part {
            Part::Failure { .. } if !line.is_empty() && !line.starts_with(' ') => self.end_failure(),
            Part::Failure { lines, .. } => {
                lines.push(line.to_string());
                Vec::new()
            }
            Part::Tests(_) if line.is_empty() => {
                self.part = Part::Between;
                Vec::new()
            }
            Part::Tests(_) => self.read_test(line).into_iter().collect(),
            Part::Between => Vec::new(),
        }
    }

    fn end(&mut self) -> Vec<TestReading> {
        self.end_failure()
    }
}

/// The file `line` says the tests of: `PASS test/cart.test.js (5.2 s)`, after the name of its
/// project when there are several.
fn file(line: &str) -> Option<&str> {
    let named = line.strip_prefix("PASS ").or_else(|| line.strip_prefix("FAIL "))?;
    untimed(named.trim()).rsplit(' ').next()
}

/// Reads what Jest prints with `--listTests`: the whole path of each file.
pub struct JestListReader {
    /// The package's folder.
    dir: PathBuf,
    found: TestGroups,
}

impl JestListReader {
    pub fn new(dir: &Path) -> Self {
        Self { dir: paths::canonical_or_normalized(dir), found: TestGroups::default() }
    }
}

impl TestListReader for JestListReader {
    fn read(&mut self, line: &str) {
        let path = Path::new(line.trim());
        if !path.is_absolute() {
            return;
        }
        let file = paths::relative_to(path, &self.dir).unwrap_or_else(|| path.to_path_buf());
        // Jest names a file of the package's own folder so when it ran it.
        let file = match file.components().count() {
            1 => format!("./{}", file.display()),
            _ => file.display().to_string(),
        };
        self.found.group(&file);
    }

    fn found(self: Box<Self>) -> Vec<TestGroup> {
        self.found.into_groups()
    }
}

#[cfg(test)]
mod tests {
    use super::JestReader;
    use super::super::tests::{details, failed, ignored, passed, read};

    /// What Jest 30 printed.
    const OUTPUT: &str = r"
> shop@1.0.0 test
> jest --verbose

PASS test/orders.test.js
  orders
    ✓ ships (4 ms)

  console.log
    printed by the test

      at Object.log (test/cart.test.js:5:43)

FAIL test/cart.test.js (5.2 s)
  ✓ stands alone
  cart
    ✓ adds (4 ms)
    removing
      ✕ takes one > out (31 ms)
      ○ skipped is slow

  ● cart › removing › takes one > out

    expect(received).toBe(expected) // Object.is equality

    Expected: 2
    Received: 1

      at Object.toBe (test/cart.test.js:5:71)

Test Suites: 1 failed, 1 passed, 2 total
Tests:       1 failed, 1 skipped, 3 passed, 5 total
";

    #[test]
    fn reads_each_files_tests_in_their_suites() {
        let file = "test/cart.test.js";
        let text = "expect(received).toBe(expected) // Object.is equality\n\nExpected: 2\nReceived: 1\n\n  at Object.toBe (test/cart.test.js:5:71)";
        let all = [
            passed("test/orders.test.js", "orders > ships"),
            passed(file, "stands alone"),
            passed(file, "cart > adds"),
            failed(file, "cart > removing > takes one > out"),
            ignored(file, "cart > removing > is slow"),
            details(file, "cart > removing > takes one > out", text, file, 5),
        ];
        assert_eq!(read(JestReader::new(true), OUTPUT), all);
        let some = read(JestReader::new(false), OUTPUT);
        assert_eq!(some.len(), 5, "those not chosen are not told of: {some:?}");
    }

    #[cfg(unix)]
    #[test]
    fn a_list_has_the_files_as_a_run_names_them() {
        use super::JestListReader;
        use super::super::tests::listed;

        let output = "/w/shop/sum.test.js\n/w/shop/test/cart.test.js\n";
        assert_eq!(listed(JestListReader::new(std::path::Path::new("/w/shop")), output), [("./sum.test.js".to_string(), Vec::new()), ("test/cart.test.js".to_string(), Vec::new())]);
    }
}
