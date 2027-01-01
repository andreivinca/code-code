//! The tests in what `cargo test` printed: Cargo names each test program it runs, and the
//! program its tests, then what the failed ones printed.
//!
//! ```text
//!      Running unittests src/lib.rs (target/debug/deps/shop-0c5e2f6b6f1c8d1a)
//! running 2 tests
//! test cart::adds ... ok
//! test cart::removes ... FAILED
//!
//! failures:
//!
//! ---- cart::removes stdout ----
//! assertion failed
//!
//! failures:
//!     cart::removes
//!
//! test result: FAILED. 1 passed; 1 failed; 0 ignored; ...
//! ```

use std::path::{Path, PathBuf};

use code_code_core::plugin::{TestGroup, TestGroups, TestListReader, TestName, TestOutcome, TestPlace, TestReader, TestReading, is_one_program};

/// The command that tests a whole workspace, going on after a package whose tests fail.
pub const TEST_ALL: &str = "cargo test --workspace --no-fail-fast";

/// The part of [`TEST_ALL`] that says it is of all packages.
const ALL_PACKAGES: &str = " --workspace";

/// The command that builds the same tests and lists them.
pub const LIST_ALL: &str = "cargo test --workspace --no-fail-fast -- --list";

/// What the name of a package's documentation tests ends with.
const DOCUMENTATION: &str = " (documentation)";

/// The line between the tests and what the failed ones printed, and again before their names.
const FAILURES: &str = "failures:";

/// What the test program adds to a test's name where it says how it ended, and not
/// where it shows what it printed.
const NAME_NOTES: [&str; 3] = [" - should panic", " - compile fail", " - compile"];

#[derive(Default)]
pub struct CargoTestReader {
    /// What Cargo runs now: a package or a test file, or a package's documentation.
    group: String,
    part: Part,
}

/// The part of a test program's output the next line is in.
#[derive(Default)]
enum Part {
    /// Before its tests, or after its result.
    #[default]
    Between,
    Tests,
    Failures(Failures),
}

/// What the failed tests printed, as far as it was read.
#[derive(Default)]
struct Failures {
    /// Each test's name, and its lines.
    tests: Vec<(String, Vec<String>)>,
}

impl TestReader for CargoTestReader {
    fn read(&mut self, line: &str) -> Vec<TestReading> {
        match &mut self.part {
            Part::Between => self.read_between(line),
            Part::Tests if line == FAILURES => {
                self.part = Part::Failures(Failures::default());
                Vec::new()
            }
            Part::Tests if is_result(line) => {
                self.part = Part::Between;
                Vec::new()
            }
            Part::Tests => ended(line).map(|(name, outcome)| TestReading::Ended { test: self.test(name), outcome }).into_iter().collect(),
            Part::Failures(failures) if is_result(line) => {
                let details = std::mem::take(failures).details();
                self.part = Part::Between;
                details.into_iter().map(|(name, text)| TestReading::Details { test: self.test(&name), place: place(&text), text }).collect()
            }
            Part::Failures(failures) => {
                failures.read(line);
                Vec::new()
            }
        }
    }
}

impl CargoTestReader {
    fn read_between(&mut self, line: &str) -> Vec<TestReading> {
        if let Some(group) = group(line) {
            self.group = group;
        } else if let Some(count) = expected(line) {
            self.part = Part::Tests;
            return vec![TestReading::Expected(count)];
        }
        Vec::new()
    }

    fn test(&self, name: &str) -> TestName {
        TestName { group: self.group.clone(), name: name.to_string() }
    }
}

impl Failures {
    fn read(&mut self, line: &str) {
        let header = line.strip_prefix("---- ").and_then(|rest| rest.strip_suffix(" stdout ----"));
        match (header, self.tests.last_mut()) {
            (Some(name), _) => self.tests.push((name.to_string(), Vec::new())),
            (None, Some((_, lines))) => lines.push(line.to_string()),
            (None, None) => {}
        }
    }

    /// Each test with what it printed. The last one's lines go on into the list of names
    /// under the last [`FAILURES`], which is the program's own.
    fn details(mut self) -> Vec<(String, String)> {
        if let Some((_, lines)) = self.tests.last_mut()
            && let Some(names) = lines.iter().rposition(|line| line == FAILURES)
        {
            lines.truncate(names);
        }
        self.tests.into_iter().map(|(name, lines)| (name, lines.join("\n").trim_matches('\n').to_string())).collect()
    }
}

/// Where the test that printed `text` panicked first.
fn place(text: &str) -> Option<TestPlace> {
    let at = text.lines().find_map(|line| line.split_once("panicked at ")?.1.strip_suffix(':'))?;
    let (at, _column) = at.rsplit_once(':')?;
    let (path, line) = at.rsplit_once(':')?;
    Some(TestPlace { path: PathBuf::from(path), line: line.parse().ok()? })
}

/// The `cargo test` command line that runs only `tests` of those `command` did; `None` when
/// `command` is not one, or the shell does more with it than start it.
pub fn command_for(command: &str, tests: &[TestName]) -> Option<String> {
    let is_plain = command.starts_with("cargo test") && is_one_program(command);
    let has_plain_names = tests.iter().all(|test| test.name.chars().all(|c| c.is_alphanumeric() || matches!(c, '_' | ':')));
    if !is_plain || !has_plain_names {
        return None;
    }
    let names: Vec<&str> = tests.iter().map(|test| test.name.as_str()).collect();
    let program = if command.contains(" -- ") { command.to_string() } else { format!("{command} --") };
    Some(format!("{program} --exact {}", names.join(" ")))
}

/// What Cargo says on `line` that it runs next.
fn group(line: &str) -> Option<String> {
    let line = line.trim_start();
    if let Some(package) = line.strip_prefix("Doc-tests ") {
        return Some(format!("{package}{DOCUMENTATION}"));
    }
    let (_, program) = line.strip_prefix("Running ")?.strip_suffix(')')?.rsplit_once('(')?;
    let file = program.rsplit(['/', '\\']).next()?;
    let name = Path::new(file).file_stem()?.to_str()?;
    Some(name.rsplit_once('-').map_or(name, |(name, _hash)| name).to_string())
}

/// How many tests a test program says on `line` that it runs.
fn expected(line: &str) -> Option<usize> {
    let count = line.strip_prefix("running ")?;
    count.strip_suffix(" tests").or_else(|| count.strip_suffix(" test"))?.parse().ok()
}

fn is_result(line: &str) -> bool {
    line.starts_with("test result: ")
}

/// The test that ended on `line`, and how.
fn ended(line: &str) -> Option<(&str, TestOutcome)> {
    let (name, said) = line.strip_prefix("test ")?.rsplit_once(" ... ")?;
    let outcome = match said.split([' ', ',']).next()? {
        "ok" => TestOutcome::Passed,
        "FAILED" => TestOutcome::Failed,
        "ignored" => TestOutcome::Ignored,
        _ => return None,
    };
    Some((plain_name(name), outcome))
}

/// `name` as the test program says it where it shows what the test printed.
fn plain_name(name: &str) -> &str {
    NAME_NOTES.iter().find_map(|note| name.strip_suffix(note)).unwrap_or(name)
}

/// Reads what [`LIST_ALL`] prints: the same test programs, each with a line for each test.
#[derive(Default)]
pub struct CargoListReader {
    group: String,
    found: TestGroups,
}

impl TestListReader for CargoListReader {
    fn read(&mut self, line: &str) {
        if let Some(group) = group(line) {
            self.group = group;
        } else if let Some(name) = line.strip_suffix(": test") {
            self.found.add(&self.group, plain_name(name));
        }
    }

    fn found(self: Box<Self>) -> Vec<TestGroup> {
        self.found.into_groups()
    }
}

/// The `cargo test` command line that runs what `command`, of a whole workspace, does of the
/// test program `group` only, when that is the library or the documentation of one of
/// `packages`, each named with whether it has a program of its own name too.
pub fn command_for_group(command: &str, group: &str, packages: impl IntoIterator<Item = (String, bool)>) -> Option<String> {
    if !command.starts_with("cargo test") || !is_one_program(command) || !command.contains(ALL_PACKAGES) {
        return None;
    }
    let (library, part) = match group.strip_suffix(DOCUMENTATION) {
        Some(library) => (library, " --doc"),
        None => (group, " --lib"),
    };
    let (package, _) = packages.into_iter().find(|(package, is_program)| package.replace('-', "_") == library && !(*is_program && part == " --lib"))?;
    Some(command.replacen(ALL_PACKAGES, &format!(" -p {package}{part}"), 1))
}

#[cfg(test)]
mod tests {
    use code_code_core::plugin::{TestListReader, TestName, TestOutcome, TestPlace, TestReader as _, TestReading};

    use super::{CargoListReader, CargoTestReader, TEST_ALL, command_for, command_for_group};

    /// What Cargo 1.100 printed, its warnings left out.
    const OUTPUT: &str = r"   Compiling shop v0.1.0 (/w/shop)
    Finished `test` profile [unoptimized + debuginfo] target(s) in 0.31s
     Running unittests src/lib.rs (target/debug/deps/my_shop-0c5e2f6b6f1c8d1a)

running 4 tests
test cart::adds ... ok
test cart::slow ... ignored, needs a server
test cart::panics - should panic ... FAILED
test cart::removes ... FAILED

failures:

---- cart::panics stdout ----
note: test did not panic as expected

---- cart::removes stdout ----
failures:
test result of mine

failures:
    cart::panics
    cart::removes

test result: FAILED. 1 passed; 2 failed; 1 ignored; 0 measured; 0 filtered out; finished in 0.00s

error: test failed, to rerun pass `--lib`
     Running tests\orders.rs (target\debug\deps\orders-91f0c1.exe)

running 1 test
test cart::adds ... ok

test result: ok. 1 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 0.00s

   Doc-tests my_shop

running 1 test
test src/lib.rs - Cart (line 5) - compile ... ok

test result: ok. 1 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 0.10s
";

    fn test(group: &str, name: &str) -> TestName {
        TestName { group: group.into(), name: name.into() }
    }

    #[test]
    fn reads_each_programs_tests_and_what_the_failed_ones_printed() {
        let mut reader = CargoTestReader::default();
        let readings: Vec<TestReading> = OUTPUT.lines().flat_map(|line| reader.read(line)).collect();
        let ended = |group: &str, name: &str, outcome| TestReading::Ended { test: test(group, name), outcome };
        let details = |name: &str, text: &str| TestReading::Details { test: test("my_shop", name), text: text.into(), place: None };
        let wanted = [
            TestReading::Expected(4),
            ended("my_shop", "cart::adds", TestOutcome::Passed),
            ended("my_shop", "cart::slow", TestOutcome::Ignored),
            ended("my_shop", "cart::panics", TestOutcome::Failed),
            ended("my_shop", "cart::removes", TestOutcome::Failed),
            details("cart::panics", "note: test did not panic as expected"),
            details("cart::removes", "failures:\ntest result of mine"),
            TestReading::Expected(1),
            ended("orders", "cart::adds", TestOutcome::Passed),
            TestReading::Expected(1),
            ended("my_shop (documentation)", "src/lib.rs - Cart (line 5)", TestOutcome::Passed),
        ];
        assert_eq!(readings, wanted);
    }

    #[test]
    fn a_panic_says_where_the_test_failed() {
        let text = "\nthread 'tests::adds' (4711) panicked at crates/cart/src/lib.rs:12:9:\nassertion `left == right` failed";
        assert_eq!(super::place(text), Some(TestPlace { path: "crates/cart/src/lib.rs".into(), line: 12 }));
        assert_eq!(super::place("Error: nothing there"), None);
    }

    #[test]
    fn tests_run_again_by_name_after_what_the_command_said() {
        let tests = [test("my_shop", "cart::adds"), test("my_shop", "cart::removes")];
        let again = |command: &str| command_for(command, &tests);
        assert_eq!(again("cargo test -p my-shop").as_deref(), Some("cargo test -p my-shop -- --exact cart::adds cart::removes"));
        assert_eq!(again("cargo test -- --test-threads 2").as_deref(), Some("cargo test -- --test-threads 2 --exact cart::adds cart::removes"));
        assert_eq!(again("cargo test | tail"), None);
        assert_eq!(again("npm test"), None);
        assert_eq!(command_for("cargo test", &[test("my_shop (documentation)", "src/lib.rs - Cart (line 5)")]), None);
    }

    #[test]
    fn a_build_that_fails_has_no_tests() {
        let mut reader = CargoTestReader::default();
        let output = "error[E0425]: cannot find value `y` in this scope\nerror: could not compile `shop` (lib test) due to 1 previous error";
        assert!(output.lines().all(|line| reader.read(line).is_empty()));
    }

    /// The groups `reader` finds in `output`, each with its tests.
    fn listed(mut reader: impl TestListReader, output: &str) -> Vec<(String, Vec<String>)> {
        output.lines().for_each(|line| reader.read(line));
        Box::new(reader).found().into_iter().map(|group| (group.name, group.tests)).collect()
    }

    #[test]
    fn a_list_has_each_programs_tests() {
        let output = r"    Finished `test` profile [unoptimized + debuginfo] target(s) in 13.76s
     Running unittests src/lib.rs (target/debug/deps/my_shop-14357f3d08397a6f)
cart::adds: test
cart::panics - should panic: test
cart::sorts: benchmark

2 tests, 1 benchmark
   Doc-tests my_shop
src/lib.rs - Cart (line 3) - compile: test

1 test, 0 benchmarks";
        let wanted = vec![("my_shop".to_string(), vec!["cart::adds".to_string(), "cart::panics".to_string()]), ("my_shop (documentation)".to_string(), vec!["src/lib.rs - Cart (line 3)".to_string()])];
        assert_eq!(listed(CargoListReader::default(), output), wanted);
    }

    #[test]
    fn a_library_runs_by_its_package_unless_a_program_has_its_name() {
        let packages = || [("my-shop".to_string(), false), ("till".to_string(), true)];
        assert_eq!(command_for_group(TEST_ALL, "my_shop", packages()).unwrap(), "cargo test -p my-shop --lib --no-fail-fast");
        assert_eq!(command_for_group(TEST_ALL, "my_shop (documentation)", packages()).unwrap(), "cargo test -p my-shop --doc --no-fail-fast");
        for (command, group) in [(TEST_ALL, "till"), (TEST_ALL, "checkout"), ("cargo test -p my-shop", "my_shop"), ("cargo test --workspace | tail", "my_shop")] {
            assert_eq!(command_for_group(command, group, packages()), None, "{command} {group}");
        }
    }
}
