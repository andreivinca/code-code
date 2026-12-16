//! The MCP tools, run on the engine's thread through the same methods every frontend uses.
//! `Tool` lists them; each has its handler here, grouped by what it acts on.

mod activity;
mod artifacts;
mod chat;
mod clipboard;
mod debugging;
mod diagnostics;
mod editing;
mod explorer;
mod files;
mod git;
mod instructions;
mod projects;
mod refactoring;
mod run;
mod symbols;
mod target;
mod terminals;
mod views;

use std::rc::Rc;
use std::sync::LazyLock;
use std::time::{Duration, Instant};

use code_code_core::events::FrontendId;
use code_code_core::Ide;
use code_code_core::plugin::remote::{AgentTools, LocalFuture, RemoteMachine, RemoteWorkspace};
use code_code_core::runtime::{self, Model, WeakModel};
use serde_json::Value;

use crate::caller::Origin;
use crate::tools::PluginTool;
use crate::{Tool, ToolArgs, ToolCall, ToolId, WindowTools};

use target::{Target, path_and_workspace, project_of_call, resolve, shown_project};

/// How often a call that waits for the engine looks again.
const POLL: Duration = Duration::from_millis(300);

/// Who agents are to the workspaces: the editor their changes come from, so that
/// every window takes them as another's.
static AGENTS: LazyLock<FrontendId> = LazyLock::new(FrontendId::next);

/// Run `call` and answer it; failures are answers too, for the model to read. `window`
/// runs the tools of the window that shows the engine, when one does.
pub(crate) async fn run(ide: Model<Ide>, window: Option<Rc<dyn WindowTools>>, call: ToolCall) {
    let args = from_caller(&ide.read(), &call.tool, call.args, &call.origin);
    let result = call_tool(&ide, window.as_deref(), call.tool, &args).await.map_err(|e| format!("{e:#}"));
    let _ = call.reply.send(result).await;
}

/// `args` of a call of `tool` from `origin`, acting on the project of this machine its
/// caller works for ([`Origin::project`]) when they name no project, path or machine: an
/// agent of a project's chat works for that project, so its calls act on it, not on the
/// one shown. A tool that defaults to the caller's thread gets it when they name none.
fn from_caller(ide: &Ide, tool: &ToolId, args: ToolArgs, origin: &Origin) -> ToolArgs {
    let args = with_callers_thread(tool, args, origin);
    if ["project", "path", "machine"].iter().any(|key| args.text(key).is_some()) {
        return args;
    }
    let Some(ix) = origin.project(ide) else {
        return args;
    };
    let Some(mut named) = args.all().as_object().cloned() else {
        return args;
    };
    named.insert("project".into(), ide.projects()[ix].path().to_string_lossy().into());
    ToolArgs::new(Value::Object(named))
}

/// `args` of a call of `tool` with `thread` the caller's, when the tool defaults to it
/// ([`Tool::defaults_to_callers_thread`]) and they name none.
fn with_callers_thread(tool: &ToolId, args: ToolArgs, origin: &Origin) -> ToolArgs {
    let defaults = matches!(tool, ToolId::Server(tool) if tool.defaults_to_callers_thread());
    let Some(thread) = origin.thread.as_ref().filter(|_| defaults && args.text("thread").is_none()) else {
        return args;
    };
    let mut named = args.all().as_object().cloned().unwrap_or_default();
    named.insert("thread".into(), thread.clone().into());
    ToolArgs::new(Value::Object(named))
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
    if let Some((remote, args)) = remote_call(ide, &tool, args)? {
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
        Tool::Start => run::start(ide, args).await,
        Tool::Restart => run::restart(ide, args).await,
        Tool::Stop => run::stop(ide, args),
        Tool::GetTerminalOutput => terminals::get_terminal_output(ide, args),
        Tool::ListTerminals => terminals::list_terminals(ide, args),
        Tool::OpenTerminal => terminals::open_terminal(ide, args),
        Tool::SelectTerminal => terminals::select_terminal(ide, args),
        Tool::CloseTerminal => terminals::close_terminal(ide, args),
        Tool::ExecuteTerminalCommand => terminals::execute_terminal_command(ide, args),
        Tool::SendTerminalInput => terminals::send_terminal_input(ide, args),
        Tool::PasteTerminalImage => terminals::paste_terminal_image(ide, args),
        Tool::RenameTerminal => terminals::rename_terminal(ide, args),
        Tool::MoveTerminal => terminals::move_terminal(ide, args),
        Tool::SelectTerminalText => terminals::select_terminal_text(ide, args),
        Tool::GetTerminalSelection => terminals::get_terminal_selection(ide, args),
        Tool::SetBottomPanelVisibility => terminals::set_bottom_panel_visibility(ide, args),
        Tool::SetRunOptions => run::set_run_options(ide, args),
        Tool::OpenFile => files::open_file(ide, args),
        Tool::NavigateBack => files::navigate_back(ide, args),
        Tool::NavigateForward => files::navigate_forward(ide, args),
        Tool::RevealInExplorer => files::reveal_in_explorer(ide, args),
        Tool::OpenProject => projects::open_project(ide, args),
        Tool::ListWorktrees => projects::list_worktrees(ide, args),
        Tool::SwitchWorktree => projects::switch_worktree(ide, args),
        Tool::SetBreakpoints => debugging::set_breakpoints(ide, args),
        Tool::ListBreakpoints => debugging::list_breakpoints(ide, args),
        Tool::GetDebugState => debugging::get_debug_state(ide, args).await,
        Tool::Continue => debugging::continue_debugging(ide, args).await,
        Tool::Step => debugging::step(ide, args).await,
        Tool::Pause => debugging::pause(ide, args).await,
        Tool::Evaluate => debugging::evaluate(ide, args).await,
        Tool::AddWatch => debugging::add_watch(ide, args).await,
        Tool::RemoveWatch => debugging::remove_watch(ide, args).await,
        Tool::GetWatches => debugging::get_watches(ide, args).await,
        Tool::CreateFile => files::create_file(ide, args),
        Tool::CreateFolder => files::create_folder(ide, args),
        Tool::Rename => files::rename(ide, args),
        Tool::Move => files::move_path(ide, args),
        Tool::CopyFile => files::copy_file(ide, args),
        Tool::Delete => files::delete(ide, args),
        Tool::GoToDefinition => files::go_to_definition(ide, args).await,
        Tool::GoToImplementation => files::go_to_implementation(ide, args).await,
        Tool::FindReferences => files::find_references(ide, args).await,
        Tool::GetFileOutline => symbols::get_file_outline(ide, args).await,
        Tool::GetHover => symbols::get_hover(ide, args).await,
        Tool::SearchSymbols => symbols::search_symbols(ide, args).await,
        Tool::GetSymbol => symbols::get_symbol(ide, args).await,
        Tool::EditSymbol => symbols::edit_symbol(ide, args).await,
        Tool::RenameSymbol => refactoring::rename_symbol(ide, args).await,
        Tool::GetCodeActions => refactoring::get_code_actions(ide, args).await,
        Tool::ApplyCodeAction => refactoring::apply_code_action(ide, args).await,
        Tool::GetDiagnostics => diagnostics::get_diagnostics(ide, args).await,
        Tool::ReadFile => editing::read_file(ide, args),
        Tool::EditFile => editing::edit_file(ide, args),
        Tool::WriteFile => editing::write_file(ide, args),
        Tool::SaveFile => editing::save_file(ide, args),
        Tool::SaveAll => editing::save_all(ide, args),
        Tool::CloseFile => editing::close_file(ide, args),
        Tool::ReloadFile => editing::reload_file(ide, args),
        Tool::MoveFileTab => editing::move_file_tab(ide, args),
        Tool::SetFileView => editing::set_file_view(ide, args),
        Tool::SearchFiles => explorer::search_files(ide, args).await,
        Tool::ListFiles => explorer::list_files(ide, args),
        Tool::RunExplorerAction => explorer::run_explorer_action(ide, args),
        Tool::GetGitChanges => git::get_git_changes(ide, args).await,
        Tool::RevertGitChanges => git::revert_git_changes(ide, args).await,
        Tool::ListBranches => git::list_branches(ide, args).await,
        Tool::SwitchBranch => git::switch_branch(ide, args).await,
        Tool::CloseProject => projects::close_project(ide, args).await,
        Tool::MoveProject => projects::move_project(ide, args),
        Tool::ListMachines => Ok(projects::list_machines(ide)),
        Tool::RemoveMachine => projects::remove_machine(ide, args),
        Tool::WaitForEvents => activity::wait_for_events(ide, args).await,
        Tool::GetEditorContext => activity::get_editor_context(ide, args),
        Tool::GetAgentInstructions => instructions::get_agent_instructions(),
        Tool::OpenAgentInstructions => instructions::open_agent_instructions(ide),
        Tool::ListChatThreads => chat::list_chat_threads(ide, args).await,
        Tool::SendChatMessage => chat::send_chat_message(ide, args).await,
        Tool::GetChatThread => chat::get_chat_thread(ide, args).await,
        Tool::StopChat => chat::stop_chat(ide, args).await,
        Tool::SetChatThread => chat::set_chat_thread(ide, args).await,
        Tool::ListChatModels => chat::list_chat_models(args).await,
        Tool::AnswerChatRequest => chat::answer_chat_request(ide, args).await,
        Tool::ManageChatQueue => chat::manage_chat_queue(ide, args).await,
        Tool::RetryChatTurn => chat::retry_chat_turn(ide, args).await,
        Tool::GetChatAgentInfo => chat::get_chat_agent_info(ide, args).await,
        Tool::ListProjectForms => Ok(projects::list_project_forms(ide)),
        Tool::TestProjectForm => projects::test_project_form(ide, args).await,
        Tool::CreateProject => projects::create_project(ide, args),
        Tool::EditProject => projects::edit_project(ide, args),
        Tool::GetTree => views::get_tree(ide, args).await,
        Tool::RefreshTree => views::refresh_tree(ide, args).await,
        Tool::RunTreeAction => views::run_tree_action(ide, args).await,
        Tool::OpenQuery => views::open_query(ide, args),
        Tool::RunQuery => views::run_query(ide, args).await,
        Tool::CancelQuery => views::cancel_query(ide, args),
        Tool::ListQueryContexts => views::list_query_contexts(ide, args).await,
        Tool::SetQueryContext => views::set_query_context(ide, args),
        Tool::GetQueryCompletions => views::get_query_completions(ide, args).await,
        Tool::ListViews => views::list_views(ide, args),
        Tool::GetView => views::get_view(ide, args),
        Tool::EditView => views::edit_view(ide, args),
        Tool::GetViewChanges => views::get_view_changes(ide, args),
        Tool::ApplyViewChanges => views::apply_view_changes(ide, args).await,
        Tool::RefreshView => views::refresh_view(ide, args).await,
        Tool::SelectView => views::select_view(ide, args),
        Tool::CloseView => views::close_view(ide, args),
        Tool::ExportView => views::export_view(ide, args).await,
        Tool::PublishArtifact => artifacts::publish_artifact(ide, args),
        Tool::ListArtifacts => artifacts::list_artifacts(ide, args),
        Tool::GetArtifact => artifacts::get_artifact(ide, args),
        Tool::CopyToClipboard => clipboard::copy_to_clipboard(ide, args),
    }
}

/// The machine a call names with `machine`, and the call's arguments as that machine
/// takes them; `None` for a call that names none.
fn machine_call(ide: &Model<Ide>, tool: &ToolId, args: &ToolArgs) -> anyhow::Result<Option<(Rc<dyn RemoteMachine>, Value)>> {
    let Some(name) = args.text("machine").filter(|_| tool.runs_on_machine()) else {
        return Ok(None);
    };
    let machine = ide.read().machine(name).cloned().ok_or_else(|| anyhow::anyhow!("No machine {name} is added; list_machines lists them"))?;
    let mut args = args.all().as_object().cloned().unwrap_or_default();
    args.remove("machine");
    Ok(Some((machine, Value::Object(args))))
}

/// The workspace that runs a call for a remote project, and the call's arguments
/// with `project` as it names the project; `None` for this machine's projects. Fails
/// when the call's `path` is in projects of several machines.
fn remote_call(ide: &Model<Ide>, tool: &ToolId, args: &ToolArgs) -> anyhow::Result<Option<(Rc<dyn RemoteWorkspace>, Value)>> {
    if !tool.acts_on_project() {
        return Ok(None);
    }
    let ide = ide.read();
    let Some(ix) = project_of_call(&ide, args)? else {
        return Ok(None);
    };
    let project = &ide.projects()[ix];
    let Some(remote) = project.remote().cloned() else {
        return Ok(None);
    };
    let mut args = args.all().as_object().cloned().unwrap_or_default();
    args.insert("project".into(), project.path().to_string_lossy().into());
    Ok(Some((remote, Value::Object(args))))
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

#[cfg(test)]
mod tests {
    use std::cell::Ref;
    use std::path::PathBuf;
    use std::rc::Rc;

    use code_code_core::Ide;
    use code_code_core::events::{FrontendId, WorkspaceId};
    use code_code_core::plugin::Plugins;
    use code_code_core::plugin::remote::{Connection, LocalFuture, RemoteProject, RemoteProjectInfo, RemoteWorkspace};
    use code_code_core::plugin::view::{Form, FormValues};
    use code_code_core::runtime::{self, Model};
    use code_code_core::workspace::{Command, Pending, WorkspaceState};
    use serde_json::{Value, json};

    use super::{call_tool, from_caller};
    use crate::caller::Origin;
    use crate::{Tool, ToolArgs, ToolId};

    /// A project's workspace on the machine `0`, which answers a tool call with that
    /// machine's name.
    struct OnMachine(&'static str, WorkspaceId);

    impl RemoteWorkspace for OnMachine {
        fn id(&self) -> WorkspaceId {
            self.1
        }

        fn location(&self) -> String {
            self.0.to_string()
        }

        fn state(&self) -> Ref<'_, dyn WorkspaceState> {
            unreachable!("the test reads no workspace")
        }

        fn send(&self, _: Command) -> Pending {
            unreachable!("the test sends no command")
        }

        fn frontend(&self) -> Option<FrontendId> {
            None
        }

        fn connection(&self) -> Connection {
            Connection::Online
        }

        fn connect(&self) {}

        fn disconnect(&self) {}

        fn saved(&self) -> Value {
            Value::Null
        }

        fn call_tool(&self, _: String, _: Value) -> LocalFuture<anyhow::Result<Value>> {
            let machine = self.0;
            Box::pin(async move { Ok(json!({ "ran_on": machine })) })
        }

        fn open_project(&self, _: PathBuf) -> LocalFuture<anyhow::Result<RemoteProject>> {
            unreachable!("the test opens no project")
        }

        fn edit_form(&self) -> LocalFuture<anyhow::Result<Form>> {
            unreachable!("the test edits no project")
        }

        fn edit(&self, _: FormValues) -> LocalFuture<anyhow::Result<()>> {
            unreachable!("the test edits no project")
        }
    }

    /// Project `path` of `machine`.
    fn project(machine: &'static str, path: &str) -> RemoteProject {
        let info = RemoteProjectInfo { name: "project".into(), path: path.into(), dir: path.into(), kind: "folder".into(), detail: String::new() };
        RemoteProject { info, workspace: Rc::new(OnMachine(machine, WorkspaceId::next())) }
    }

    /// Where `write_file` of `path`, naming no project, runs.
    fn write_file(ide: &Model<Ide>, path: &str) -> anyhow::Result<Value> {
        let args = ToolArgs::new(json!({ "path": path, "text": "example" }));
        runtime::block_on(call_tool(ide, None, ToolId::Server(Tool::WriteFile), &args))
    }

    #[test]
    fn a_path_in_projects_of_several_machines_needs_the_call_to_say_which() {
        let ide = Ide::in_memory(Plugins::new(Vec::new(), Vec::new()));
        let projects = vec![project("alpha", "/src/project"), project("beta", "/src/project"), project("beta", "/src/beta-only")];
        ide.update(|ide| ide.add_remote_projects("sample", projects)).unwrap();
        assert_eq!(ide.read().active(), Some(0));
        let ambiguous = write_file(&ide, "/src/project/main.rs").unwrap_err().to_string();
        assert!(ambiguous.contains("alpha") && ambiguous.contains("beta"), "{ambiguous}");
        assert_eq!(write_file(&ide, "/src/beta-only/main.rs").unwrap(), json!({ "ran_on": "beta" }));
        ide.update(|ide| ide.move_project(2, 0));
        assert!(write_file(&ide, "/src/project/main.rs").is_err());
        assert_eq!(write_file(&ide, "/src/beta-only/main.rs").unwrap(), json!({ "ran_on": "beta" }));
    }

    #[test]
    fn a_call_from_a_projects_folder_acts_on_that_project() {
        let root = std::env::temp_dir().join(format!("code-code-caller-{}", std::process::id()));
        let (chat, shown) = (root.join("chat"), root.join("shown"));
        std::fs::create_dir_all(chat.join("src")).unwrap();
        std::fs::create_dir_all(&shown).unwrap();
        let ide = Ide::in_memory(Plugins::new(Vec::new(), Vec::new()));
        let chat = ide.update(|ide| ide.add_project(chat)).unwrap().index;
        ide.update(|ide| ide.open_project(shown)).unwrap();
        let chat = ide.read().projects()[chat].path().to_string_lossy().into_owned();
        let project_of = |args: Value, folder: &PathBuf| from_caller(&ide.read(), &ToolId::Server(Tool::Build), ToolArgs::new(args), &Origin { thread: None, folder: Some(folder.clone()) }).text("project").map(str::to_string);
        let in_chat = PathBuf::from(&chat).join("src");
        assert_eq!(project_of(json!({}), &in_chat), Some(chat.clone()));
        assert_eq!(project_of(json!({ "project": "@lead" }), &in_chat).as_deref(), Some("@lead"));
        assert_eq!(project_of(json!({ "path": "/elsewhere/file.rs" }), &in_chat), None);
        assert_eq!(project_of(json!({}), &root), None);
        let _ = std::fs::remove_dir_all(&root);
    }
}
