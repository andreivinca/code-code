//! The tests in what `go test -json` printed: an event a line, each of a package and, for
//! those of a test, its name. Without `-json` Go names only the packages.
//!
//! ```text
//! {"Action":"run","Package":"shop/cart","Test":"TestAdds"}
//! {"Action":"output","Package":"shop/cart","Test":"TestAdds","Output":"--- PASS: TestAdds (0.00s)\n"}
//! {"Action":"pass","Package":"shop/cart","Test":"TestAdds","Elapsed":0}
//! ```

use std::collections::HashMap;
use std::path::{Path, PathBuf};

use code_code_core::plugin::{TestName, TestOutcome, TestPlace, TestReader, TestReading, is_one_program, without_option};
use serde_json::Value;

/// The command that tests a whole module.
pub const TEST_ALL: &str = "go test -json ./...";

/// What starts the lines that say that a test started, paused, went on or ended.
const PROGRESS: [&str; 2] = ["=== ", "--- "];

/// The folders of Go's own code a panic goes through.
const GO_SOURCES: [&str; 2] = ["/src/testing/", "/src/runtime/"];

/// How far Go indents what a test says.
const INDENT: &str = "    ";

pub struct GoTestReader {
    /// The module's path, which its packages' start with.
    module: Option<String>,
    /// What each test that has not ended printed.
    printed: HashMap<TestName, String>,
}

impl GoTestReader {
    pub fn new(module: Option<String>) -> Self {
        Self { module, printed: HashMap::new() }
    }

    /// The test `event` is of, in its package as it is in the module.
    fn test(&self, event: &Value) -> Option<TestName> {
        let (package, name) = (event["Package"].as_str()?, event["Test"].as_str()?);
        Some(TestName { group: self.in_module(package).unwrap_or(package).to_string(), name: name.to_string() })
    }

    /// The folder of `package` in the module; `None` for the module's own, and one of another.
    fn in_module<'a>(&self, package: &'a str) -> Option<&'a str> {
        package.strip_prefix(self.module.as_deref()?)?.strip_prefix('/')
    }

    /// Where the test that printed `text` failed, in `group`.
    fn place(&self, group: &str, text: &str) -> Option<TestPlace> {
        let places = || text.lines().filter_map(place_on);
        if text.contains("\ngoroutine ") {
            return places().find(|place| place.path.is_absolute() && !GO_SOURCES.iter().any(|dir| place.path.to_string_lossy().replace('\\', "/").contains(dir)));
        }
        let module = self.module.as_deref()?;
        let place = places().next_back()?;
        let dir = if group == module {
            Path::new("")
        } else {
            Path::new(group)
        };
        Some(TestPlace { path: dir.join(place.path), line: place.line })
    }
}

impl TestReader for GoTestReader {
    fn read(&mut self, line: &str) -> Vec<TestReading> {
        let Some(event) = event(line) else {
            return Vec::new();
        };
        let Some(test) = self.test(&event) else {
            return Vec::new();
        };
        let outcome = match event["Action"].as_str() {
            Some("output") => {
                let text = event["Output"].as_str().unwrap_or_default();
                if !PROGRESS.iter().any(|start| text.trim_start().starts_with(start)) {
                    self.printed.entry(test).or_default().push_str(text.strip_prefix(INDENT).unwrap_or(text));
                }
                return Vec::new();
            }
            Some("pass") => TestOutcome::Passed,
            Some("fail") => TestOutcome::Failed,
            Some("skip") => TestOutcome::Ignored,
            _ => return Vec::new(),
        };
        let text = self.printed.remove(&test).unwrap_or_default().trim_matches('\n').to_string();
        let mut readings = vec![TestReading::Ended { test: test.clone(), outcome }];
        if outcome == TestOutcome::Failed {
            let place = self.place(&test.group, &text);
            readings.push(TestReading::Details { test, text, place });
        }
        readings
    }

    /// What `go test -v` prints.
    fn shown(&self, line: &str) -> String {
        match event(line) {
            Some(event) => event["Output"].as_str().unwrap_or_default().to_string(),
            None => format!("{line}\n"),
        }
    }
}

/// The event `line` is; `None` for what is printed between them, as by the compiler.
fn event(line: &str) -> Option<Value> {
    let event: Value = line.starts_with('{').then(|| serde_json::from_str(line).ok())??;
    event["Action"].is_string().then_some(event)
}

/// The line of a file named on `line`: `cart_test.go:18: got 3`, `/w/cart_test.go:7 +0x28`.
fn place_on(line: &str) -> Option<TestPlace> {
    let (path, rest) = line.trim_start().split_once(".go:")?;
    let digits = rest.find(|c: char| !c.is_ascii_digit()).unwrap_or(rest.len());
    Some(TestPlace { path: PathBuf::from(format!("{path}.go")), line: rest[..digits].parse().ok()? })
}

/// The `go test` command line that runs only `tests` of those `command` did, in place of those
/// it named; `None` when `command` is not one. One subtest runs alone; of several tests, each
/// runs with all its subtests, which Go cannot choose for each.
pub fn command_for(command: &str, tests: &[TestName]) -> Option<String> {
    if !command.starts_with("go test") || !is_one_program(command) || command.contains(" -args") {
        return None;
    }
    let pattern = match tests {
        [test] => test.name.split('/').map(|part| format!("^{}$", pattern_of(part))).collect::<Vec<_>>().join("/"),
        tests => {
            let mut names: Vec<String> = tests.iter().filter_map(|test| test.name.split('/').next()).map(pattern_of).collect();
            names.sort();
            names.dedup();
            format!("^({})$", names.join("|"))
        }
    };
    Some(format!("{} -run \"{pattern}\"", without_option(command, "-run")))
}

/// A pattern `name` matches, of nothing a shell or a pattern has a use for: another character
/// stands for any.
fn pattern_of(name: &str) -> String {
    name.chars().map(|c| if c.is_alphanumeric() || c == '_' { c } else { '.' }).collect()
}

#[cfg(test)]
mod tests {
    use code_code_core::plugin::{TestName, TestOutcome, TestPlace, TestReader as _, TestReading};

    use super::{GoTestReader, TEST_ALL, command_for};

    /// What Go 1.26 printed, its times and most of a panic's stack left out.
    const OUTPUT: &str = r#"{"ImportPath":"example.com/shop/broken [example.com/shop/broken.test]","Action":"build-output","Output":"broken/broken_test.go:5:28: declared and not used: y\n"}
{"Action":"start","Package":"example.com/shop/broken"}
{"Action":"output","Package":"example.com/shop/broken","Output":"FAIL\texample.com/shop/broken [build failed]\n"}
{"Action":"fail","Package":"example.com/shop/broken","Elapsed":0}
{"Action":"run","Package":"example.com/shop/orders","Test":"TestPanics"}
{"Action":"output","Package":"example.com/shop/orders","Test":"TestPanics","Output":"=== RUN   TestPanics\n"}
{"Action":"output","Package":"example.com/shop/orders","Test":"TestPanics","Output":"--- FAIL: TestPanics (0.00s)\n"}
{"Action":"run","Package":"example.com/shop","Test":"TestSlow"}
{"Action":"output","Package":"example.com/shop","Test":"TestSlow","Output":"    shop_test.go:11: needs a server\n"}
{"Action":"skip","Package":"example.com/shop","Test":"TestSlow","Elapsed":0}
{"Action":"run","Package":"example.com/shop/cart","Test":"TestTable"}
{"Action":"run","Package":"example.com/shop/cart","Test":"TestTable/one_two"}
{"Action":"pass","Package":"example.com/shop/cart","Test":"TestTable/one_two","Elapsed":0}
{"Action":"run","Package":"example.com/shop/cart","Test":"TestTable/three"}
{"Action":"output","Package":"example.com/shop/cart","Test":"TestTable/three","Output":"    cart_test.go:16: working on three\n"}
{"Action":"output","Package":"example.com/shop/cart","Test":"TestTable/three","Output":"    cart_test.go:18: got 3,\n"}
{"Action":"output","Package":"example.com/shop/cart","Test":"TestTable/three","Output":"        wanted 4\n"}
{"Action":"output","Package":"example.com/shop/cart","Test":"TestTable/three","Output":"--- FAIL: TestTable/three (0.00s)\n"}
{"Action":"fail","Package":"example.com/shop/cart","Test":"TestTable/three","Elapsed":0}
{"Action":"fail","Package":"example.com/shop/cart","Test":"TestTable","Elapsed":0}
{"Action":"output","Package":"example.com/shop/orders","Test":"TestPanics","Output":"panic: assignment to entry in nil map\n"}
{"Action":"output","Package":"example.com/shop/orders","Test":"TestPanics","Output":"\n"}
{"Action":"output","Package":"example.com/shop/orders","Test":"TestPanics","Output":"goroutine 6 [running]:\n"}
{"Action":"output","Package":"example.com/shop/orders","Test":"TestPanics","Output":"\t/usr/local/go/src/testing/testing.go:1974 +0x232\n"}
{"Action":"output","Package":"example.com/shop/orders","Test":"TestPanics","Output":"\t/usr/local/go/src/runtime/panic.go:860 +0x13a\n"}
{"Action":"output","Package":"example.com/shop/orders","Test":"TestPanics","Output":"\t/w/orders/orders_test.go:7 +0x28\n"}
{"Action":"fail","Package":"example.com/shop/orders","Test":"TestPanics","Elapsed":0}
"#;

    fn test(group: &str, name: &str) -> TestName {
        TestName { group: group.into(), name: name.into() }
    }

    fn reader() -> GoTestReader {
        GoTestReader::new(Some("example.com/shop".into()))
    }

    #[test]
    fn reads_each_packages_tests_and_what_the_failed_ones_printed() {
        let mut reader = reader();
        let readings: Vec<TestReading> = OUTPUT.lines().flat_map(|line| reader.read(line)).collect();
        let ended = |group: &str, name: &str, outcome| TestReading::Ended { test: test(group, name), outcome };
        let (three, table, panics) = (test("cart", "TestTable/three"), test("cart", "TestTable"), test("orders", "TestPanics"));
        assert_eq!(readings[..5], [
            ended("example.com/shop", "TestSlow", TestOutcome::Ignored),
            ended("cart", "TestTable/one_two", TestOutcome::Passed),
            ended("cart", "TestTable/three", TestOutcome::Failed),
            TestReading::Details { test: three, text: "cart_test.go:16: working on three\ncart_test.go:18: got 3,\n    wanted 4".into(), place: Some(TestPlace { path: "cart/cart_test.go".into(), line: 18 }) },
            ended("cart", "TestTable", TestOutcome::Failed),
        ]);
        assert_eq!(readings[5], TestReading::Details { test: table, text: String::new(), place: None });
        assert_eq!(readings[6], ended("orders", "TestPanics", TestOutcome::Failed));
        let TestReading::Details { test, text, place } = &readings[7] else {
            panic!("no details: {:?}", readings[7]);
        };
        assert_eq!(*test, panics);
        assert!(text.starts_with("panic: assignment to entry in nil map\n"), "{text}");
        #[cfg(unix)]
        assert_eq!(*place, Some(TestPlace { path: "/w/orders/orders_test.go".into(), line: 7 }));
        #[cfg(not(unix))]
        let _ = place;
        assert_eq!(readings.len(), 8);
    }

    #[test]
    fn people_are_shown_what_the_events_printed() {
        let shown: String = OUTPUT.lines().take(4).map(|line| reader().shown(line)).collect();
        assert_eq!(shown, "broken/broken_test.go:5:28: declared and not used: y\nFAIL\texample.com/shop/broken [build failed]\n");
        assert_eq!(reader().shown("go: downloading x"), "go: downloading x\n");
    }

    #[test]
    fn tests_run_again_by_name() {
        let (table, three, adds) = (test("cart", "TestTable"), test("cart", "TestTable/a.b (c)"), test("cart", "TestAdds"));
        let again = |command: &str, tests: &[TestName]| command_for(command, tests);
        assert_eq!(again(TEST_ALL, std::slice::from_ref(&three)).as_deref(), Some(r#"go test -json ./... -run "^TestTable$/^a.b..c.$""#));
        let several = again(TEST_ALL, &[table, three, adds.clone()]).unwrap();
        assert_eq!(several, r#"go test -json ./... -run "^(TestAdds|TestTable)$""#);
        assert_eq!(again(&several, &[adds]).as_deref(), Some(r#"go test -json ./... -run "^TestAdds$""#), "in place of those named before");
        assert_eq!(again("go vet ./... && go test ./...", &[]), None);
    }
}
