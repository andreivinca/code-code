//! What Vitest prints with `--reporter=verbose`: each test as it ends, after its file and its
//! suites, and at the end why each that failed did.

use code_code_core::plugin::{TestGroup, TestGroups, TestListReader, TestName, TestOutcome, TestReader, TestReading};

use super::{SEPARATOR, outdented, place, untimed};

const MARKS: [(&str, TestOutcome); 5] =
    [("✓ ", TestOutcome::Passed), ("√ ", TestOutcome::Passed), ("× ", TestOutcome::Failed), ("↓ ", TestOutcome::Ignored), ("□ ", TestOutcome::Ignored)];

/// What the lines between failures, and around their titles, are drawn with.
const RULE: &str = "⎯⎯⎯";

pub struct VitestReader {
    /// Whether all the tests run, so that those skipped are so by who wrote them.
    is_whole: bool,
    /// The test that failed, and why, as it is told.
    failure: Option<(TestName, Vec<String>)>,
}

impl VitestReader {
    pub fn new(is_whole: bool) -> Self {
        Self { is_whole, failure: None }
    }

    fn end_failure(&mut self) -> Vec<TestReading> {
        let failure = self.failure.take().map(|(test, lines)| {
            let text = outdented(&lines);
            TestReading::Details { test, place: place(&text), text }
        });
        failure.into_iter().collect()
    }
}

impl TestReader for VitestReader {
    fn read(&mut self, line: &str) -> Vec<TestReading> {
        if let Some(failed) = line.strip_prefix(" FAIL ") {
            let readings = self.end_failure();
            self.failure = test(failed).map(|test| (test, Vec::new()));
            return readings;
        }
        if line.starts_with(RULE) {
            return self.end_failure();
        }
        if let Some((_, lines)) = &mut self.failure {
            lines.push(line.to_string());
            return Vec::new();
        }
        let line = line.trim_start();
        let ended = MARKS.iter().find_map(|(mark, outcome)| Some((test(untimed(line.strip_prefix(mark)?))?, *outcome)));
        let ended = ended.filter(|(_, outcome)| self.is_whole || *outcome != TestOutcome::Ignored);
        ended.map(|(test, outcome)| TestReading::Ended { test, outcome }).into_iter().collect()
    }

    fn end(&mut self) -> Vec<TestReading> {
        self.end_failure()
    }
}

/// The test `text` names, after its file, and its project when there are several:
/// `|web| test/cart.test.ts > cart > adds`.
fn test(text: &str) -> Option<TestName> {
    let (file, name) = text.trim().split_once(SEPARATOR)?;
    Some(TestName { group: file.rsplit(' ').next()?.to_string(), name: name.to_string() })
}

/// Reads what `vitest list` prints: each test after its file and its suites.
#[derive(Default)]
pub struct VitestListReader(TestGroups);

impl TestListReader for VitestListReader {
    fn read(&mut self, line: &str) {
        if let Some(test) = test(line) {
            self.0.add(&test.group, &test.name);
        }
    }

    fn found(self: Box<Self>) -> Vec<TestGroup> {
        self.0.into_groups()
    }
}

#[cfg(test)]
mod tests {
    use super::{VitestListReader, VitestReader};
    use super::super::tests::{details, failed, ignored, listed, passed, read};

    /// What Vitest 5 printed, without its colors.
    const OUTPUT: &str = r" RUN  v5.1.2 /w/shop

 ✓ test/orders.test.mjs > orders > ships 3ms
stdout | test/cart.test.mjs > cart > removing > takes one > out
printed by the test

 ✓ |web| test/cart.test.mjs > cart > adds 3ms
 × test/cart.test.mjs > cart > removing > takes one > out 10ms
   → expected 1 to be 2 // Object.is equality
 ↓ test/cart.test.mjs > cart > removing > is slow

⎯⎯⎯⎯⎯⎯⎯ Failed Tests 1 ⎯⎯⎯⎯⎯⎯⎯

 FAIL  test/cart.test.mjs > cart > removing > takes one > out
AssertionError: expected 1 to be 2 // Object.is equality

- Expected
+ Received

 ❯ test/cart.test.mjs:5:71
    5|     it('takes one > out', () => { expect(1).toBe(2); });

⎯⎯⎯⎯⎯⎯⎯⎯⎯⎯⎯⎯⎯⎯⎯⎯⎯⎯⎯⎯⎯⎯⎯⎯[1/1]⎯


 Test Files  1 failed | 1 passed (2)
      Tests  1 failed | 2 passed | 1 skipped (4)
";

    #[test]
    fn reads_each_test_after_its_file() {
        let (file, name) = ("test/cart.test.mjs", "cart > removing > takes one > out");
        let text = "AssertionError: expected 1 to be 2 // Object.is equality\n\n- Expected\n+ Received\n\n ❯ test/cart.test.mjs:5:71\n    5|     it('takes one > out', () => { expect(1).toBe(2); });";
        let all = [
            passed("test/orders.test.mjs", "orders > ships"),
            passed(file, "cart > adds"),
            failed(file, name),
            ignored(file, "cart > removing > is slow"),
            details(file, name, text, file, 5),
        ];
        assert_eq!(read(VitestReader::new(true), OUTPUT), all);
        assert_eq!(read(VitestReader::new(false), OUTPUT).len(), 4);
    }

    #[test]
    fn a_list_has_each_test_in_its_file() {
        let output = "sum.test.js > sum > adds\nsum.test.js > sum > of (many) > is $5\ntest/cart.test.js > top\n";
        let wanted = [("sum.test.js".to_string(), vec!["sum > adds".to_string(), "sum > of (many) > is $5".to_string()]), ("test/cart.test.js".to_string(), vec!["top".to_string()])];
        assert_eq!(listed(VitestListReader::default(), output), wanted);
    }
}
