//! The MCP tools, run on the engine's thread through the same methods every frontend uses.
//! `Tool` lists them; each has its handler here, grouped by what it acts on.

mod debugging;
mod files;
mod projects;
mod run;
mod terminals;

use std::time::{Duration, Instant};

use code_code_core::Ide;
use code_code_core::runtime::{self, Model};
use code_code_core::workspace::Workspace;
use serde_json::Value;

use crate::{Tool, ToolArgs, ToolCall, ToolId};

/// How often a call that waits for the engine looks again.
const POLL: Duration = Duration::from_millis(300);

/// Run `call` and answer it; failures are answers too, for the model to read.
pub(crate) async fn run(ide: Model<Ide>, call: ToolCall) {
    let result = call_tool(&ide, call.tool, &call.args).await.map_err(|e| format!("{e:#}"));
    let _ = call.reply.send(result).await;
}

async fn call_tool(ide: &Model<Ide>, tool: ToolId, args: &ToolArgs) -> anyhow::Result<Value> {
    match tool {
        ToolId::Server(tool) => server_tool(ide, tool, args).await,
        ToolId::Plugin { kind, name } => run::plugin_tool(&kind, &name, ide, args),
    }
}

async fn server_tool(ide: &Model<Ide>, tool: Tool, args: &ToolArgs) -> anyhow::Result<Value> {
    match tool {
        Tool::ListProjects => Ok(projects::list_projects(ide)),
        Tool::GetStatus => projects::get_status(ide, args),
        Tool::GetBuildErrors => run::get_build_errors(ide, args),
        Tool::Build => run::build(ide, args).await,
        Tool::Start => run::start(false, ide, args).await,
        Tool::Restart => run::start(true, ide, args).await,
        Tool::Stop => run::stop(ide, args),
        Tool::GetTerminalOutput => terminals::get_terminal_output(ide, args),
        Tool::ListTerminals | Tool::OpenTerminal | Tool::SelectTerminal | Tool::CloseTerminal
        | Tool::ExecuteTerminalCommand | Tool::SendTerminalInput | Tool::RenameTerminal | Tool::SelectTerminalText
        | Tool::GetTerminalSelection | Tool::SetBottomPanelVisibility => {
            terminals::terminal_tool(tool, ide, args)
        }
        Tool::SetRunOptions => run::set_run_options(ide, args),
        Tool::OpenFile => files::open_file(ide, args),
        Tool::NavigateBack => files::navigate_history(true, ide, args),
        Tool::NavigateForward => files::navigate_history(false, ide, args),
        Tool::OpenProject => projects::open_project(ide, args),
        Tool::ListWorktrees => projects::list_worktrees(ide, args),
        Tool::SwitchWorktree => projects::switch_worktree(ide, args),
        Tool::SetBreakpoints => debugging::set_breakpoints(ide, args),
        Tool::ListBreakpoints => debugging::list_breakpoints(ide, args),
        Tool::GetDebugState => debugging::get_debug_state(ide, args).await,
        Tool::Continue => debugging::continue_debugging(None, ide, args).await,
        Tool::Step => debugging::step(ide, args).await,
        Tool::Pause => debugging::pause(ide, args).await,
        Tool::Evaluate => debugging::evaluate(ide, args).await,
        Tool::AddWatch => debugging::change_watches(true, ide, args).await,
        Tool::RemoveWatch => debugging::change_watches(false, ide, args).await,
        Tool::GetWatches => debugging::get_watches(ide, args).await,
        Tool::CreateFile => files::create(false, ide, args),
        Tool::CreateFolder => files::create(true, ide, args),
        Tool::Rename => files::rename(ide, args),
        Tool::Move => files::move_path(ide, args),
        Tool::CopyFile => files::copy_file(ide, args),
        Tool::Delete => files::delete(ide, args),
        Tool::GoToDefinition => files::go_to_definition(ide, args).await,
    }
}

/// The workspace of the project a call names (the active one when it names none), loaded if needed.
fn resolve(ide: &Model<Ide>, args: &ToolArgs) -> anyhow::Result<Model<Workspace>> {
    ide.update(|ide| ide.resolve(args.text("project")))
}

/// Wait until `done` says so or `timeout` passes, looking every [`POLL`]; whether it is done.
async fn wait_until(timeout: Duration, mut done: impl FnMut() -> bool) -> bool {
    let deadline = Instant::now() + timeout;
    while Instant::now() < deadline {
        if done() {
            return true;
        }
        runtime::sleep(POLL).await;
    }
    done()
}

/// The `timeout_seconds` argument, else `default` seconds.
fn timeout(args: &ToolArgs, default: u64) -> Duration {
    Duration::from_secs(args.number("timeout_seconds").unwrap_or(default))
}
