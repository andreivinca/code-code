//! Running the project's tests, and how the runs stand.

use code_code_chat::test_runs::{self, described, last_lines};
use code_code_core::Ide;
use code_code_core::events::TestRunId;
use code_code_core::runtime::Model;
use code_code_core::workspace::{TestRun, TestsAgain, Workspace};
use serde_json::{Value, json};

use super::files::show;
use super::following::STARTED_BY;
use super::{Target, timeout, wait_until};
use crate::ToolArgs;
use crate::tools::defaults;

pub(super) async fn run_tests(ide: &Model<Ide>, target: &Target, args: &ToolArgs) -> anyhow::Result<Value> {
    let workspace = target.workspace()?;
    let asked_in = args.text(STARTED_BY).map(str::to_string);
    let asked = match args.text("again") {
        Some(id) => {
            let id = run_named(&workspace.read(), id)?;
            test_runs::start_again(ide, &workspace, id, &tests_again(args)?, asked_in).await?
        }
        None => test_runs::start(ide, &workspace, args.text("command"), asked_in).await?,
    };
    let mut answer = report(&workspace.read(), asked.id)?;
    answer["wakes_you"] = json!(asked.wakes);
    answer["kept_in"] = json!(asked.kept_in);
    Ok(answer)
}

/// Which tests of a run the call runs again.
fn tests_again(args: &ToolArgs) -> anyhow::Result<TestsAgain> {
    Ok(match args.text("test") {
        Some(name) => TestsAgain::Named(name.to_string()),
        None if args.boolean("failed", false)? => TestsAgain::Failed,
        None => TestsAgain::All,
    })
}

/// Show the details of a test in a tab: the one named, as the failed one of that name first.
pub(super) fn open_test(ide: &Model<Ide>, target: &Target, args: &ToolArgs) -> anyhow::Result<Value> {
    let (workspace, _) = show(ide, target)?;
    let name = args.required_text("test")?;
    let id = named(&workspace.read(), args)?;
    let test = {
        let workspace = workspace.read();
        let run = workspace.test_run(id).ok_or_else(|| anyhow::anyhow!("The test run is kept no more"))?;
        let found = run.failed().chain(run.cases()).find(|case| case.test.name == name);
        found.map(|case| case.test.clone()).ok_or_else(|| anyhow::anyhow!("The run has no test {name}"))?
    };
    target.editors(&workspace, |workspace| workspace.open_test(id, &test))?;
    Ok(json!({ "run_id": id.to_string(), "group": test.group, "test": test.name }))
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
    match args.text("run_id") {
        Some(id) => run_named(workspace, id),
        None => workspace.test_runs().last().map(TestRun::id).ok_or_else(no_such_run),
    }
}

fn run_named(workspace: &Workspace, id: &str) -> anyhow::Result<TestRunId> {
    workspace.test_runs().iter().map(TestRun::id).find(|run| run.to_string() == id).ok_or_else(no_such_run)
}

fn no_such_run() -> anyhow::Error {
    anyhow::anyhow!("There is no such test run here; list_test_runs has them")
}
