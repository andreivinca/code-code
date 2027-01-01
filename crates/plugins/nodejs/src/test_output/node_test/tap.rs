//! TAP as Node.js writes it: a suite or a test is named when it starts, and numbered when it
//! ended, with more about it under that, between `---` and `...`.

use code_code_core::plugin::{TestName, TestOutcome, TestReader, TestReading};

use super::is_file;
use super::super::{Suites, in_first_suite, indent, outdented, place};

/// How far each level is indented.
const INDENT: usize = 4;

pub struct TapReader {
    root: String,
    suites: Suites,
    /// What ended, while more about it is told.
    ended: Option<Ended>,
}

struct Ended {
    test: TestName,
    outcome: TestOutcome,
    lines: Vec<String>,
}

impl TapReader {
    pub fn new(root: &str) -> Self {
        Self { root: root.to_string(), suites: Suites::default(), ended: None }
    }

    /// What the lines about what ended tell: nothing when it was a suite.
    fn told(ended: Ended) -> Vec<TestReading> {
        let text = outdented(&ended.lines);
        if text.lines().any(|line| line == "type: 'suite'") {
            return Vec::new();
        }
        let mut readings = vec![TestReading::Ended { test: ended.test.clone(), outcome: ended.outcome }];
        if ended.outcome == TestOutcome::Failed {
            readings.push(TestReading::Details { test: ended.test, place: place(&text), text });
        }
        readings
    }
}

impl TestReader for TapReader {
    fn read(&mut self, line: &str) -> Vec<TestReading> {
        let text = line.trim_start();
        if let Some(ended) = &mut self.ended {
            match text {
                "---" if ended.lines.is_empty() => {}
                "..." => return self.ended.take().map(Self::told).unwrap_or_default(),
                _ => ended.lines.push(line.to_string()),
            }
            return Vec::new();
        }
        let depth = indent(line) / INDENT;
        if let Some(title) = text.strip_prefix("# Subtest: ") {
            self.suites.enter(depth, title);
        } else if let Some((title, outcome)) = numbered(text).filter(|(title, _)| depth > 0 || !is_file(title)) {
            let test = in_first_suite(&self.suites.path(depth, title), &self.root);
            self.ended = Some(Ended { test, outcome, lines: Vec::new() });
        }
        Vec::new()
    }
}

/// The title and the outcome of what ended on `text`: `not ok 2 - removes # SKIP needs a server`.
fn numbered(text: &str) -> Option<(&str, TestOutcome)> {
    let (rest, outcome) = match text.strip_prefix("not ok ") {
        Some(rest) => (rest, TestOutcome::Failed),
        None => (text.strip_prefix("ok ")?, TestOutcome::Passed),
    };
    let (number, title) = rest.split_once(" - ")?;
    number.parse::<usize>().ok()?;
    let left_out = [" # SKIP", " # TODO"].iter().find_map(|note| title.split_once(note));
    Some(left_out.map_or((title, outcome), |(title, _)| (title, TestOutcome::Ignored)))
}

#[cfg(test)]
mod tests {
    use super::super::NodeTestReader;
    use super::super::super::tests::{details, failed, ignored, passed, read};

    /// What Node.js 22 printed.
    const OUTPUT: &str = r"TAP version 13
# printed by the test
# Subtest: cart
    # Subtest: adds
    ok 1 - adds
      ---
      duration_ms: 0.782284
      type: 'test'
      ...
    # Subtest: removing
        # Subtest: takes one > out
        not ok 1 - takes one > out
          ---
          type: 'test'
          location: '/w/test/cart.test.js:5:5'
          error: |-
            Expected values to be strictly equal:
            
            1 !== 2
            
          stack: |-
            TestContext.<anonymous> (/w/test/cart.test.js:6:71)
          ...
        # Subtest: is slow
        ok 2 - is slow # SKIP
          ---
          type: 'test'
          ...
        1..2
    not ok 2 - removing
      ---
      type: 'suite'
      error: '1 subtest failed'
      ...
    1..2
not ok 1 - cart
  ---
  type: 'suite'
  ...
# Subtest: stands alone
ok 2 - stands alone
  ---
  type: 'test'
  ...
1..2
# tests 4
";

    #[test]
    fn reads_the_tests_and_leaves_their_suites_out() {
        let text = "type: 'test'\nlocation: '/w/test/cart.test.js:5:5'\nerror: |-\n  Expected values to be strictly equal:\n\n  1 !== 2\n\nstack: |-\n  TestContext.<anonymous> (/w/test/cart.test.js:6:71)";
        assert_eq!(read(NodeTestReader::new("shop"), OUTPUT), [
            passed("cart", "adds"),
            failed("cart", "removing > takes one > out"),
            details("cart", "removing > takes one > out", text, "/w/test/cart.test.js", 6),
            ignored("cart", "removing > is slow"),
            passed("shop", "stands alone"),
        ]);
    }
}
