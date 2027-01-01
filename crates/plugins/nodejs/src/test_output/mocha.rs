//! What Mocha prints by itself: the tests in their suites as they end, those that failed with
//! a number, then why each did. It does not name the files.

use code_code_core::plugin::{TestGroup, TestGroups, TestListReader, TestOutcome, TestReader, TestReading};

use super::{Suites, in_first_suite, indent, outdented, place, untimed};

const MARKS: [(&str, TestOutcome); 4] = [("✔ ", TestOutcome::Passed), ("✓ ", TestOutcome::Passed), ("√ ", TestOutcome::Passed), ("- ", TestOutcome::Ignored)];

pub struct MochaReader {
    /// What the tests in no suite are in.
    root: String,
    suites: Suites,
    /// Whether the tests all ended, and why some failed is told.
    is_over: bool,
    failure: Option<Failure>,
}

/// Why a test failed, as it is told.
#[derive(Default)]
struct Failure {
    /// Its suites and its name, each on a line, the name ending with a colon.
    path: Vec<String>,
    is_named: bool,
    lines: Vec<String>,
}

impl MochaReader {
    pub fn new(root: &str) -> Self {
        Self { root: root.to_string(), suites: Suites::default(), is_over: false, failure: None }
    }

    /// The test that ended on `line`; any other line that is indented is a suite.
    fn read_test(&mut self, line: &str) -> Option<TestReading> {
        let depth = (indent(line) / 2).checked_sub(1)?;
        let title = line.trim();
        let marked = MARKS.iter().find_map(|(mark, outcome)| Some((title.strip_prefix(mark)?, *outcome)));
        let Some((title, outcome)) = marked.or_else(|| Some((numbered(title)?, TestOutcome::Failed))) else {
            self.suites.enter(depth, title);
            return None;
        };
        Some(TestReading::Ended { test: in_first_suite(&self.suites.path(depth, untimed(title)), &self.root), outcome })
    }

    fn end_failure(&mut self) -> Option<TestReading> {
        let failure = self.failure.take().filter(|failure| failure.is_named)?;
        let text = outdented(&failure.lines);
        Some(TestReading::Details { test: in_first_suite(&failure.path, &self.root), place: place(&text), text })
    }
}

impl Failure {
    fn read(&mut self, line: &str) {
        if self.is_named {
            self.lines.push(line.to_string());
            return;
        }
        let part = line.trim();
        self.is_named = part.ends_with(':');
        self.path.push(part.strip_suffix(':').unwrap_or(part).to_string());
    }
}

impl TestReader for MochaReader {
    fn read(&mut self, line: &str) -> Vec<TestReading> {
        if !self.is_over {
            self.is_over = is_count(line);
            return if self.is_over {
                Vec::new()
            } else {
                self.read_test(line).into_iter().collect()
            };
        }
        if let Some(first) = numbered(line.trim()).filter(|_| indent(line) == 2) {
            let told = self.end_failure();
            self.failure.insert(Failure::default()).read(first);
            return told.into_iter().collect();
        }
        if let Some(failure) = &mut self.failure {
            failure.read(line);
        }
        Vec::new()
    }

    fn end(&mut self) -> Vec<TestReading> {
        self.end_failure().into_iter().collect()
    }
}

/// `text` after the number of a test that failed: `1) adds`.
fn numbered(text: &str) -> Option<&str> {
    let (number, title) = text.split_once(") ")?;
    (!number.is_empty() && number.chars().all(|c| c.is_ascii_digit())).then_some(title)
}

/// Whether `line` is the first after the tests: `  3 passing (6ms)`.
fn is_count(line: &str) -> bool {
    let count = line.strip_prefix("  ").and_then(|line| untimed(line).strip_suffix(" passing"));
    count.is_some_and(|count| count.parse::<usize>().is_ok())
}

/// Reads what Mocha prints with `--dry-run`: what it does of a run, where each test passes.
pub struct MochaListReader {
    run: MochaReader,
    found: TestGroups,
}

impl MochaListReader {
    pub fn new(root: &str) -> Self {
        Self { run: MochaReader::new(root), found: TestGroups::default() }
    }
}

impl TestListReader for MochaListReader {
    fn read(&mut self, line: &str) {
        for reading in self.run.read(line) {
            if let TestReading::Ended { test, .. } = reading {
                self.found.add(&test.group, &test.name);
            }
        }
    }

    fn found(self: Box<Self>) -> Vec<TestGroup> {
        self.found.into_groups()
    }
}

#[cfg(test)]
mod tests {
    use super::{MochaListReader, MochaReader};
    use super::super::tests::{details, failed, ignored, listed, passed, read};

    /// What Mocha 12 printed.
    const OUTPUT: &str = r"
> shop@1.0.0 test
> mocha



  ✔ stands alone
  cart
    ✔ adds (80ms)
    removing
printed by the test
      1) takes one > out
      - is slow

  orders
    2) ships


  2 passing (6ms)
  1 pending
  2 failing

  1) cart
       removing
         takes one > out:

      AssertionError [ERR_ASSERTION]: Expected values to be strictly equal:

1 !== 2

      + expected - actual

      at Context.<anonymous> (test/cart.test.js:5:71)
      at process.processImmediate (node:internal/timers:484:21)

  2) orders
       ships:
     Error: no
      at Context.<anonymous> (test/orders.test.js:3:9)
";

    #[test]
    fn reads_the_tests_in_their_suites_and_then_why_some_failed() {
        let text = "      AssertionError [ERR_ASSERTION]: Expected values to be strictly equal:\n\n1 !== 2\n\n      + expected - actual\n\n      at Context.<anonymous> (test/cart.test.js:5:71)\n      at process.processImmediate (node:internal/timers:484:21)";
        assert_eq!(read(MochaReader::new("shop"), OUTPUT), [
            passed("shop", "stands alone"),
            passed("cart", "adds"),
            failed("cart", "removing > takes one > out"),
            ignored("cart", "removing > is slow"),
            failed("orders", "ships"),
            details("cart", "removing > takes one > out", text, "test/cart.test.js", 5),
            details("orders", "ships", "Error: no\n at Context.<anonymous> (test/orders.test.js:3:9)", "test/orders.test.js", 3),
        ]);
    }

    #[test]
    fn a_list_has_each_test_in_its_suite() {
        let output = "\n\n  sum\n    ✔ adds\n    of (many)\n      ✔ is $5\n      - later\n\n  ✔ stands alone\n\n\n  3 passing (4ms)\n  1 pending\n";
        let wanted = [("sum".to_string(), vec!["adds".to_string(), "of (many) > is $5".to_string(), "of (many) > later".to_string()]), ("shop".to_string(), vec!["stands alone".to_string()])];
        assert_eq!(listed(MochaListReader::new("shop"), output), wanted);
    }
}
