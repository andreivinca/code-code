//! The MCP tools, run on the engine's thread through the same methods every frontend uses.
//! `Tool` lists them; each has its handler here, grouped by what it acts on.

mod activity;
mod debugging;
mod editing;
mod explorer;
mod files;
mod git;
mod instructions;
mod projects;
mod run;
mod terminals;

use std::path::Path;
use std::rc::Rc;
use std::sync::LazyLock;
use std::time::{Duration, Instant};

use code_code_core::events::FrontendId;
use code_code_core::{Ide, paths};
use code_code_core::plugin::remote::{AgentTools, LocalFuture, RemoteMachine, RemoteWorkspace};
use code_code_core::runtime::{self, Model, WeakModel};
use code_code_core::workspace::Workspace;
use serde_json::Value;

use crate::tools::PluginTool;
use crate::{Tool, ToolArgs, ToolCall, ToolId, WindowTools};

/// How often a call that waits for the engine looks again.
const POLL: Duration = Duration::from_millis(300);

/// Who agents are to the workspaces: the editor their changes come from, so that
/// every window takes them as another's.
static AGENTS: LazyLock<FrontendId> = LazyLock::new(FrontendId::next);

/// Run `call` and answer it; failures are answers too, for the model to read. `window`
/// runs the tools of the window that shows the engine, when one does.
pub(crate) async fn run(ide: Model<Ide>, window: Option<Rc<dyn WindowTools>>, call: ToolCall) {
    let result = call_tool(&ide, window.as_deref(), call.tool, &call.args).await.map_err(|e| format!("{e:#}"));
    let _ = call.reply.send(result).await;
}

/// Runs the tools that code-codes of other machines call on this machine's projects.
pub(crate) struct RemoteCalls {
    ide: WeakModel<Ide>,
    plugin_tools: Vec<PluginTool>,
}

impl RemoteCalls {
    pub(crate) fn new(ide: &Model<Ide>, plugin_tools: Vec<PluginTool>) -> Self {
        Self { ide: ide.downgrade(), plugin_tools }
    }
}

impl AgentTools for RemoteCalls {
    fn call(&self, name: String, args: Value) -> LocalFuture<Result<Value, String>> {
        let tool = ToolId::find(&name, &self.plugin_tools);
        let ide = self.ide.upgrade();
        Box::pin(async move {
            let tool = tool.ok_or_else(|| format!("Unknown tool: {name}"))?;
            let ide = ide.ok_or_else(|| "code-code is closing".to_string())?;
            call_tool(&ide, None, tool, &ToolArgs::new(args)).await.map_err(|e| format!("{e:#}"))
        })
    }
}

async fn call_tool(ide: &Model<Ide>, window: Option<&dyn WindowTools>, tool: ToolId, args: &ToolArgs) -> anyhow::Result<Value> {
    if let Some((machine, args)) = machine_call(ide, &tool, args)? {
        return machine.call_tool(tool.name().to_string(), args).await;
    }
    if let Some((remote, args)) = remote_call(ide, &tool, args) {
        return remote.call_tool(tool.name().to_string(), args).await;
    }
    match tool {
        ToolId::Server(tool) => server_tool(ide, tool, args).await,
        ToolId::Plugin { kind, name } => run::plugin_tool(&kind, &name, ide, args),
        ToolId::Remote { kind, name } => projects::remote_plugin_tool(&kind, &name, ide, args).await,
        ToolId::Window(name) => window.ok_or_else(|| anyhow::anyhow!("No window shows code-code; {name} needs one"))?.call(&name, args),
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
        | Tool::ExecuteTerminalCommand | Tool::SendTerminalInput | Tool::PasteTerminalImage | Tool::RenameTerminal | Tool::SelectTerminalText
        | Tool::GetTerminalSelection | Tool::SetBottomPanelVisibility | Tool::MoveTerminal => {
            terminals::terminal_tool(tool, ide, args)
        }
        Tool::SetRunOptions => run::set_run_options(ide, args),
        Tool::OpenFile => files::open_file(ide, args),
        Tool::NavigateBack => files::navigate_history(true, ide, args),
        Tool::NavigateForward => files::navigate_history(false, ide, args),
        Tool::RevealInExplorer => files::reveal_in_explorer(ide, args),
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
        Tool::ReadFile => editing::read_file(ide, args),
        Tool::EditFile => editing::edit_file(ide, args),
        Tool::WriteFile => editing::write_file(ide, args),
        Tool::SaveFile => editing::save_file(ide, args),
        Tool::SaveAll => editing::save_all(ide, args),
        Tool::CloseFile => editing::close_file(ide, args),
        Tool::MoveFileTab => editing::move_file_tab(ide, args),
        Tool::SearchFiles => explorer::search_files(ide, args).await,
        Tool::ListFiles => explorer::list_files(ide, args),
        Tool::RunExplorerAction => explorer::run_explorer_action(ide, args),
        Tool::GetGitChanges => git::get_git_changes(ide, args).await,
        Tool::ListBranches => git::list_branches(ide, args).await,
        Tool::SwitchBranch => git::switch_branch(ide, args).await,
        Tool::CloseProject => projects::close_project(ide, args),
        Tool::MoveProject => projects::move_project(ide, args),
        Tool::ListMachines => Ok(projects::list_machines(ide)),
        Tool::RemoveMachine => projects::remove_machine(ide, args),
        Tool::WaitForEvents => activity::wait_for_events(ide, args).await,
        Tool::GetEditorContext => activity::get_editor_context(ide, args),
        Tool::GetAgentInstructions => instructions::get_agent_instructions(),
        Tool::OpenAgentInstructions => instructions::open_agent_instructions(ide),
    }
}

/// The machine a call names with `machine`, and the call's arguments as that machine
/// takes them; `None` for a call that names none.
fn machine_call(ide: &Model<Ide>, tool: &ToolId, args: &ToolArgs) -> anyhow::Result<Option<(Rc<dyn RemoteMachine>, Value)>> {
    let Some(name) = args.text("machine").filter(|_| tool.acts_on_project()) else { return Ok(None) };
    let machine = ide.read().machine(name).cloned().ok_or_else(|| anyhow::anyhow!("No machine {name} is added; list_machines lists them"))?;
    let mut args = args.all().as_object().cloned().unwrap_or_default();
    args.remove("machine");
    Ok(Some((machine, Value::Object(args))))
}

/// The workspace that runs a call for a remote project, and the call's arguments
/// with `project` as it names the project; `None` for this machine's projects.
fn remote_call(ide: &Model<Ide>, tool: &ToolId, args: &ToolArgs) -> Option<(Rc<dyn RemoteWorkspace>, Value)> {
    if !tool.acts_on_project() {
        return None;
    }
    let ide = ide.read();
    let ix = project_of_call(&ide, args)?;
    let project = &ide.projects()[ix];
    let remote = project.remote()?.clone();
    let mut args = args.all().as_object().cloned().unwrap_or_default();
    args.insert("project".into(), project.path().to_string_lossy().into());
    Some((remote, Value::Object(args)))
}

/// What `project` is for this machine's Lead: the left panel's terminal, in no project.
pub(crate) const LEAD: &str = "@lead";

/// The project a call acts on: the one `project` names; else, for a call with a
/// `path`, the project holding it, a remote one by its machine's spelling; else the
/// active one. `None` for [`LEAD`].
fn project_of_call(ide: &Ide, args: &ToolArgs) -> Option<usize> {
    match (args.text("project"), args.text("path")) {
        (Some(LEAD), _) => None,
        (None, Some(path)) => {
            ide.remote_project_for_path(path).or_else(|| ide.project_for_path(&paths::normalize(Path::new(path)), None).ok())
        }
        (project, _) => ide.project_index(project).ok(),
    }
}

/// The workspace of the project a call names (the active one when it names none), loaded
/// if needed; for [`LEAD`], that of this machine's Lead.
fn resolve(ide: &Model<Ide>, args: &ToolArgs) -> anyhow::Result<Model<Workspace>> {
    ide.update(|ide| match args.text("project") {
        Some(LEAD) => Ok(ide.lead_workspace()),
        project => ide.resolve(project),
    })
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
