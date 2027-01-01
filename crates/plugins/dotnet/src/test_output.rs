//! The tests in what `dotnet test` printed, of either test platform: VSTest's console logger,
//! or Microsoft.Testing.Platform, which the `global.json` of newer solutions chooses. Test
//! projects run at the same time, so their lines mix.
//!
//! ```text
//! Test run for /w/Shop.Tests/bin/Debug/net10.0/Shop.Tests.dll (.NETCoreApp,Version=v10.0)
//!   Passed Shop.Tests.CartTests.Adds [7 ms]
//!   Failed Shop.Tests.CartTests.Removes [38 ms]
//!   Error Message:
//!    Assert.Equal() Failure: Values differ
//!   Stack Trace:
//!      at Shop.Tests.CartTests.Removes() in /w/Shop.Tests/Cart.cs:line 5
//! Test Run Failed.
//! ```
//!
//! ```text
//! failed Shop.Tests.CartTests.Removes (15ms)
//!   from /w/Shop.Tests/bin/Debug/net10.0/Shop.Tests.dll (net10.0|x64)
//!   Assert.Equal() Failure: Values differ
//!     at Shop.Tests.CartTests.Removes() in /w/Shop.Tests/Cart.cs:5
//! ```

use std::path::{Path, PathBuf};

use code_code_core::plugin::{TestName, TestOutcome, TestPlace, TestReader, TestReading, is_one_program, without_option};
use serde_json::Value;

/// What the tests are in that say no class, while several test projects run: MSTest's.
const NO_CLASS: &str = "Other tests";

/// What VSTest says a result with, and how it ended.
const RESULTS: [(&str, TestOutcome); 3] = [("  Passed ", TestOutcome::Passed), ("  Failed ", TestOutcome::Failed), ("  Skipped ", TestOutcome::Ignored)];

/// The same of Microsoft.Testing.Platform.
const PLATFORM_RESULTS: [(&str, TestOutcome); 3] = [("passed ", TestOutcome::Passed), ("failed ", TestOutcome::Failed), ("skipped ", TestOutcome::Ignored)];

/// What the file names of assemblies end with, and the names of classes do not.
const ASSEMBLY_ENDINGS: [&str; 2] = [".dll", ".exe"];

/// The lines of other test projects that can come between those of a failed test.
const NOISE: [&str; 3] = ["[xUnit.net ", "Test run for ", "A total of "];

/// The program that runs a solution's tests.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TestPlatform {
    VsTest,
    /// Microsoft.Testing.Platform.
    Testing,
}

impl TestPlatform {
    /// The one the `global.json` nearest to `dir` chooses.
    pub fn of(dir: &Path) -> Self {
        let text = dir.ancestors().find_map(|dir| std::fs::read_to_string(dir.join("global.json")).ok());
        let chosen = text.and_then(|text| serde_json::from_str::<Value>(&text).ok());
        match chosen.as_ref().and_then(|json| json["test"]["runner"].as_str()) {
            Some("Microsoft.Testing.Platform") => Self::Testing,
            _ => Self::VsTest,
        }
    }

    /// The command line that runs all the tests of `solution`, a solution or project file of
    /// the folder it runs in, naming each.
    pub fn command(self, solution: &str, configuration: &str) -> String {
        let kind = if solution.ends_with("proj") {
            "--project"
        } else {
            "--solution"
        };
        match self {
            // NUnit names its tests without their class unless asked.
            Self::VsTest => format!("dotnet test \"{solution}\" -c \"{configuration}\" --logger \"console;verbosity=normal\" -- NUnit.DisplayName=FullName"),
            Self::Testing => format!("dotnet test {kind} \"{solution}\" -c \"{configuration}\" --output Detailed"),
        }
    }
}

#[derive(Default)]
pub struct DotNetTestReader {
    /// The assemblies whose tests VSTest ran.
    assemblies: Vec<String>,
    /// The test being told of: VSTest's that failed, or any of the other platform's.
    told: Option<Told>,
}

/// A test, and what was said of it after its name.
struct Told {
    name: String,
    outcome: TestOutcome,
    /// Whether how it ended was told.
    is_known: bool,
    lines: Vec<String>,
}

impl TestReader for DotNetTestReader {
    fn read(&mut self, line: &str) -> Vec<TestReading> {
        if let Some(assembly) = line.strip_prefix("Test run for ").and_then(assembly) {
            self.assemblies.push(assembly);
        }
        if NOISE.iter().any(|start| line.starts_with(start)) {
            return Vec::new();
        }
        if let Some((name, outcome)) = result(line, &RESULTS, (" [", ']')) {
            let mut readings = self.end_told();
            readings.push(TestReading::Ended { test: self.test(name, None), outcome });
            if outcome == TestOutcome::Failed {
                self.told = Some(Told { name: name.to_string(), outcome, is_known: true, lines: Vec::new() });
            }
            return readings;
        }
        if let Some((name, outcome)) = result(line, &PLATFORM_RESULTS, (" (", ')')) {
            let readings = self.end_told();
            self.told = Some(Told { name: name.to_string(), outcome, is_known: false, lines: Vec::new() });
            return readings;
        }
        let Some(told) = &mut self.told else {
            return Vec::new();
        };
        // What an assertion says is not indented by VSTest, which ends the run with a line.
        let is_over = match told.is_known {
            true => line.starts_with("Test Run ") || line.starts_with("Total tests: "),
            false => !line.is_empty() && !line.starts_with(' '),
        };
        if is_over {
            return self.end_told();
        }
        told.lines.push(line.to_string());
        Vec::new()
    }

    fn end(&mut self) -> Vec<TestReading> {
        self.end_told()
    }
}

impl DotNetTestReader {
    /// Nothing more is said of the test told of.
    fn end_told(&mut self) -> Vec<TestReading> {
        let Some(told) = self.told.take() else {
            return Vec::new();
        };
        let from = told.lines.iter().find_map(|line| line.strip_prefix("  from ").and_then(assembly));
        let test = self.test(&told.name, from);
        let mut readings = Vec::new();
        if !told.is_known {
            readings.push(TestReading::Ended { test: test.clone(), outcome: told.outcome });
        }
        if told.outcome == TestOutcome::Failed {
            let lines: Vec<&str> = told.lines.iter().filter(|line| !line.starts_with("  from ")).map(|line| line.strip_prefix("  ").unwrap_or(line)).collect();
            let text = lines.join("\n").trim_matches('\n').to_string();
            readings.push(TestReading::Details { test, place: place(&text), text });
        }
        readings
    }

    /// The test a result names: in its class, when it says it, else in the assembly `from`.
    fn test(&self, name: &str, from: Option<String>) -> TestName {
        if let Some((class, method)) = in_class(name) {
            return TestName { group: class.to_string(), name: method.to_string() };
        }
        let only = match self.assemblies.as_slice() {
            [assembly] => Some(assembly.clone()),
            _ => None,
        };
        TestName { group: from.or(only).unwrap_or_else(|| NO_CLASS.to_string()), name: name.to_string() }
    }
}

/// The name and the outcome `line` tells with one of `results`, without the time at its end,
/// which `time` opens and closes.
fn result<'a>(line: &'a str, results: &[(&str, TestOutcome)], time: (&str, char)) -> Option<(&'a str, TestOutcome)> {
    let (name, outcome) = results.iter().find_map(|(start, outcome)| Some((line.strip_prefix(start)?, *outcome)))?;
    let untimed = name.strip_suffix(time.1).and_then(|name| name.rsplit_once(time.0)).filter(|(_, took)| took.ends_with('s'));
    Some((untimed.map_or(name, |(name, _)| name), outcome))
}

/// The file of the assembly at the start of `text`: of `/w/bin/Shop.Tests.dll (net10.0|x64)`,
/// `Shop.Tests.dll`.
fn assembly(text: &str) -> Option<String> {
    let (path, _) = text.rsplit_once(" (")?;
    path.rsplit(['/', '\\']).next().map(str::to_string)
}

/// The class and the method of `name`, with the method's arguments: of `Shop.CartTests.Adds(a: 1.5)`,
/// `Shop.CartTests` and `Adds(a: 1.5)`. `None` for a name that says no class.
fn in_class(name: &str) -> Option<(&str, &str)> {
    let method = name.find('(').unwrap_or(name.len());
    let full = &name[..method];
    let dot = full.rfind('.').filter(|_| !full.contains(' '))?;
    Some((&name[..dot], &name[dot + 1..]))
}

/// The first line of the solution's own code in the stack trace `text` holds.
fn place(text: &str) -> Option<TestPlace> {
    text.lines().find_map(|line| {
        let (_, at) = line.trim_start().strip_prefix("at ")?.rsplit_once(" in ")?;
        let (path, line) = at.rsplit_once(':')?;
        // Where packages say their code was when they were built.
        let is_ours = !path.starts_with("/_/");
        let line = line.trim_start_matches("line ").parse().ok()?;
        is_ours.then(|| TestPlace { path: PathBuf::from(path), line })
    })
}

/// The `dotnet test` command line that runs only `tests` of those `command` did, each with all
/// the arguments it is given, in place of those it named; `None` when `command` is not one, or
/// runs on Microsoft.Testing.Platform, where each framework names tests its own way.
pub fn command_for(command: &str, tests: &[TestName]) -> Option<String> {
    if !command.starts_with("dotnet test") || !is_one_program(command) || command.contains(" --output ") {
        return None;
    }
    let filters: Option<Vec<String>> = tests.iter().map(filter).collect();
    let mut filters = filters?;
    filters.sort();
    filters.dedup();
    let command = without_option(command, "--filter");
    let (before, settings) = match command.split_once(" -- ") {
        Some((before, settings)) => (before, format!(" -- {settings}")),
        None => (command.as_str(), String::new()),
    };
    Some(format!("{before} --filter \"{}\"{settings}", filters.join("|")))
}

/// What `--filter` knows `test` by; `None` for a name it takes as more than a name.
fn filter(test: &TestName) -> Option<String> {
    let is_plain = |name: &str| !name.is_empty() && name.chars().all(|c| c.is_alphanumeric() || matches!(c, '_' | '.' | '+'));
    let method = test.name.split('(').next()?.trim_end();
    if !is_plain(method) {
        return None;
    }
    let is_in_class = is_plain(&test.group) && !ASSEMBLY_ENDINGS.iter().any(|ending| test.group.ends_with(ending));
    Some(match (is_in_class, test.name.contains('(')) {
        (true, _) => format!("FullyQualifiedName={}.{method}", test.group),
        // MSTest's `Name` has the arguments too, which the filter would take for its own.
        (false, true) => format!("FullyQualifiedName~.{method}"),
        (false, false) => format!("Name={method}"),
    })
}

#[cfg(test)]
mod tests {
    use code_code_core::plugin::{TestName, TestOutcome, TestPlace, TestReader as _, TestReading};

    use super::{DotNetTestReader, TestPlatform, command_for};

    /// What .NET 10 printed of an xUnit and an MSTest project, most of the stack traces left out.
    const VSTEST: &str = r#"  Determining projects to restore...
Test run for /w/Shop.Units/bin/Debug/net10.0/Shop.Units.dll (.NETCoreApp,Version=v10.0)
Test run for /w/Shop.Tests/bin/Debug/net10.0/Shop.Tests.dll (.NETCoreApp,Version=v10.0)
A total of 1 test files matched the specified pattern.
  Passed Adds [10 ms]
  Skipped Slow
  Passed Table (1) [< 1 ms]
  Failed Table (2) [< 1 ms]
  Error Message:
   Assert.AreEqual failed. Expected:<1>. Actual:<2>.
  Stack Trace:
     at Microsoft.VisualStudio.TestTools.UnitTesting.Assert.AreEqual[T](T expected) in /_/src/Assertions/Assert.AreEqual.cs:line 665
   at Shop.Units.CartTests.Table(Int32 a) in /w/Shop.Units/Cart.cs:line 7

Test Run Failed.
Total tests: 4
     Passed: 2
     Failed: 1
    Skipped: 1
 Total time: 1.0166 Seconds
[xUnit.net 00:00:00.35]     Shop.Tests.CartTests.Removes [FAIL]
  Failed Shop.Tests.CartTests.Removes [< 1 ms]
  Error Message:
   Assert.Equal() Failure: Values differ
[xUnit.net 00:00:00.36]   Finished:    Shop.Tests
Expected: 1
Actual:   2
  Stack Trace:
     at Shop.Tests.CartTests.Removes() in /w/Shop.Tests/Cart.cs:line 5
  Standard Output Messages:
 printed by the test


  Passed Shop.Tests.CartTests.Table(a: 1, b: "a.b(c)") [1 ms]

Test Run Failed.
"#;

    /// What .NET 10 printed with Microsoft.Testing.Platform chosen.
    const PLATFORM: &str = r#"Running tests from /w/M/bin/Debug/net10.0/M.dll (net10.0|x64)
skipped Shop.Tests.CartTests.Slow
  needs a server
  from /w/M/bin/Debug/net10.0/M.dll (net10.0|x64)
failed Removes (15ms)
  from /w/M/bin/Debug/net10.0/M.dll (net10.0|x64)
  Assert.Equal() Failure: Values differ
  Expected: 1
    at Shop.Tests.CartTests.Removes() in /w/M/Cart.cs:5
passed Shop.Tests.CartTests.Adds (0ms)
  from /w/M/bin/Debug/net10.0/M.dll (net10.0|x64)
/w/M/bin/Debug/net10.0/M.dll (net10.0|x64) failed with 1 error(s) (357ms)

Test run summary: Failed!
  total: 3
  failed: 1
"#;

    fn test(group: &str, name: &str) -> TestName {
        TestName { group: group.into(), name: name.into() }
    }

    fn ended(group: &str, name: &str, outcome: TestOutcome) -> TestReading {
        TestReading::Ended { test: test(group, name), outcome }
    }

    fn details(group: &str, name: &str, text: &str, path: &str, line: usize) -> TestReading {
        TestReading::Details { test: test(group, name), text: text.into(), place: Some(TestPlace { path: path.into(), line }) }
    }

    fn read(output: &str) -> Vec<TestReading> {
        let mut reader = DotNetTestReader::default();
        let mut readings: Vec<TestReading> = output.lines().flat_map(|line| reader.read(line)).collect();
        readings.extend(reader.end());
        readings
    }

    #[test]
    fn reads_the_tests_of_projects_that_run_at_once() {
        let table = "Error Message:\n Assert.AreEqual failed. Expected:<1>. Actual:<2>.\nStack Trace:\n   at Microsoft.VisualStudio.TestTools.UnitTesting.Assert.AreEqual[T](T expected) in /_/src/Assertions/Assert.AreEqual.cs:line 665\n at Shop.Units.CartTests.Table(Int32 a) in /w/Shop.Units/Cart.cs:line 7";
        let removes = "Error Message:\n Assert.Equal() Failure: Values differ\nExpected: 1\nActual:   2\nStack Trace:\n   at Shop.Tests.CartTests.Removes() in /w/Shop.Tests/Cart.cs:line 5\nStandard Output Messages:\n printed by the test";
        assert_eq!(read(VSTEST), [
            ended("Other tests", "Adds", TestOutcome::Passed),
            ended("Other tests", "Slow", TestOutcome::Ignored),
            ended("Other tests", "Table (1)", TestOutcome::Passed),
            ended("Other tests", "Table (2)", TestOutcome::Failed),
            details("Other tests", "Table (2)", table, "/w/Shop.Units/Cart.cs", 7),
            ended("Shop.Tests.CartTests", "Removes", TestOutcome::Failed),
            details("Shop.Tests.CartTests", "Removes", removes, "/w/Shop.Tests/Cart.cs", 5),
            ended("Shop.Tests.CartTests", "Table(a: 1, b: \"a.b(c)\")", TestOutcome::Passed),
        ]);
    }

    #[test]
    fn tests_that_say_no_class_are_in_the_only_assembly() {
        let output = "Test run for C:\\w\\Shop.Units.dll (.NETCoreApp,Version=v10.0)\n  Passed Adds [10 ms]";
        assert_eq!(read(output), [ended("Shop.Units.dll", "Adds", TestOutcome::Passed)]);
    }

    #[test]
    fn reads_the_tests_of_the_newer_platform() {
        assert_eq!(read(PLATFORM), [
            ended("Shop.Tests.CartTests", "Slow", TestOutcome::Ignored),
            ended("M.dll", "Removes", TestOutcome::Failed),
            details("M.dll", "Removes", "Assert.Equal() Failure: Values differ\nExpected: 1\n  at Shop.Tests.CartTests.Removes() in /w/M/Cart.cs:5", "/w/M/Cart.cs", 5),
            ended("Shop.Tests.CartTests", "Adds", TestOutcome::Passed),
        ]);
    }

    #[test]
    fn tests_run_again_by_name_before_the_settings() {
        let all = TestPlatform::VsTest.command("Shop.slnx", "Debug");
        let tests = [test("Shop.Tests.CartTests", "Table(a: 1, b: \"x\")"), test("Shop.Units.dll", "Table (2)"), test("Shop.Tests.CartTests", "Adds")];
        let several = command_for(&all, &tests).unwrap();
        assert_eq!(
            several,
            r#"dotnet test "Shop.slnx" -c "Debug" --logger "console;verbosity=normal" --filter "FullyQualifiedName=Shop.Tests.CartTests.Adds|FullyQualifiedName=Shop.Tests.CartTests.Table|FullyQualifiedName~.Table" -- NUnit.DisplayName=FullName"#
        );
        let one = command_for(&several, &tests[2..]).unwrap();
        assert!(one.contains(r#" --filter "FullyQualifiedName=Shop.Tests.CartTests.Adds" -- "#) && !one.contains("Table"), "{one}");
        assert_eq!(command_for("dotnet test", &[test("Shop.CartTests", "adds two numbers")]), None);
        assert_eq!(command_for(&TestPlatform::Testing.command("Shop.slnx", "Debug"), &tests), None);
    }

    #[test]
    fn the_nearest_global_json_chooses_the_platform() {
        let dir = std::env::temp_dir().join(format!("code-code-test-platform-{}", std::process::id()));
        std::fs::create_dir_all(dir.join("src")).unwrap();
        std::fs::write(dir.join("global.json"), r#"{ "sdk": { "version": "10.0.100" }, "test": { "runner": "Microsoft.Testing.Platform" } }"#).unwrap();
        assert_eq!(TestPlatform::of(&dir.join("src")), TestPlatform::Testing);
        std::fs::write(dir.join("src").join("global.json"), "{}").unwrap();
        assert_eq!(TestPlatform::of(&dir.join("src")), TestPlatform::VsTest);
        std::fs::remove_dir_all(dir).unwrap();
    }
}
