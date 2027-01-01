//! Running the project's tests, and how the runs stand.

use code_code_chat::test_runs::{self, described, last_lines};
use code_code_core::Ide;
use code_code_core::events::TestRunId;
use code_code_core::plugin::TestName;
use code_code_core::runtime::Model;
use code_code_core::workspace::{TestRun, TestSearchStage, TestsAgain, Workspace};
use serde_json::{Value, json};

use super::files::show;
use super::following::STARTED_BY;
use super::{Target, timeout, wait_until};
use crate::ToolArgs;
use crate::tools::defaults;

/// How many tests [`find_tests`] names when it is not asked for a group or a name.
const TESTS_NAMED: usize = 200;

pub(super) async fn run_tests(ide: &Model<Ide>, target: &Target, args: &ToolArgs) -> anyhow::Result<Value> {
    let workspace = target.workspace()?;
    let asked_in = args.text(STARTED_BY).map(str::to_string);
    let asked = match args.text("again") {
        Some(id) => {
            let id = run_named(&workspace.read(), id)?;
            test_runs::start_again(ide, &workspace, id, &tests_again(args)?, asked_in).await?
        }
        None => {
            let command = workspace.read().command_to_test(args.text("command"), args.text("group"), args.text("test"))?;
            test_runs::start(ide, &workspace, Some(&command), asked_in).await?
        }
    };
    let mut answer = report(&workspace.read(), asked.id)?;
    answer["wakes_you"] = json!(asked.wakes);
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

/// Find the project's tests without running them, unless they were found already.
pub(super) async fn find_tests(target: &Target, args: &ToolArgs) -> anyhow::Result<Value> {
    let workspace = target.workspace()?;
    let status = workspace.read().test_search_status();
    if args.boolean("refresh", false)? || status.is_none_or(|status| status.found.is_none()) {
        workspace.update(Workspace::find_tests)?;
    }
    let goes_on = || workspace.read().test_search_status().is_some_and(|status| status.stage.is_some());
    if args.boolean("wait", true)? {
        wait_until(timeout(args, defaults::TESTS_TIMEOUT), || !goes_on()).await;
    }
    Ok(tests_found(&workspace.read(), args.text("group"), args.text("match")))
}

/// The tests found in `workspace`, by their groups: only `group`, and only those whose names
/// have `part`, when given. Many are only counted, unless one of these is.
fn tests_found(workspace: &Workspace, group: Option<&str>, part: Option<&str>) -> Value {
    let status = workspace.test_search_status();
    let found = status.as_ref().and_then(|status| status.found.as_ref());
    let stage = match status.as_ref().and_then(|status| status.stage.as_ref()) {
        Some(TestSearchStage::Waiting(_)) => "queued",
        Some(TestSearchStage::Searching(_)) => "searching",
        None if found.is_some() => "found",
        None => "failed",
    };
    let names = group.is_some() || part.is_some() || found.is_some_and(|found| found.tests <= TESTS_NAMED);
    let groups = workspace.found_tests().iter().filter(|found| group.is_none_or(|group| found.name == group)).filter_map(|found| {
        let tests: Vec<&String> = found.tests.iter().filter(|test| part.is_none_or(|part| test.contains(part))).collect();
        let is_known = !found.tests.is_empty();
        let mut row = json!({ "group": found.name, "count": is_known.then_some(tests.len()) });
        if names && is_known {
            row["tests"] = json!(tests);
        }
        (part.is_none() || !tests.is_empty()).then_some(row)
    });
    json!({
        "state": stage,
        "found_at_ms": found.map(|found| found.at_ms),
        "count": found.map(|found| found.tests),
        "groups": groups.collect::<Vec<_>>(),
        "failure": status.as_ref().and_then(|status| status.failure.clone()),
    })
}

/// Show the details of a test in a tab: the one named, as the failed one of that name first,
/// else one that was found and is in no run.
pub(super) fn open_test(ide: &Model<Ide>, target: &Target, args: &ToolArgs) -> anyhow::Result<Value> {
    let (workspace, _) = show(ide, target)?;
    let name = args.required_text("test")?;
    let (id, test) = test_named(&workspace.read(), args, name)?;
    target.editors(&workspace, |workspace| workspace.open_test(id, &test))?;
    Ok(json!({ "run_id": id.map(|id| id.to_string()), "group": test.group, "test": test.name }))
}

/// The test `name` of the run the call names, else of the last one, else, with no run, of those
/// that were found.
fn test_named(workspace: &Workspace, args: &ToolArgs, name: &str) -> anyhow::Result<(Option<TestRunId>, TestName)> {
    if let Ok(id) = named(workspace, args) {
        let run = workspace.test_run(id).ok_or_else(|| anyhow::anyhow!("The test run is kept no more"))?;
        if let Some(case) = run.failed().chain(run.cases()).find(|case| case.test.name == name) {
            return Ok((Some(id), case.test.clone()));
        }
    }
    anyhow::ensure!(args.text("run_id").is_none(), "The run has no test {name}");
    let group = workspace.found_tests().iter().find(|group| group.tests.iter().any(|test| test == name));
    let group = group.ok_or_else(|| anyhow::anyhow!("No test {name} ran last or was found"))?;
    Ok((None, TestName { group: group.name.clone(), name: name.to_string() }))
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
