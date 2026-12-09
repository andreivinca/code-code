//! Building, starting and stopping the startup projects, and choosing them.

use std::time::Instant;

use code_code_core::Ide;
use code_code_core::runtime::{self, Model};
use code_code_core::workspace::{BuildScope, RunState, Workspace};
use serde_json::{Value, json};

use super::{POLL, resolve, timeout};
use crate::ToolArgs;
use crate::reports;

pub(super) fn get_build_errors(ide: &Model<Ide>, args: &ToolArgs) -> anyhow::Result<Value> {
    let workspace = resolve(ide, args)?;
    Ok(reports::build_report(&workspace.read()))
}

pub(super) async fn build(ide: &Model<Ide>, args: &ToolArgs) -> anyhow::Result<Value> {
    let workspace = resolve(ide, args)?;
    let scope = match args.text("target") {
        Some(target) if target.eq_ignore_ascii_case("startup") => BuildScope::StartupProjects,
        _ => BuildScope::Solution,
    };
    workspace.update(|w| w.build(scope, args.flag("rebuild", false)))?;
    after_build(workspace, args).await
}

/// Start the startup projects, stopping what runs first when `restart` is set.
pub(super) async fn start(restart: bool, ide: &Model<Ide>, args: &ToolArgs) -> anyhow::Result<Value> {
    let workspace = resolve(ide, args)?;
    workspace.update(|w| {
        w.configure_startup(args.text("startup"), args.text("configuration"))?;
        if restart {
            w.stop();
        }
        w.start(args.flag("debug", false))
    })?;
    after_build(workspace, args).await
}

pub(super) fn stop(ide: &Model<Ide>, args: &ToolArgs) -> anyhow::Result<Value> {
    let workspace = resolve(ide, args)?;
    workspace.update(Workspace::stop);
    Ok(reports::build_report(&workspace.read()))
}

pub(super) fn set_startup(ide: &Model<Ide>, args: &ToolArgs) -> anyhow::Result<Value> {
    let workspace = resolve(ide, args)?;
    let (startup, configuration) = (args.text("startup"), args.text("configuration"));
    anyhow::ensure!(startup.is_some() || configuration.is_some(), "Give a startup and/or a configuration");
    workspace.update(|w| w.configure_startup(startup, configuration))?;
    Ok(reports::status_json(&workspace.read()))
}

pub(super) fn create_startup_configuration(ide: &Model<Ide>, args: &ToolArgs) -> anyhow::Result<Value> {
    let name = args.required_text("name")?;
    let projects = args.value("startup_projects").and_then(Value::as_array)
        .ok_or_else(|| anyhow::anyhow!("`startup_projects` must be an array of runnable project names or paths"))?;
    let projects: Vec<String> = projects.iter().map(|value| {
        value.as_str().filter(|name| !name.trim().is_empty()).map(str::to_string)
            .ok_or_else(|| anyhow::anyhow!("Every startup project must be a non-empty name or path"))
    }).collect::<anyhow::Result<_>>()?;
    let workspace = resolve(ide, args)?;
    let file = workspace.update(|w| w.create_startup_configuration(name, &projects, args.flag("select", true)))?;
    let mut result = reports::status_json(&workspace.read());
    result["created"] = json!(name.trim());
    result["launch_file"] = json!(file);
    Ok(result)
}

/// Report a build that was just started, after it ends unless the call says not to wait.
async fn after_build(workspace: Model<Workspace>, args: &ToolArgs) -> anyhow::Result<Value> {
    if !args.flag("wait", true) {
        return Ok(reports::status_json(&workspace.read()));
    }
    let timeout = timeout(args, 600);
    let deadline = Instant::now() + timeout;
    loop {
        runtime::sleep(POLL).await;
        if workspace.read().run_state() != RunState::Building {
            break;
        }
        if Instant::now() >= deadline {
            anyhow::bail!("Still building after {}s; check again with get_build_errors", timeout.as_secs());
        }
    }
    Ok(reports::build_report(&workspace.read()))
}
