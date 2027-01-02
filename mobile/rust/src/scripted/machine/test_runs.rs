//! The tests of the scripted project, as its code-code answers what the phone asks of them: a
//! run ends one test more each time it is looked at.

use std::path::Path;

use anyhow::{Context as _, Result};
use code_code_chat::test_runs::{ProjectTests, TestsPage, TestsQuestion};
use code_code_core::events::TestRunId;
use code_code_core::plugin::{TestGroup, TestName, TestOutcome, TestPlace, TestSearchNeeds};
use code_code_core::state::TestCommandChange;
use code_code_core::workspace::{FoundSummary, TestCounts, TestEnding, TestOutputPart, TestReport, TestRow, TestRunEnd, TestRunState, TestRunSummary, TestSearchStatus};
use serde_json::{Value, json};

use super::CHANGED;

/// The command that tests the project unless the user adds another.
const COMMAND: &str = "cargo test";

/// The test machine the project's machine reaches.
const TEST_MACHINE: &str = "bench";

/// The tests of the project, by their groups, in the order they run.
const TESTS: [(&str, &[&str]); 2] = [("api", &["login::refuses_a_wrong_password", "session::expires", "session::is_renewed"]), ("storage", &["reads_what_it_wrote", "survives_a_restart"])];

/// The one that fails, and what it prints.
const FAILS: &str = "session::expires";
const DETAILS: &str = "assertion failed: session.expired(later)";

/// When the tests were found and the runs ended, in milliseconds since the Unix epoch.
const AT_MS: i64 = 1_767_348_000_000;

#[derive(Default)]
pub(super) struct ScriptedTests {
    tests: ProjectTests,
    /// The tests of each run, in the order of the runs.
    asked: Vec<Vec<TestName>>,
    has_found: bool,
}

impl ScriptedTests {
    /// What the tool `name` answers for `args`; `None` when it is not one of the tests'.
    pub(super) fn tool(&mut self, name: &str, args: &Value) -> Option<Result<Value>> {
        let text = |key: &str| args[key].as_str().map(str::to_string);
        Some(match name {
            "run_tests" => self.run(text("again"), args["failed"] == true, text("group"), text("test")),
            "stop_test_run" => self.stop(args["run_id"].as_str().unwrap_or_default()),
            "find_tests" => {
                self.has_found = true;
                Ok(Value::Null)
            }
            "choose_test_machine" => {
                self.tests.machine = text("on").filter(|on| on == TEST_MACHINE);
                Ok(Value::Null)
            }
            "delete_test_copy" => {
                self.tests.runs.iter_mut().filter(|run| run.on == text("on")).for_each(|run| run.leaves_copy = false);
                Ok(Value::Null)
            }
            "choose_test_command" => self.change(TestCommandChange::Choose { command: text("command").unwrap_or_default(), replaces: text("replaces") }),
            "remove_test_command" => self.change(TestCommandChange::Remove(text("command").unwrap_or_default())),
            _ => return None,
        })
    }

    /// The answer to `question`, of the tests of the project in `dir`.
    pub(super) fn answer(&mut self, question: TestsQuestion, dir: &Path) -> Result<Value> {
        Ok(match question {
            TestsQuestion::Page => {
                self.go_on();
                json!(TestsPage { tests: self.known(), machines: vec![(TEST_MACHINE.into(), "Bench".into())] })
            }
            TestsQuestion::Tests { id, from } => json!(self.ended(id)?.skip(from).collect::<Vec<_>>()),
            TestsQuestion::Found => json!(found()),
            TestsQuestion::Report { id, test } => {
                let of_run = |ix: &usize| self.ended(self.tests.runs[*ix].id).is_ok_and(|mut rows| rows.any(|row| row.test == test));
                let ran = (0..self.asked.len()).rev().filter(|ix| id.is_none_or(|id| self.tests.runs[*ix].id == id)).find(of_run);
                let ending = ran.map(|ix| ending(self.tests.runs[ix].id, &test, dir));
                json!(TestReport { test, ending, runs_alone: true })
            }
            TestsQuestion::Output { id, from } => {
                let lines = self.ended(id)?.map(|row| format!("test {} ... {}\n", row.test.name, if row.outcome == TestOutcome::Failed {
                    "FAILED"
                } else {
                    "ok"
                }));
                let text = format!("   Compiling api v0.1.0\n{}", lines.collect::<String>());
                json!(TestOutputPart { from, text: text[from..].to_string(), kept_from: 0 })
            }
            TestsQuestion::StopFinding => Value::Null,
        })
    }

    /// The commands that test the project, and the one chosen.
    fn change(&mut self, change: TestCommandChange) -> Result<Value> {
        self.tests.added.change(change, &[COMMAND.into()])?;
        Ok(Value::Null)
    }

    fn known(&self) -> ProjectTests {
        let count = TESTS.iter().map(|(_, tests)| tests.len()).sum();
        let found = self.has_found.then_some(FoundSummary { at_ms: AT_MS, tests: count, groups: TESTS.len(), lacks_tests: false, runs_single_tests: true, runs_groups: true });
        let search = TestSearchStatus { needs: TestSearchNeeds::Build, stage: None, failure: None, found, output: None };
        ProjectTests { commands: vec![COMMAND.into()], search: Some(search), ..self.tests.clone() }
    }

    fn run(&mut self, again: Option<String>, failed: bool, group: Option<String>, test: Option<String>) -> Result<Value> {
        let all = found().into_iter().flat_map(|group| group.tests.into_iter().map(move |name| TestName { group: group.name.clone(), name }));
        let asked = all.filter(|one| group.as_ref().is_none_or(|group| *group == one.group) && test.as_ref().is_none_or(|test| *test == one.name) && (!failed || one.name == FAILS)).collect();
        let command = match &again {
            Some(id) => self.at(id)?.command.clone(),
            None => self.tests.added.chosen.clone().unwrap_or_else(|| COMMAND.into()),
        };
        self.tests.runs.push(TestRunSummary {
            id: TestRunId::next(),
            command,
            on: self.tests.machine.clone(),
            state: TestRunState::Running,
            before: 0,
            counts: TestCounts::default(),
            expected: 0,
            ended_at_ms: None,
            took_ms: None,
            starting: None,
            runs_single_tests: true,
            has_output: true,
            leaves_copy: false,
        });
        self.asked.push(asked);
        Ok(Value::Null)
    }

    fn stop(&mut self, id: &str) -> Result<Value> {
        self.at(id)?.state = TestRunState::Ended(TestRunEnd::Stopped);
        Ok(Value::Null)
    }

    fn at(&mut self, id: &str) -> Result<&mut TestRunSummary> {
        self.tests.runs.iter_mut().find(|run| run.id.to_string() == id).context("no such run")
    }

    /// End one test more of each run that goes on.
    fn go_on(&mut self) {
        for (run, asked) in self.tests.runs.iter_mut().zip(&self.asked).filter(|(run, _)| !run.state.has_ended()) {
            match asked.get(run.counts.ended()).map(|test| test.name == FAILS) {
                Some(true) => run.counts.failed += 1,
                Some(false) => run.counts.passed += 1,
                None => {}
            }
            run.expected = asked.len();
            if run.counts.ended() == asked.len() {
                let end = match run.counts.failed {
                    0 => TestRunEnd::Passed,
                    _ => TestRunEnd::Failed(Some(101)),
                };
                (run.state, run.ended_at_ms, run.took_ms, run.leaves_copy) = (TestRunState::Ended(end), Some(AT_MS), Some(4000), run.on.is_some());
            }
        }
    }

    /// The tests of run `id` that ended.
    fn ended(&self, id: TestRunId) -> Result<impl Iterator<Item = TestRow>> {
        let ix = self.tests.runs.iter().position(|run| run.id == id).context("no such run")?;
        let ended = self.asked[ix].iter().take(self.tests.runs[ix].counts.ended());
        Ok(ended.map(|test| TestRow { test: test.clone(), outcome: outcome(test) }))
    }
}

fn found() -> Vec<TestGroup> {
    TESTS.iter().map(|(name, tests)| TestGroup { name: name.to_string(), tests: tests.iter().map(|test| test.to_string()).collect() }).collect()
}

fn outcome(test: &TestName) -> TestOutcome {
    match test.name == FAILS {
        true => TestOutcome::Failed,
        false => TestOutcome::Passed,
    }
}

/// How `test` of the project in `dir` ended in `run`.
fn ending(run: TestRunId, test: &TestName, dir: &Path) -> TestEnding {
    match outcome(test) {
        TestOutcome::Failed => TestEnding { run, outcome: TestOutcome::Failed, details: DETAILS.into(), place: Some(TestPlace { path: dir.join(CHANGED), line: 9 }) },
        outcome => TestEnding { run, outcome, details: String::new(), place: None },
    }
}
