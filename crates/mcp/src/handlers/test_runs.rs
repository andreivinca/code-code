//! Running the project's tests, and how the runs stand.

use code_code_chat::test_runs::{self, described, last_lines};
use code_code_core::Ide;
use code_code_core::events::TestRunId;
use code_code_core::runtime::Model;
use code_code_core::workspace::{TestRun, Workspace};
use serde_json::{Value, json};

use super::following::STARTED_BY;
use super::{Target, timeout, wait_until};
use crate::ToolArgs;
use crate::tools::defaults;

pub(super) async fn run_tests(ide: &Model<Ide>, target: &Target, args: &ToolArgs) -> anyhow::Result<Value> {
    let workspace = target.workspace()?;
    let asked = test_runs::start(ide, &workspace, args.text("command"), args.text(STARTED_BY).map(str::to_string)).await?;
    let mut answer = report(&workspace.read(), asked.id)?;
    answer["wakes_you"] = json!(asked.kept_in.is_some());
    answer["kept_in"] = json!(asked.kept_in);
    Ok(answer)
}

pub(super) fn list_test_runs(target: &Target) -> anyhow::Result<Value> {
    let workspace = target.workspace()?;
    let workspace = workspace.read();
    let runs: Vec<Value> = workspace.test_runs().iter().map(|run| {
        let run = described(run);
        let mut row = json!(run.progress);
        row["command"] = json!(run.command);
        row
    }).collect();
    Ok(json!({ "runs": runs, "commands": workspace.test_commands() }))
}

pub(super) async fn get_test_run(target: &Target, args: &ToolArgs) -> anyhow::Result<Value> {
    let workspace = target.workspace()?;
    let id = named(&workspace.read(), args)?;
    if args.boolean("wait", false)? {
        wait_until(timeout(args, defaults::TESTS_TIMEOUT), || workspace.read().test_run(id).is_none_or(|run| run.end().is_some())).await;
    }
    let workspace = workspace.read();
    let mut answer = report(&workspace, id)?;
    let lines = args.count("lines").unwrap_or(0);
    if lines > 0 {
        answer["output"] = json!(workspace.test_run(id).map(|run| last_lines(run.output(), lines)));
    }
    Ok(answer)
}

pub(super) fn stop_test_run(target: &Target, args: &ToolArgs) -> anyhow::Result<Value> {
    let workspace = target.workspace()?;
    let id = named(&workspace.read(), args)?;
    workspace.update(|workspace| workspace.stop_test_run(id))?;
    report(&workspace.read(), id)
}

fn report(workspace: &Workspace, id: TestRunId) -> anyhow::Result<Value> {
    let run = workspace.test_run(id).ok_or_else(|| anyhow::anyhow!("The test run is kept no more"))?;
    Ok(json!(described(run)))
}

/// The run the call names, else the one asked for last.
fn named(workspace: &Workspace, args: &ToolArgs) -> anyhow::Result<TestRunId> {
    let found = match args.text("run_id") {
        Some(id) => workspace.test_runs().iter().find(|run| run.id().to_string() == id),
        None => workspace.test_runs().last(),
    };
    found.map(TestRun::id).ok_or_else(|| anyhow::anyhow!("There is no such test run here; list_test_runs has them"))
}
