//! Node.js's `spec` reporter, its usual one since version 23.

use code_code_core::plugin::{TestName, TestOutcome, TestPlace, TestReader, TestReading};

use super::is_file;
use super::super::{Suites, file_of, in_first_suite, indent, outdented, place, untimed};

const MARKS: [(&str, TestOutcome); 4] = [("✔ ", TestOutcome::Passed), ("✖ ", TestOutcome::Failed), ("﹣ ", TestOutcome::Ignored), ("⚠ ", TestOutcome::Ignored)];

const SUITE: &str = "▶ ";

/// The line after the tests and their counts, before why some failed.
const FAILURES: &str = "✖ failing tests:";

pub struct SpecReader {
    root: String,
    suites: Suites,
    /// The tests that failed and why is not told yet, each with its own title.
    failed: Vec<(TestName, String)>,
    /// Whether the tests all ended, and why some failed is told.
    is_over: bool,
    failure: Option<Failure>,
}

/// Why a test failed, as it is told.
struct Failure {
    /// Where the test is.
    place: Option<TestPlace>,
    /// `None` until it is named, by its title alone.
    test: Option<TestName>,
    lines: Vec<String>,
}

impl SpecReader {
    pub fn new(root: &str) -> Self {
        Self { root: root.to_string(), suites: Suites::default(), failed: Vec::new(), is_over: false, failure: None }
    }

    pub fn root(&self) -> &str {
        &self.root
    }

    fn read_test(&mut self, line: &str) -> Option<TestReading> {
        let depth = indent(line) / 2;
        let line = line.trim();
        if let Some(suite) = line.strip_prefix(SUITE) {
            self.suites.enter(depth, untimed(suite));
            return None;
        }
        let (title, outcome) = marked(line)?;
        if self.suites.leave(depth, title) || (depth == 0 && is_file(title)) {
            return None;
        }
        let test = in_first_suite(&self.suites.path(depth, title), &self.root);
        if outcome == TestOutcome::Failed {
            self.failed.push((test.clone(), title.to_string()));
        }
        Some(TestReading::Ended { test, outcome })
    }

    /// The first test that failed titled `title`, in the order they did.
    fn take_failed(&mut self, title: &str) -> Option<TestName> {
        let ix = self.failed.iter().position(|(_, failed)| failed == title)?;
        Some(self.failed.remove(ix).0)
    }

    fn end_failure(&mut self) -> Option<TestReading> {
        let failure = self.failure.take()?;
        let text = outdented(&failure.lines);
        Some(TestReading::Details { test: failure.test?, place: place(&text).or(failure.place), text })
    }
}

impl TestReader for SpecReader {
    fn read(&mut self, line: &str) -> Vec<TestReading> {
        if line == FAILURES {
            self.is_over = true;
            return Vec::new();
        }
        if !self.is_over {
            return self.read_test(line).into_iter().collect();
        }
        if let Some(at) = line.strip_prefix("test at ") {
            let told = self.end_failure();
            self.failure = Some(Failure { place: place_of(at), test: None, lines: Vec::new() });
            return told.into_iter().collect();
        }
        let named = marked(line).map(|(title, _)| title.to_string());
        let names_test = self.failure.as_ref().is_some_and(|failure| failure.test.is_none());
        if names_test && let Some(title) = named {
            let test = self.take_failed(&title);
            if let Some(failure) = &mut self.failure {
                failure.test = test;
            }
        } else if let Some(failure) = &mut self.failure {
            failure.lines.push(line.to_string());
        }
        Vec::new()
    }

    fn end(&mut self) -> Vec<TestReading> {
        self.end_failure().into_iter().collect()
    }
}

/// The title and the outcome of `line`, a test's or a suite's that ended:
/// `﹣ is slow (0.06ms) # SKIP`, or with the reason it was given in place of `SKIP`.
fn marked(line: &str) -> Option<(&str, TestOutcome)> {
    let (title, outcome) = MARKS.iter().find_map(|(mark, outcome)| Some((line.strip_prefix(mark)?, *outcome)))?;
    let mut before_notes = title.match_indices(" # ").map(|(at, _)| &title[..at]);
    let title = before_notes.find(|title| title.ends_with("ms)")).unwrap_or(title);
    Some((untimed(title), outcome))
}

/// The line `at` names: `test/cart.test.js:5:5`.
fn place_of(at: &str) -> Option<TestPlace> {
    let (at, _column) = at.rsplit_once(':')?;
    let (path, line) = at.rsplit_once(':')?;
    Some(TestPlace { path: file_of(path), line: line.parse().ok()? })
}

#[cfg(test)]
mod tests {
    use super::super::NodeTestReader;
    use super::super::super::tests::{details, failed, ignored, passed, read};

    /// What Node.js 26 printed.
    const OUTPUT: &str = r"printed by the test
▶ cart
  ✔ adds (0.885134ms)
  ▶ removing
    ✖ takes one > out (1.131146ms)
    ﹣ is slow (0.059635ms) # SKIP
  ✖ removing (1.475343ms)
✖ cart (3.69224ms)
✔ stands alone (0.131709ms)
✔ test/empty.test.js (51.014749ms)
▶ orders
  ✖ ships (0.639663ms)
✖ orders (1.649644ms)
ℹ tests 5
ℹ suites 3
ℹ duration_ms 69.721464

✖ failing tests:

test at test/cart.test.js:5:5
✖ takes one > out (1.131146ms)
  AssertionError [ERR_ASSERTION]: Expected values to be strictly equal:
  
  1 !== 2
  
      at TestContext.<anonymous> (/w/test/cart.test.js:6:71)
      at Test.run (node:internal/test_runner/test:1447:25) {
    code: 'ERR_ASSERTION'
  }

test at test/orders.test.js:3:9
✖ ships (0.639663ms)
  'no'
";

    #[test]
    fn reads_the_tests_in_their_suites_and_then_why_some_failed() {
        let text = "AssertionError [ERR_ASSERTION]: Expected values to be strictly equal:\n\n1 !== 2\n\n    at TestContext.<anonymous> (/w/test/cart.test.js:6:71)\n    at Test.run (node:internal/test_runner/test:1447:25) {\n  code: 'ERR_ASSERTION'\n}";
        assert_eq!(read(NodeTestReader::new("shop"), OUTPUT), [
            passed("cart", "adds"),
            failed("cart", "removing > takes one > out"),
            ignored("cart", "removing > is slow"),
            passed("shop", "stands alone"),
            failed("orders", "ships"),
            details("cart", "removing > takes one > out", text, "/w/test/cart.test.js", 6),
            details("orders", "ships", "'no'", "test/orders.test.js", 3),
        ]);
    }

    /// What Node.js 26 printed.
    const NOTES: &str = r"✔ counts # signs (5ms) (0.769223ms)
﹣ needs a server (0.066481ms) # no server (5ms) # here
﹣ is slow (0.086831ms) # SKIP
✔ is still to be written (0.114899ms) # later
⚠ is half written (0.167218ms) # later
▶ orders
  ✔ ships (0.170858ms) # TODO
✔ orders (0.341605ms) # not all
";

    #[test]
    fn a_test_s_name_ends_before_why_it_was_left_out() {
        assert_eq!(read(NodeTestReader::new("shop"), NOTES), [
            passed("shop", "counts # signs (5ms)"),
            ignored("shop", "needs a server"),
            ignored("shop", "is slow"),
            passed("shop", "is still to be written"),
            ignored("shop", "is half written"),
            passed("orders", "ships"),
        ]);
    }
}
