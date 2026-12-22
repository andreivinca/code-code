//! Building, starting and stopping what the project starts, choosing it, and the
//! tools its plugin adds.

use code_code_core::runtime::{self, Model};
use code_code_core::plugin::BuildScope;
use code_code_core::workspace::{RunState, Workspace, WorkspaceState as _};
use serde_json::Value;

use super::{POLL, Target, timeout, wait_until};
use crate::ToolArgs;
use crate::reports;
use crate::tools::defaults;

pub(super) fn get_build_errors(target: &Target, args: &ToolArgs) -> anyhow::Result<Value> {
    let workspace = target.workspace()?;
    build_report(&workspace.read(), args)
}

pub(super) async fn build(target: &Target, args: &ToolArgs) -> anyhow::Result<Value> {
    let workspace = target.workspace()?;
    let scope = match args.text("target") {
        Some(target) if target.eq_ignore_ascii_case("startup") => BuildScope::Startup,
        _ => BuildScope::All,
    };
    let rebuild = args.boolean("rebuild", false)?;
    workspace.update(|w| w.build(scope, rebuild))?;
    after_build(workspace, args).await
}

/// Build what the project starts, then start it (F5).
pub(super) async fn start(target: &Target, args: &ToolArgs) -> anyhow::Result<Value> {
    start_apps(false, target, args).await
}

/// Stop what runs, then build what the project starts and start it again.
pub(super) async fn restart(target: &Target, args: &ToolArgs) -> anyhow::Result<Value> {
    start_apps(true, target, args).await
}

/// Start what the project starts, stopping what runs first when `restart` is set.
async fn start_apps(restart: bool, target: &Target, args: &ToolArgs) -> anyhow::Result<Value> {
    let workspace = target.workspace()?;
    let options = args.run_options()?;
    let debug = args.boolean("debug", false)?;
    workspace.update(|w| {
        w.select_run_options(&options)?;
        let result = if restart {
            w.restart_with(debug)
        } else {
            w.start(debug)
        };
        if debug && result.is_ok() {
            w.remember_debug_owner(target.editor());
        }
        result
    })?;
    after_build(workspace, args).await
}

pub(super) fn stop(target: &Target, args: &ToolArgs) -> anyhow::Result<Value> {
    let workspace = target.workspace()?;
    workspace.update(Workspace::stop);
    build_report(&workspace.read(), args)
}

pub(super) fn set_run_options(target: &Target, args: &ToolArgs) -> anyhow::Result<Value> {
    let workspace = target.workspace()?;
    let options = args.run_options()?;
    anyhow::ensure!(!options.is_empty(), "Give the run options to choose, by section");
    workspace.update(|w| w.select_run_options(&options))?;
    Ok(reports::status_json(&workspace.read()))
}

/// A tool of the plugin of `kind`, on a project of that kind; its result joins the project's status.
pub(super) fn plugin_tool(kind: &str, name: &str, target: &Target, args: &ToolArgs) -> anyhow::Result<Value> {
    let workspace = target.workspace()?;
    {
        let w = workspace.read();
        let project = w.project().ok_or_else(|| anyhow::anyhow!("No project is open"))?;
        anyhow::ensure!(project.kind() == kind, "{name} works on {kind} projects, and this one is a {} project", project.kind());
        for path in project.model().agent_tool_paths(name, args.all())? {
            target.ensure_names(&path)?;
        }
    }
    let created = workspace.update(|w| w.call_agent_tool(name, args.all()))?;
    let mut result = reports::status_json(&workspace.read());
    if let (Value::Object(result), Value::Object(created)) = (&mut result, created) {
        result.extend(created);
    }
    Ok(result)
}

/// Report a build that was just started, after it ends unless the call says not to wait.
/// The first look comes one [`POLL`] after the build started, and that wait is part of the timeout.
async fn after_build(workspace: Model<Workspace>, args: &ToolArgs) -> anyhow::Result<Value> {
    if !args.boolean("wait", true)? {
        return Ok(reports::status_json(&workspace.read()));
    }
    let timeout = timeout(args, defaults::BUILD_TIMEOUT);
    runtime::sleep(POLL).await;
    let built = wait_until(timeout.saturating_sub(POLL), || workspace.read().run_state() != RunState::Building).await;
    anyhow::ensure!(built, "Still building after {}s; check again with get_build_errors", timeout.as_secs());
    build_report(&workspace.read(), args)
}

/// The build report, listing the diagnostics the call asks for: those of its
/// `severity` (default all), `max_diagnostics` of them at most.
fn build_report(workspace: &Workspace, args: &ToolArgs) -> anyhow::Result<Value> {
    let severity = reports::Severity::named(args.text("severity").unwrap_or("all"))?;
    Ok(reports::build_json(workspace, severity, args.count("max_diagnostics").unwrap_or(defaults::BUILD_DIAGNOSTICS)))
}
