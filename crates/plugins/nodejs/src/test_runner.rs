//! The program a package's `test` script runs its tests with, as far as the plugin knows it:
//! what it needs to be told to name each test, and to run only some of them.

use std::path::Path;

use code_code_core::plugin::{TestListReader, TestName, TestReader, without_option};

use crate::test_output::{JestListReader, JestReader, MochaListReader, MochaReader, NodeTestReader, SEPARATOR, VitestListReader, VitestReader};

/// What starts the options that keep a runner waiting for changes.
const WATCH: [&str; 2] = ["--watch", "-w"];

/// The words after `vitest` that say how it runs.
const VITEST_MODES: [&str; 3] = ["run", "watch", "dev"];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TestRunner {
    Jest,
    Vitest,
    Mocha,
    /// Node.js's own, `node --test`.
    Node,
}

impl TestRunner {
    /// The one the command line `command` starts.
    pub fn of(command: &str) -> Option<Self> {
        let mut words = command.split_whitespace();
        words.clone().find_map(Self::named).or_else(|| words.any(|word| word == "--test").then_some(Self::Node))
    }

    /// The one whose program `word` is, in whatever folder.
    fn named(word: &str) -> Option<Self> {
        match word.rsplit(['/', '\\']).next().unwrap_or(word) {
            "jest" | "jest.js" => Some(Self::Jest),
            "vitest" | "vitest.mjs" => Some(Self::Vitest),
            "mocha" | "mocha.js" => Some(Self::Mocha),
            _ => None,
        }
    }

    /// The command that lists the tests `script`, which starts it, runs: for Jest only their
    /// files. `None` for Node.js, which lists nothing.
    pub fn list_command(self, script: &str) -> Option<String> {
        let mut words: Vec<&str> = script.split_whitespace().filter(|word| !WATCH.iter().any(|watch| word.starts_with(watch))).collect();
        match self {
            Self::Jest => words.push("--listTests"),
            Self::Mocha => words.extend(["--reporter", "spec", "--dry-run"]),
            Self::Vitest => {
                let mode = words.iter().position(|word| Self::named(word).is_some())? + 1;
                if words.get(mode).is_some_and(|word| VITEST_MODES.contains(word)) {
                    words.remove(mode);
                }
                words.insert(mode, "list");
            }
            Self::Node => return None,
        }
        Some(words.join(" "))
    }

    /// Reads what [`Self::list_command`] prints in the package's folder `dir`; `root` is as for
    /// [`Self::reader`].
    pub fn list_reader(self, root: &str, dir: &Path) -> Box<dyn TestListReader> {
        match self {
            Self::Jest => Box::new(JestListReader::new(dir)),
            Self::Vitest => Box::new(VitestListReader::default()),
            Self::Mocha | Self::Node => Box::new(MochaListReader::new(root)),
        }
    }

    /// Whether the groups of its tests are their files, and not their suites.
    pub fn groups_are_files(self) -> bool {
        matches!(self, Self::Jest | Self::Vitest)
    }

    /// The arguments that have it run only the tests in `file`.
    pub fn choosing_file(self, file: &str) -> String {
        match self {
            Self::Jest => format!("--runTestsByPath \"{file}\""),
            Self::Vitest | Self::Mocha | Self::Node => format!("\"{file}\""),
        }
    }

    /// The arguments with which it runs once and names each test.
    pub fn naming_args(self) -> &'static str {
        match self {
            Self::Jest => "--verbose",
            Self::Vitest => "--run --reporter=verbose",
            Self::Mocha | Self::Node => "",
        }
    }

    /// Whether arguments added after `script`, which starts it, still reach it: Node.js takes
    /// those after the first file it is given for files.
    pub fn takes_args_after(self, script: &str) -> bool {
        self != Self::Node || script.split_whitespace().last().is_some_and(|last| last.starts_with("--"))
    }

    /// Reads what `command` prints; `root` is what the tests in no suite are in, for the
    /// runners that do not name the files.
    pub fn reader(self, command: &str, root: &str) -> Box<dyn TestReader> {
        // Those not chosen are told of as skipped.
        let is_whole = !command.contains(" -t ");
        match self {
            Self::Jest => Box::new(JestReader::new(is_whole)),
            Self::Vitest => Box::new(VitestReader::new(is_whole)),
            Self::Mocha => Box::new(MochaReader::new(root)),
            Self::Node => Box::new(NodeTestReader::new(root)),
        }
    }

    /// `command` without the tests it names, and the arguments that have it run only `tests`.
    pub fn choosing(self, command: &str, tests: &[TestName], root: &str) -> (String, String) {
        let names = tests.iter().map(|test| match (self, test.group == root) {
            (Self::Mocha | Self::Node, false) => pattern_of(&format!("{}{SEPARATOR}{}", test.group, test.name)),
            _ => pattern_of(&test.name),
        });
        let pattern = format!("^({})$", names.collect::<Vec<_>>().join("|"));
        match self {
            Self::Jest => {
                let command = without_option(command, "-t");
                let files = match command.contains(" --runTestsByPath ") {
                    true => String::new(),
                    false => format!("--runTestsByPath {} ", files_of(tests)),
                };
                (command, format!("{files}-t \"{pattern}\""))
            }
            Self::Vitest => (without_option(command, "-t"), format!("{} -t \"{pattern}\"", files_of(tests))),
            Self::Mocha => (without_option(command, "-g"), format!("-g \"{pattern}\"")),
            Self::Node => (without_option(command, "--test-name-pattern"), format!("--test-name-pattern \"{pattern}\"")),
        }
    }
}

/// The files `tests` are in, each once.
fn files_of(tests: &[TestName]) -> String {
    let mut files: Vec<String> = tests.iter().map(|test| format!("\"{}\"", test.group)).collect();
    files.sort();
    files.dedup();
    files.join(" ")
}

/// A pattern the full name of the test `name` matches, its suites being told from it by a
/// space: of nothing a shell or a pattern has a use for, another character standing for any.
fn pattern_of(name: &str) -> String {
    let part = |part: &str| part.chars().map(|c| if c.is_alphanumeric() || matches!(c, '_' | '-' | ' ') { c } else { '.' }).collect::<String>();
    name.split(SEPARATOR).map(part).collect::<Vec<_>>().join(".{1,3}")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_runner_is_the_program_a_script_starts() {
        for (command, runner) in [
            ("jest --coverage", Some(TestRunner::Jest)),
            ("cross-env TZ=UTC node_modules/.bin/vitest run", Some(TestRunner::Vitest)),
            ("nyc mocha test/", Some(TestRunner::Mocha)),
            ("node --import tsx --test", Some(TestRunner::Node)),
            ("playwright test", None),
            ("eslint jest.config.js", None),
        ] {
            assert_eq!(TestRunner::of(command), runner, "{command}");
        }
    }

    #[test]
    fn only_some_tests_are_chosen_by_their_full_names() {
        let test = |group: &str, name: &str| TestName { group: group.into(), name: name.into() };
        let (command, args) = TestRunner::Jest.choosing(r#"npm test -- --verbose -t "^(old)$""#, &[test("app/[id].test.js", "cart > takes $1 (out)"), test("app/[id].test.js", "adds")], "web");
        assert_eq!(command, "npm test -- --verbose");
        assert_eq!(args, r#"--runTestsByPath "app/[id].test.js" -t "^(cart.{1,3}takes .1 .out.|adds)$""#);
        let (_, args) = TestRunner::Mocha.choosing("npm test", &[test("cart", "removing > one"), test("web", "stands alone")], "web");
        assert_eq!(args, r#"-g "^(cart.{1,3}removing.{1,3}one|stands alone)$""#);
    }

    #[test]
    fn the_tests_are_listed_as_the_script_runs_them_but_never_watched() {
        for (script, list) in [
            ("jest --config a.js --watchAll", Some("jest --config a.js --listTests")),
            ("vitest", Some("vitest list")),
            ("cross-env TZ=UTC vitest run --config a.ts", Some("cross-env TZ=UTC vitest list --config a.ts")),
            ("vitest --watch --config a.ts", Some("vitest list --config a.ts")),
            ("mocha test/ -w", Some("mocha test/ --reporter spec --dry-run")),
            ("node --test", None),
        ] {
            assert_eq!(TestRunner::of(script).unwrap().list_command(script).as_deref(), list, "{script}");
        }
    }
}
