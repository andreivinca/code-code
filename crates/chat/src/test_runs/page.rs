//! A project's tests for a page that shows them: as the workspace has them, and as a device
//! asks for them that shows projects without attaching their workspaces, the phone.

use code_code_core::Ide;
use code_code_core::events::TestRunId;
use code_code_core::plugin::TestName;
use code_code_core::runtime::Model;
use code_code_core::state::{AddedTestCommands, TestCommandChange};
use code_code_core::workspace::{FoundSummary, TestRunSummary, TestSearchStatus, TestsAgain, TestsAsked, Workspace, WorkspaceState};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use super::TestsOn;

/// What the code-code of a project is called with to answer a [`TestsQuestion`]. Agents are not
/// told of it: they have tools that say the same in fewer words.
pub const PROJECT_TESTS: &str = "project_tests";

/// The MCP tools that run tests where a workspace is, that choose the machine they run on and the
/// command, and that delete what a run left on a test machine.
const RUN_TESTS: &str = "run_tests";
const CHOOSE_TEST_MACHINE: &str = "choose_test_machine";
const CHOOSE_TEST_COMMAND: &str = "choose_test_command";
const REMOVE_TEST_COMMAND: &str = "remove_test_command";
const DELETE_TEST_COPY: &str = "delete_test_copy";

/// What is known of a project's tests, without the tests themselves.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct ProjectTests {
    /// The runs asked for, the oldest first.
    pub runs: Vec<TestRunSummary>,
    /// The commands the project's plugin knows to run its tests, the usual one first.
    pub commands: Vec<String>,
    /// Those the user added, and the one chosen.
    pub added: AddedTestCommands,
    /// The test machine they run on, by its name from the project's; `None` for that one.
    pub machine: Option<String>,
    /// What is known of the tests before they run; `None` when only running them tells.
    pub search: Option<TestSearchStatus>,
}

/// What a device asks of a project's tests.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum TestsQuestion {
    /// Answers a [`TestsPage`].
    Page,
    /// Answers the tests of run `id` that ended, from the one numbered `from` on.
    Tests { id: TestRunId, from: usize },
    /// Answers the groups of the tests the last search found.
    Found,
    /// Answers the report of `test`: as it ended in run `id`, or last when `None`.
    Report { id: Option<TestRunId>, test: TestName },
    /// Answers a part of what run or search `id` printed, from the byte numbered `from` on.
    Output { id: TestRunId, from: usize },
    /// End the search for the tests.
    StopFinding,
}

/// What a page with a project's tests shows before it asks for the tests themselves.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct TestsPage {
    pub tests: ProjectTests,
    /// The test machines the tests can run on: the name of each from the project's machine, and
    /// what people call it.
    pub machines: Vec<(String, String)>,
}

/// A call of a tool on the machine a project is on: the tool, and what it is called with besides
/// the project.
pub type ToolCall = (&'static str, Value);

impl ProjectTests {
    /// What `workspace` knows of its project's tests.
    pub fn of(workspace: &dyn WorkspaceState) -> Self {
        Self {
            runs: workspace.test_runs_shown(),
            commands: workspace.test_commands_shown(),
            added: workspace.added_test_commands_shown(),
            machine: workspace.test_machine_shown(),
            search: workspace.test_search_shown(),
        }
    }

    /// The command that runs the tests: the one chosen, else the project's usual one.
    pub fn command(&self) -> Option<&str> {
        self.added.chosen.as_ref().or(self.commands.first()).map(String::as_str)
    }

    /// Whether there is something to show: runs, or a command for one.
    pub fn are_any(&self) -> bool {
        self.command().is_some() || !self.runs.is_empty()
    }

    /// The tests found, as their lists are headed.
    pub fn found(&self) -> Option<&FoundSummary> {
        self.search.as_ref()?.found.as_ref()
    }
}

/// What `workspace` answers to `question`.
pub fn answer(ide: &Model<Ide>, workspace: &Model<Workspace>, question: TestsQuestion) -> anyhow::Result<Value> {
    Ok(match question {
        TestsQuestion::Page => json!(TestsPage { tests: ProjectTests::of(&*workspace.read()), machines: ide.read().test_machines_of(None) }),
        TestsQuestion::Tests { id, from } => json!(workspace.read().tests_since(id, from)?),
        TestsQuestion::Found => json!(workspace.read().found_tests()),
        TestsQuestion::Report { id, test } => json!(workspace.read().test_report(id, &test)?),
        TestsQuestion::Output { id, from } => json!(workspace.read().test_output_part(id, from)?),
        TestsQuestion::StopFinding => {
            workspace.update(Workspace::stop_finding_tests);
            Value::Null
        }
    })
}

/// Runs the tests `asked` for.
pub fn running(asked: TestsAsked) -> ToolCall {
    let args = match asked {
        TestsAsked::Again(id, TestsAgain::All) => json!({ "again": id.to_string() }),
        TestsAsked::Again(id, TestsAgain::Failed) => json!({ "again": id.to_string(), "failed": true }),
        TestsAsked::Again(id, TestsAgain::Named(name)) => json!({ "again": id.to_string(), "test": name }),
        TestsAsked::Of { command, group, test } => json!({ "command": command, "group": group, "test": test }),
    };
    (RUN_TESTS, args)
}

/// Has the tests run on `machine` from now on, a test machine by its name from the project's; on
/// the project's own for `None`.
pub fn choosing_machine(machine: Option<&str>) -> ToolCall {
    (CHOOSE_TEST_MACHINE, json!({ "on": TestsOn::name(machine) }))
}

/// Deletes the copy of the project that the test machine `machine` keeps, by its name from the
/// project's.
pub fn deleting_copy(machine: &str) -> ToolCall {
    (DELETE_TEST_COPY, json!({ "on": machine }))
}

/// Carries out `change` on the commands that test the project.
pub fn changing_commands(change: TestCommandChange) -> ToolCall {
    match change {
        TestCommandChange::Choose { command, replaces } => (CHOOSE_TEST_COMMAND, json!({ "command": command, "replaces": replaces })),
        TestCommandChange::Remove(command) => (REMOVE_TEST_COMMAND, json!({ "command": command })),
    }
}
