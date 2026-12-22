//! Breakpoints, the debug state, stepping and watches.

use code_code_core::runtime::Model;
use code_code_core::workspace::{Step, Workspace};
use serde_json::{Value, json};

use super::{Target, timeout, wait_until};
use crate::ToolArgs;
use crate::reports;
use crate::tools::defaults;

pub(super) fn set_breakpoints(target: &Target, args: &ToolArgs) -> anyhow::Result<Value> {
    let workspace = target.workspace()?;
    let path = target.path(args, "path")?;
    let lines = args
        .value("lines")
        .and_then(Value::as_array)
        .ok_or_else(|| anyhow::anyhow!("`lines` is required: a list of 1-based line numbers"))?
        .iter()
        .map(|line| line.as_u64().map(|l| l as usize).ok_or_else(|| anyhow::anyhow!("Invalid line: {line}")))
        .collect::<anyhow::Result<Vec<_>>>()?;
    workspace.update(|w| w.set_breakpoints(&path, &lines))?;
    Ok(reports::breakpoints_json(&workspace.read()))
}

pub(super) fn list_breakpoints(target: &Target) -> anyhow::Result<Value> {
    let workspace = target.workspace()?;
    Ok(reports::breakpoints_json(&workspace.read()))
}

pub(super) async fn get_debug_state(target: &Target, args: &ToolArgs) -> anyhow::Result<Value> {
    let workspace = target.workspace()?;
    debug_state_when_settled(workspace, args, false).await
}

/// Let the paused app run on.
pub(super) async fn continue_debugging(target: &Target, args: &ToolArgs) -> anyhow::Result<Value> {
    resume(None, target, args).await
}

/// Continue, or take one step when `step` is given.
async fn resume(step: Option<Step>, target: &Target, args: &ToolArgs) -> anyhow::Result<Value> {
    let workspace = target.workspace()?;
    workspace.update(|w| w.continue_debugging(step))?;
    debug_state_when_settled(workspace, args, true).await
}

pub(super) async fn step(target: &Target, args: &ToolArgs) -> anyhow::Result<Value> {
    let step = match args.text("kind").unwrap_or("over") {
        "over" => Step::Over,
        "into" => Step::Into,
        "out" => Step::Out,
        other => anyhow::bail!("Unknown kind '{other}': over, into or out"),
    };
    resume(Some(step), target, args).await
}

pub(super) async fn pause(target: &Target, args: &ToolArgs) -> anyhow::Result<Value> {
    let workspace = target.workspace()?;
    workspace.update(Workspace::pause_debugging)?;
    debug_state_when_settled(workspace, args, true).await
}

pub(super) async fn evaluate(target: &Target, args: &ToolArgs) -> anyhow::Result<Value> {
    let workspace = target.workspace()?;
    let (frame, depth) = frame_and_depth(args);
    let evaluation = workspace.read().evaluate(args.required_text("expression")?, frame, depth)?;
    Ok(json!(evaluation.await?))
}

/// Watch an expression.
pub(super) async fn add_watch(target: &Target, args: &ToolArgs) -> anyhow::Result<Value> {
    change_watches(true, target, args).await
}

/// Stop watching an expression.
pub(super) async fn remove_watch(target: &Target, args: &ToolArgs) -> anyhow::Result<Value> {
    change_watches(false, target, args).await
}

/// Add (or remove) a watch expression; returns the watches as `get_watches` does.
async fn change_watches(add: bool, target: &Target, args: &ToolArgs) -> anyhow::Result<Value> {
    let workspace = target.workspace()?;
    let expression = args.required_text("expression")?;
    workspace.update(|w| {
        if add {
            w.add_watch(expression)
        } else {
            w.remove_watch(expression)
        }
    })?;
    get_watches(target, args).await
}

pub(super) async fn get_watches(target: &Target, args: &ToolArgs) -> anyhow::Result<Value> {
    let workspace = target.workspace()?;
    let (frame, depth) = frame_and_depth(args);
    let report = workspace.read().watches_report(frame, depth)?;
    Ok(reports::watches_json(&report.await))
}

/// The debug state once there is nothing to wait for (see `Workspace::debug_settled`)
/// or the timeout passed; at once when the call does not wait (`wait` by default).
async fn debug_state_when_settled(workspace: Model<Workspace>, args: &ToolArgs, wait: bool) -> anyhow::Result<Value> {
    let (frame, depth) = frame_and_depth(args);
    if args.boolean("wait", wait)? {
        wait_until(timeout(args, defaults::DEBUG_TIMEOUT), || workspace.read().debug_settled()).await;
    }
    let (status, watches, values) = {
        let workspace = workspace.read();
        (workspace.debug_status(), workspace.watches().to_vec(), workspace.frame_values(frame, depth)?)
    };
    Ok(reports::debug_state_json(&status, &watches, frame, values.await?))
}

/// The `frame` (0, the innermost, by default) and `depth` (1) arguments.
fn frame_and_depth(args: &ToolArgs) -> (usize, usize) {
    (args.count("frame").unwrap_or(0), args.count("depth").unwrap_or(1))
}
