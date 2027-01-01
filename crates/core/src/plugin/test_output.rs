//! What a plugin reads of the tests a command runs, from what the command prints.

use std::path::PathBuf;

use serde::{Deserialize, Serialize};

/// How a test ended.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum TestOutcome {
    Passed,
    Failed,
    /// Left out by the one who wrote it.
    Ignored,
}

/// A test, as its tool names it.
#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct TestName {
    /// What its tool runs it with others of: a package, a class, a file.
    pub group: String,
    pub name: String,
}

/// A line of a file, where a test failed.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct TestPlace {
    /// As the command printed it: from the folder it ran in, unless it is absolute.
    pub path: PathBuf,
    /// Counted from one.
    pub line: usize,
}

/// What a line of a command's output says of its tests.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum TestReading {
    /// This many more tests are about to run.
    Expected(usize),
    Ended { test: TestName, outcome: TestOutcome },
    /// What a failed test printed, which can come after the end of others.
    Details { test: TestName, text: String, place: Option<TestPlace> },
}

/// Reads the tests from a command's output. It only tells of tests: whether the command
/// succeeded is what its exit code says, whatever was read.
pub trait TestReader {
    /// What `line`, the next of the output, tells.
    fn read(&mut self, line: &str) -> Vec<TestReading>;

    /// What the lines read still tell, once the command ended and there are no more.
    fn end(&mut self) -> Vec<TestReading> {
        Vec::new()
    }

    /// What people are shown of `line`, its ending included: a tool may write for programs.
    fn shown(&self, line: &str) -> String {
        format!("{line}\n")
    }
}

/// Whether all a shell does with `command` is start one program with its arguments, so that
/// more can be added to them.
pub fn is_one_program(command: &str) -> bool {
    let mut quoted = false;
    let mut chars = command.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            '"' => quoted = !quoted,
            '`' | '\'' | '\n' => return false,
            '$' if chars.peek().is_some_and(|next| next.is_alphanumeric() || matches!(next, '_' | '{' | '(')) => return false,
            '|' | '&' | ';' | '<' | '>' | '#' if !quoted => return false,
            _ => {}
        }
    }
    !quoted
}

/// `command` without its argument `option`, and the value after it.
pub fn without_option(command: &str, option: &str) -> String {
    let Some((before, rest)) = command.split_once(&format!(" {option} ")) else {
        return command.to_string();
    };
    let value = match rest.strip_prefix('"') {
        Some(quoted) => quoted.find('"').map_or(rest.len(), |end| end + 2),
        None => rest.find(' ').unwrap_or(rest.len()),
    };
    format!("{before}{}", &rest[value..])
}

#[cfg(test)]
mod tests {
    use super::{is_one_program, without_option};

    #[test]
    fn a_command_line_is_one_program_unless_the_shell_has_more_to_do() {
        for one in ["cargo test -p shop", r#"go test ./... -run "^(TestA|TestB)$""#, r#"dotnet test "Shop & Co.sln""#, r#"go test -run "^TestA$/^one$""#] {
            assert!(is_one_program(one), "{one}");
        }
        for more in ["cargo test | tail", "npm install && npm test", "go test > out.txt", r#"npm test -- -t "$NAME""#, "cargo test `cat names`", "npm test -- -t 'a b'", r#"npm test "unclosed"#] {
            assert!(!is_one_program(more), "{more}");
        }
    }

    #[test]
    fn an_option_is_left_out_with_its_value() {
        assert_eq!(without_option(r#"dotnet test --filter "A|B" -c Debug"#, "--filter"), "dotnet test -c Debug");
        assert_eq!(without_option("dotnet test --filter A", "--filter"), "dotnet test");
        assert_eq!(without_option("dotnet test", "--filter"), "dotnet test");
    }
}
