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

use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::LazyLock;
use std::time::{Duration, Instant};

use code_code_core::events::FrontendId;
use code_code_core::Ide;
use code_code_core::chat::open_here;
use code_code_core::ide::ThreadBinding;
use code_code_core::paths;
use code_code_core::plugin::remote::{AgentTools, LocalFuture};
use code_code_core::plugin::view::FormValues;
use code_code_core::plugin::{PreparedThread, Requester, ThreadChoices};
use code_code_core::runtime::{self, Model, WeakModel};
use serde_json::Value;

use crate::caller::{Calling, Origin, Threads};
use code_code_chat::bindings::{self, PersonThread};
use crate::tools::PluginTool;
use crate::{Tool, ToolArgs, ToolCall, ToolId, WindowTools};

use target::{Asker, Route, Target};

/// How often a call that waits for the engine looks again.
const POLL: Duration = Duration::from_millis(300);

/// Who agents are to the workspaces: the editor their changes come from, so that
/// every window takes them as another's.
static AGENTS: LazyLock<FrontendId> = LazyLock::new(FrontendId::next);

/// Run `call` and answer it; failures are answers too, for the model to read. `window`
/// runs the tools of the window that shows the engine, when one does. What the chat's
/// host keeps of the caller's thread comes from `threads`.
pub(crate) async fn run(ide: Model<Ide>, window: Option<Rc<dyn WindowTools>>, threads: Rc<Threads>, call: Box<ToolCall>) {
    let ToolCall { tool, args, origin, reply } = *call;
    let result = answer(&ide, window.as_deref(), &threads, tool, args, &origin).await.map_err(|e| format!("{e:#}"));
    let _ = reply.send(result).await;
}

/// The answer to a call of `tool` with `args` from `origin`: on the workspace its thread
/// works in, when its chat bound it to one; failing when the chat's host cannot say
/// where that is.
async fn answer(ide: &Model<Ide>, window: Option<&dyn WindowTools>, threads: &Threads, tool: ToolId, args: ToolArgs, origin: &Origin) -> anyhow::Result<Value> {
    let record = threads.of(origin).await?;
    if tool == ToolId::Server(Tool::GetAgentInstructions) {
        let calling = ide.update(|ide| Calling::from_record(ide, origin, record.as_ref()));
        return instructions::get_agent_instructions(&calling);
    }
    let args = with_callers_thread(&tool, args, origin);
    let asker = {
        let ide = ide.read();
        let home = origin.project(&ide, record.as_ref()).map(|ix| ide.projects()[ix].chat_project());
        Asker::of(record.and_then(|record| record.binding), home)
    };
    call_tool(ide, window, tool, &args, asker, None).await
}

/// `args` of a call of `tool` with `thread` the caller's, when the tool defaults to it
/// ([`Tool::defaults_to_callers_thread`]) and they name none.
fn with_callers_thread(tool: &ToolId, args: ToolArgs, origin: &Origin) -> ToolArgs {
    let defaults = matches!(tool, ToolId::Server(tool) if tool.defaults_to_callers_thread());
    match origin.thread.as_ref().filter(|_| defaults && args.text("thread").is_none()) {
        Some(thread) => args.with_text("thread", thread.clone()),
        None => args,
    }
}

/// Runs the tools that code-codes of other machines call on this machine's projects.
pub(crate) struct RemoteCalls {
    frontend: Option<FrontendId>,
    ide: WeakModel<Ide>,
    plugin_tools: Vec<PluginTool>,
}

impl RemoteCalls {
    pub(crate) fn new(ide: &Model<Ide>, plugin_tools: Vec<PluginTool>) -> Self {
        Self { ide: ide.downgrade(), plugin_tools, frontend: None }
    }
}

impl AgentTools for RemoteCalls {
    fn for_frontend(&self, id: FrontendId) -> Option<Rc<dyn AgentTools>> {
        Some(Rc::new(Self { ide: self.ide.clone(), plugin_tools: self.plugin_tools.clone(), frontend: Some(id) }))
    }

    fn call(&self, name: String, args: Value) -> LocalFuture<Result<Value, String>> {
        let tool = ToolId::find(&name, &self.plugin_tools);
        let frontend = self.frontend;
        let ide = self.ide.upgrade();
        Box::pin(async move {
            let tool = tool.ok_or_else(|| format!("Unknown tool: {name}"))?;
            let ide = ide.ok_or_else(|| "code-code is closing".to_string())?;
            call_tool(&ide, None, tool, &ToolArgs::new(args), Asker::Free { home: None }, frontend).await.map_err(|e| format!("{e:#}"))
        })
    }

    fn thread_binding(&self, thread: String) -> LocalFuture<Result<Option<ThreadBinding>, String>> {
        Box::pin(async move {
            let link = open_here().map_err(|e| format!("{e:#}"))?;
            let record = bindings::record(link, thread).await.map_err(|e| format!("{e:#}"))?;
            Ok(record.binding)
        })
    }

    fn call_in_thread(&self, binding: ThreadBinding, name: String, args: Value) -> LocalFuture<Result<Value, String>> {
        let tool = ToolId::find(&name, &self.plugin_tools);
        let frontend = self.frontend;
        let ide = self.ide.upgrade();
        Box::pin(async move {
            let ide = ide.ok_or_else(|| "code-code is closing".to_string())?;
            if name == code_code_chat::branches::SWITCH_THREAD_BRANCH {
                return chat::switch_bound_branch(&ide, binding, ToolArgs::new(args)).await.map_err(|error| format!("{error:#}"));
            }
            let tool = tool.ok_or_else(|| format!("Unknown tool: {name}"))?;
            let asker = Asker::Thread { binding: Box::new(binding), confined: true };
            call_tool(&ide, None, tool, &ToolArgs::new(args), asker, frontend).await.map_err(|e| format!("{e:#}"))
        })
    }

    fn new_thread(&self, project: PathBuf) -> LocalFuture<Result<Value, String>> {
        let ide = self.ide.upgrade();
        Box::pin(async move {
            let (ide, ix) = open_here_at(ide, &project)?;
            let preparing = bindings::prepare(&ide, ix, Requester::Person, None, FormValues::new()).map_err(|e| format!("{e:#}"))?;
            let prepared = preparing.await.map_err(|e| format!("{e:#}"))?;
            serde_json::to_value(PersonThread::of(&prepared)).map_err(|e| e.to_string())
        })
    }

    fn thread_choices(&self, project: PathBuf) -> LocalFuture<Result<ThreadChoices, String>> {
        let ide = self.ide.upgrade();
        Box::pin(async move {
            let (ide, ix) = open_here_at(ide, &project)?;
            let (_, listing) = bindings::owner_and_choices(&ide.read(), ix).map_err(|e| format!("{e:#}"))?;
            listing.await.map_err(|e| format!("{e:#}"))
        })
    }

    fn configure_thread(&self, project: PathBuf, choice: String, values: FormValues) -> LocalFuture<Result<PreparedThread, String>> {
        let ide = self.ide.upgrade();
        Box::pin(async move {
            let (ide, ix) = open_here_at(ide, &project)?;
            let preparing = bindings::prepare(&ide, ix, Requester::Person, Some(choice), values).map_err(|e| format!("{e:#}"))?;
            preparing.await.map_err(|e| format!("{e:#}"))
        })
    }
}

/// The engine `ide`, while code-code is open, with the index of its project at
/// `project`, which must be one of this machine.
fn open_here_at(ide: Option<Model<Ide>>, project: &Path) -> Result<(Model<Ide>, usize), String> {
    let ide = ide.ok_or_else(|| "code-code is closing".to_string())?;
    let ix = ide.read().projects().iter().position(|listed| !listed.is_remote() && paths::same_path(listed.path(), project));
    let ix = ix.ok_or_else(|| format!("No project {} is open here", project.display()))?;
    Ok((ide, ix))
}

/// Run a call of `tool` with `args` for `asker` where it goes ([`Route::of`]).
async fn call_tool(ide: &Model<Ide>, window: Option<&dyn WindowTools>, tool: ToolId, args: &ToolArgs, asker: Asker, frontend: Option<FrontendId>) -> anyhow::Result<Value> {
    let target = match Route::of(ide, &tool, args, asker).await? {
        Route::Machine { machine, args } => return machine.call_tool(tool.name().to_string(), args).await,
        Route::Remote { workspace, args } => {
            if tool == ToolId::Server(Tool::OpenFile) {
                // A background project may have no editor subscription yet.
                // Attach before forwarding so the host can address this client.
                ide.update(|ide| {
                    let ix = ide.projects().iter().position(|p| p.remote().is_some_and(|r| Rc::ptr_eq(r, &workspace)));
                    ide.show_original(ix.ok_or_else(|| anyhow::anyhow!("The project was closed"))?)
                })?;
                use code_code_core::plugin::remote::Connection;
                while matches!(workspace.connection(), Connection::Connecting) {
                    runtime::sleep(Duration::from_millis(20)).await;
                }
                if let Connection::Offline(reason) = workspace.connection() {
                    anyhow::bail!("{reason}");
                }
            }
            return workspace.call_tool(tool.name().to_string(), args).await;
        }
        Route::Global => None,
        Route::Here(mut target) => {
            target.bind_editor(frontend);
            target.ensure_takes(ide, &tool)?;
            Some(target)
        }
    };
    let here = || target.as_ref().ok_or_else(|| anyhow::anyhow!("{} acts on no project", tool.name()));
    match &tool {
        ToolId::Server(server) => server_tool(ide, *server, target.as_ref(), args).await,
        ToolId::Plugin { kind, name } => run::plugin_tool(kind, name, here()?, args),
        ToolId::Remote { kind, name } => projects::remote_plugin_tool(kind, name, ide, args).await,
        ToolId::Window(name) => window.ok_or_else(|| anyhow::anyhow!("No window shows code-code; {name} needs one"))?.call(name, args).await,
    }
}

/// Run a call of the server's `tool` on `target`, which every tool but those that act on
/// no project has.
async fn server_tool(ide: &Model<Ide>, tool: Tool, target: Option<&Target>, args: &ToolArgs) -> anyhow::Result<Value> {
    let here = || target.ok_or_else(|| anyhow::anyhow!("{} acts on no project", tool.name()));
    match tool {
        Tool::ListProjects => Ok(projects::list_projects(ide)),
        Tool::GetStatus => projects::get_status(here()?),
        Tool::GetBuildErrors => run::get_build_errors(here()?, args),
        Tool::Build => run::build(here()?, args).await,
        Tool::Start => run::start(here()?, args).await,
        Tool::Restart => run::restart(here()?, args).await,
        Tool::Stop => run::stop(here()?, args),
        Tool::GetTerminalOutput => terminals::get_terminal_output(here()?, args),
        Tool::ListTerminals => terminals::list_terminals(here()?),
        Tool::OpenTerminal => terminals::open_terminal(ide, here()?, args),
        Tool::SelectTerminal => terminals::select_terminal(ide, here()?, args),
        Tool::CloseTerminal => terminals::close_terminal(here()?, args),
        Tool::ExecuteTerminalCommand => terminals::execute_terminal_command(here()?, args),
        Tool::SendTerminalInput => terminals::send_terminal_input(here()?, args),
        Tool::PasteTerminalImage => terminals::paste_terminal_image(here()?, args),
        Tool::RenameTerminal => terminals::rename_terminal(here()?, args),
        Tool::MoveTerminal => terminals::move_terminal(here()?, args),
        Tool::SelectTerminalText => terminals::select_terminal_text(here()?, args),
        Tool::GetTerminalSelection => terminals::get_terminal_selection(here()?, args),
        Tool::SetBottomPanelVisibility => terminals::set_bottom_panel_visibility(here()?, args),
        Tool::SetRunOptions => run::set_run_options(here()?, args),
        Tool::OpenFile => files::open_file(ide, here()?, args),
        Tool::NavigateBack => files::navigate_back(ide, here()?),
        Tool::NavigateForward => files::navigate_forward(ide, here()?),
        Tool::RevealInExplorer => files::reveal_in_explorer(ide, here()?, args),
        Tool::OpenProject => projects::open_project(ide, args),
        Tool::ListWorktrees => projects::list_worktrees(ide, here()?),
        Tool::SwitchWorktree => projects::switch_worktree(ide, here()?, args),
        Tool::SetBreakpoints => debugging::set_breakpoints(here()?, args),
        Tool::ListBreakpoints => debugging::list_breakpoints(here()?),
        Tool::GetDebugState => debugging::get_debug_state(here()?, args).await,
        Tool::Continue => debugging::continue_debugging(here()?, args).await,
        Tool::Step => debugging::step(here()?, args).await,
        Tool::Pause => debugging::pause(here()?, args).await,
        Tool::Evaluate => debugging::evaluate(here()?, args).await,
        Tool::AddWatch => debugging::add_watch(here()?, args).await,
        Tool::RemoveWatch => debugging::remove_watch(here()?, args).await,
        Tool::GetWatches => debugging::get_watches(here()?, args).await,
        Tool::CreateFile => files::create_file(here()?, args),
        Tool::CreateFolder => files::create_folder(here()?, args),
        Tool::Rename => files::rename(here()?, args),
        Tool::Move => files::move_path(here()?, args),
        Tool::CopyFile => files::copy_file(here()?, args),
        Tool::Delete => files::delete(here()?, args),
        Tool::GoToDefinition => files::go_to_definition(here()?, args).await,
        Tool::GoToImplementation => files::go_to_implementation(here()?, args).await,
        Tool::FindReferences => files::find_references(here()?, args).await,
        Tool::GetFileOutline => symbols::get_file_outline(here()?, args).await,
        Tool::GetHover => symbols::get_hover(here()?, args).await,
        Tool::SearchSymbols => symbols::search_symbols(here()?, args).await,
        Tool::GetSymbol => symbols::get_symbol(here()?, args).await,
        Tool::EditSymbol => symbols::edit_symbol(here()?, args).await,
        Tool::RenameSymbol => refactoring::rename_symbol(here()?, args).await,
        Tool::GetCodeActions => refactoring::get_code_actions(here()?, args).await,
        Tool::ApplyCodeAction => refactoring::apply_code_action(here()?, args).await,
        Tool::GetDiagnostics => diagnostics::get_diagnostics(here()?, args).await,
        Tool::ReadFile => editing::read_file(here()?, args).await,
        Tool::EditFile => editing::edit_file(here()?, args),
        Tool::WriteFile => editing::write_file(here()?, args),
        Tool::SaveFile => editing::save_file(here()?, args),
        Tool::SaveAll => editing::save_all(here()?),
        Tool::CloseFile => editing::close_file(here()?, args),
        Tool::ReloadFile => editing::reload_file(here()?, args),
        Tool::MoveFileTab => editing::move_file_tab(here()?, args),
        Tool::SetFileView => editing::set_file_view(here()?, args),
        Tool::SearchFiles => explorer::search_files(here()?, args).await,
        Tool::ListFiles => explorer::list_files(here()?, args),
        Tool::RunExplorerAction => explorer::run_explorer_action(here()?, args),
        Tool::GetGitChanges => git::get_git_changes(here()?, args).await,
        Tool::RevertGitChanges => git::revert_git_changes(here()?, args).await,
        Tool::ListBranches => git::list_branches(here()?).await,
        Tool::SwitchBranch => git::switch_branch(ide, here()?, args).await,
        Tool::CloseProject => projects::close_project(ide, here()?, args).await,
        Tool::MoveProject => projects::move_project(ide, here()?, args),
        Tool::ListMachines => Ok(projects::list_machines(ide)),
        Tool::RemoveMachine => projects::remove_machine(ide, args),
        Tool::WaitForEvents => activity::wait_for_events(ide, here()?, args).await,
        Tool::GetEditorContext => activity::get_editor_context(ide, here()?),
        Tool::GetAgentInstructions => instructions::get_agent_instructions(&Calling::external()),
        Tool::OpenAgentInstructions => instructions::open_agent_instructions(ide),
        Tool::ListChatThreads => chat::list_chat_threads(ide, here()?).await,
        Tool::ListThreadWorkspaces => chat::list_thread_workspaces(ide, here()?).await,
        Tool::SendChatMessage => chat::send_chat_message(ide, here()?, args).await,
        Tool::GetChatThread => chat::get_chat_thread(ide, here()?, args).await,
        Tool::StopChat => chat::stop_chat(ide, here()?, args).await,
        Tool::SetChatThread => chat::set_chat_thread(ide, here()?, args).await,
        Tool::ListChatModels => chat::list_chat_models(args).await,
        Tool::AnswerChatRequest => chat::answer_chat_request(ide, here()?, args).await,
        Tool::ManageChatQueue => chat::manage_chat_queue(ide, here()?, args).await,
        Tool::RetryChatTurn => chat::retry_chat_turn(ide, here()?, args).await,
        Tool::GetChatAgentInfo => chat::get_chat_agent_info(ide, here()?, args).await,
        Tool::ListProjectForms => Ok(projects::list_project_forms(ide)),
        Tool::TestProjectForm => projects::test_project_form(ide, args).await,
        Tool::CreateProject => projects::create_project(ide, args),
        Tool::EditProject => projects::edit_project(ide, here()?, args),
        Tool::GetTree => views::get_tree(here()?, args).await,
        Tool::RefreshTree => views::refresh_tree(here()?, args).await,
        Tool::RunTreeAction => views::run_tree_action(here()?, args).await,
        Tool::OpenQuery => views::open_query(here()?, args),
        Tool::RunQuery => views::run_query(here()?, args).await,
        Tool::CancelQuery => views::cancel_query(here()?),
        Tool::ListQueryContexts => views::list_query_contexts(here()?).await,
        Tool::SetQueryContext => views::set_query_context(here()?, args),
        Tool::GetQueryCompletions => views::get_query_completions(here()?, args).await,
        Tool::ListViews => views::list_views(here()?),
        Tool::GetView => views::get_view(here()?, args),
        Tool::EditView => views::edit_view(here()?, args),
        Tool::GetViewChanges => views::get_view_changes(here()?, args),
        Tool::ApplyViewChanges => views::apply_view_changes(here()?, args).await,
        Tool::RefreshView => views::refresh_view(here()?, args).await,
        Tool::SelectView => views::select_view(here()?, args),
        Tool::CloseView => views::close_view(here()?, args),
        Tool::ExportView => views::export_view(here()?, args).await,
        Tool::PublishArtifact => artifacts::publish_artifact(ide, args),
        Tool::ListArtifacts => artifacts::list_artifacts(ide, args),
        Tool::GetArtifact => artifacts::get_artifact(ide, args),
        Tool::CopyToClipboard => clipboard::copy_to_clipboard(ide, args),
    }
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
    use std::path::{Path, PathBuf};
    use std::rc::Rc;

    use code_code_chat::bindings::ThreadRecord;
    use code_code_core::Ide;
    use code_code_core::events::{FrontendId, WorkspaceId};
    use code_code_core::ide::{BindingState, ThreadBinding, ThreadCheckout, WorkspaceKey};
    use code_code_core::plugin::{Plugins, PreparedThread, Provisioning, ThreadChoices};
    use code_code_core::plugin::remote::{Connection, LocalFuture, RemoteProject, RemoteProjectInfo, RemoteWorkspace, ThreadTarget};
    use code_code_core::plugin::view::{Form, FormValues};
    use code_code_core::runtime::{self, Model};
    use code_code_core::workspace::{Command, Pending, WorkspaceState};
    use serde_json::{Value, json};

    use loft_protocol::ChatRole;

    use super::{AgentTools as _, Asker, RemoteCalls, answer, call_tool};
    use crate::caller::{Origin, Threads};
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

        fn call_thread_tool(&self, _: ThreadTarget, _: String, _: Value) -> LocalFuture<anyhow::Result<Value>> {
            unreachable!("the test calls no thread tools")
        }

        fn thread_workspace(&self, _: ThreadTarget) -> Rc<dyn RemoteWorkspace> {
            unreachable!("the test opens no thread's workspace")
        }

        fn retarget(&self, _: Option<ThreadTarget>) {
            unreachable!("the test opens no thread's workspace")
        }

        fn new_thread(&self) -> LocalFuture<anyhow::Result<Value>> {
            unreachable!("the test makes no thread")
        }

        fn thread_choices(&self) -> LocalFuture<anyhow::Result<Option<ThreadChoices>>> {
            unreachable!("the test makes no thread")
        }

        fn configure_thread(&self, _: String, _: FormValues) -> LocalFuture<anyhow::Result<PreparedThread>> {
            unreachable!("the test makes no thread")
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
        runtime::block_on(call_tool(ide, None, ToolId::Server(Tool::WriteFile), &args, Asker::Free { home: None }, None))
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
        let scratch = Scratch::new("caller");
        let (chat, shown) = (scratch.0.join("chat"), scratch.0.join("shown"));
        std::fs::create_dir_all(chat.join("src")).unwrap();
        std::fs::create_dir_all(&shown).unwrap();
        let ide = Ide::in_memory(Plugins::new(Vec::new(), Vec::new()));
        let chat = ide.update(|ide| ide.add_project(chat)).unwrap().index;
        let shown = ide.update(|ide| ide.open_project(shown)).unwrap().index;
        let (chat, shown) = (ide.read().projects()[chat].path().to_path_buf(), ide.read().projects()[shown].path().to_path_buf());
        let threads = Threads::kept(Vec::new());
        let status_of = |args: Value, folder: &PathBuf| {
            let origin = Origin { thread: None, folder: Some(folder.clone()) };
            runtime::block_on(answer(&ide, None, &threads, ToolId::Server(Tool::GetStatus), ToolArgs::new(args), &origin)).map(|status| PathBuf::from(status["project"].as_str().unwrap()))
        };
        let in_chat = chat.join("src");
        assert_eq!(status_of(json!({}), &in_chat).unwrap(), chat);
        assert!(status_of(json!({ "project": "@lead" }), &in_chat).unwrap_err().to_string().contains("The Lead is a chat"));
        assert_eq!(status_of(json!({ "path": "/elsewhere/file.rs" }), &in_chat).unwrap(), shown);
        assert_eq!(status_of(json!({}), &scratch.0).unwrap(), shown);
    }

    /// A folder of its own for one test, removed when the test ends.
    struct Scratch(PathBuf);

    impl Scratch {
        fn new(name: &str) -> Self {
            let nonce = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos();
            Self(std::env::temp_dir().join(format!("code-code-{name}-{}-{nonce}", std::process::id())))
        }
    }

    impl Drop for Scratch {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    fn git(dir: &Path, args: &[&str]) {
        let output = std::process::Command::new("git").arg("-C").arg(dir).args(["-c", "user.name=me", "-c", "user.email=me@here"]).args(args).output().unwrap();
        assert!(output.status.success(), "git {args:?}: {}", String::from_utf8_lossy(&output.stderr));
    }

    /// The project `app` of a Git repository, open beside the project shown, and the agent
    /// of its thread `t1`, which works in a worktree of its own.
    struct WorktreeAgent {
        ide: Model<Ide>,
        threads: Threads,
        origin: Origin,
        /// The original project's folder.
        app: PathBuf,
        /// The project shown, which the thread's agent never acts on unless it names it.
        shown: PathBuf,
        /// The project's folder in the thread's worktree.
        mine: PathBuf,
        _scratch: Scratch,
    }

    impl WorktreeAgent {
        fn new() -> Self {
            let scratch = Scratch::new("thread-calls");
            let (repo, shown) = (scratch.0.join("repo"), scratch.0.join("shown"));
            std::fs::create_dir_all(repo.join("app")).unwrap();
            std::fs::create_dir_all(&shown).unwrap();
            std::fs::write(repo.join("app").join("lib.rs"), "original\n").unwrap();
            git(&repo, &["init", "-q", "-b", "main"]);
            git(&repo, &["config", "core.autocrlf", "false"]);
            git(&repo, &["add", "-A"]);
            git(&repo, &["commit", "-q", "-m", "first"]);
            let worktree = scratch.0.join("worktrees").join("cedar");
            git(&repo, &["worktree", "add", "-q", "-b", "code-code/cedar", worktree.to_str().unwrap()]);
            let worktree = code_code_core::paths::canonical(&worktree).unwrap();

            let ide = Ide::in_memory(Plugins::new(Vec::new(), Vec::new()));
            let app = ide.update(|ide| ide.add_project(repo.join("app"))).unwrap().index;
            let app = ide.read().projects()[app].path().to_path_buf();
            let shown = ide.update(|ide| ide.open_project(shown)).unwrap().index;
            let shown = ide.read().projects()[shown].path().to_path_buf();

            let checkout = ThreadCheckout { name: "cedar".into(), worktree: worktree.clone(), branch: "code-code/cedar".into(), base_branch: "main".into(), base_oid: String::new() };
            let binding = ThreadBinding {
                thread: "t1".into(),
                project: app.clone(),
                kind: "folder".into(),
                choice: "worktree".into(),
                provisioning: Provisioning::MappedCheckout,
                settings: None,
                label: None,
                cwd: worktree.join("app"),
                checkout: Some(checkout),
                state: BindingState::Ready,
                revision: 1,
            };
            let threads = Threads::kept(vec![ThreadRecord { thread: "t1".into(), role: Some(ChatRole::Project), cwd: worktree.join("app"), binding: Some(binding) }]);
            let origin = Origin { thread: Some("t1".into()), folder: Some(worktree.join("app")) };
            Self { ide, threads, origin, app, shown, mine: worktree.join("app"), _scratch: scratch }
        }

        /// A call of `tool` with `args` by the thread's agent.
        fn call(&self, tool: Tool, args: Value) -> anyhow::Result<Value> {
            runtime::block_on(answer(&self.ide, None, &self.threads, ToolId::Server(tool), ToolArgs::new(args), &self.origin))
        }

        /// A call of `tool` with `args` by a client of no thread.
        fn call_as_another(&self, tool: Tool, args: Value) -> anyhow::Result<Value> {
            runtime::block_on(call_tool(&self.ide, None, ToolId::Server(tool), &ToolArgs::new(args), Asker::Free { home: None }, None))
        }

        /// The files of `folder`, by name.
        fn listing(folder: &Path) -> Vec<String> {
            let mut names: Vec<String> = std::fs::read_dir(folder).unwrap().map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned()).collect();
            names.sort();
            names
        }
    }

    #[test]
    fn a_threads_agent_works_in_its_own_worktree_while_another_project_shows() {
        let agent = WorktreeAgent::new();
        let shown_before = agent.ide.read().current().unwrap().id();
        let status = agent.call(Tool::GetStatus, json!({})).unwrap();
        assert!(code_code_core::paths::same_path(Path::new(status["project"].as_str().unwrap()), &agent.mine), "{status}");
        let mine = agent.mine.join("lib.rs");
        agent.call(Tool::WriteFile, json!({ "path": mine, "text": "the thread's\n" })).unwrap();
        assert_eq!(std::fs::read_to_string(&mine).unwrap(), "the thread's\n");
        let theirs = agent.call(Tool::WriteFile, json!({ "path": agent.app.join("lib.rs"), "text": "not the thread's\n" })).unwrap_err();
        assert!(format!("{theirs:#}").contains("not in the worktree"), "{theirs:#}");
        assert_eq!(std::fs::read_to_string(agent.app.join("lib.rs")).unwrap(), "original\n");

        assert_eq!(agent.ide.read().current().unwrap().id(), shown_before);
        assert_eq!(agent.ide.read().projects().len(), 2);
        let explicit = agent.call(Tool::GetStatus, json!({ "project": agent.shown })).unwrap();
        assert_eq!(Path::new(explicit["project"].as_str().unwrap()), agent.shown);
    }

    #[test]
    fn a_remote_thread_call_writes_only_in_its_bound_workspace() {
        let agent = WorktreeAgent::new();
        let tools = RemoteCalls::new(&agent.ide, Vec::new());
        let record = runtime::block_on(agent.threads.of(&agent.origin)).unwrap().unwrap();
        let binding = record.binding.unwrap();
        let write = |args| runtime::block_on(tools.call_in_thread(binding.clone(), Tool::WriteFile.name().into(), args));
        let mine = agent.mine.join("lib.rs");
        write(json!({ "project": agent.app, "path": mine, "text": "remote" })).unwrap();
        assert_eq!(std::fs::read_to_string(&mine).unwrap(), "remote");
        assert_eq!(std::fs::read_to_string(agent.app.join("lib.rs")).unwrap(), "original\n");
        let other = agent.shown.join("other.rs");
        let refused = write(json!({ "project": agent.shown, "path": other, "text": "wrong" })).unwrap_err();
        assert!(refused.contains("another project"), "{refused}");
        let refused = write(json!({ "machine": "other", "path": other, "text": "wrong" })).unwrap_err();
        assert!(refused.contains("cannot name a machine"), "{refused}");
        assert!(!other.exists());
    }

    #[test]
    fn exporting_a_view_checks_the_destination_before_reading_the_grid() {
        let agent = WorktreeAgent::new();
        let args = json!({ "project": agent.app, "path": agent.app.join("rows.csv"), "format": "csv", "view": "rows" });
        let binding = runtime::block_on(agent.threads.of(&agent.origin)).unwrap().unwrap().binding;
        let args = ToolArgs::new(args);
        let route = runtime::block_on(super::Route::of(&agent.ide, &ToolId::Server(Tool::ExportView), &args, Asker::of(binding, None))).unwrap();
        let super::Route::Here(target) = route else {
            panic!("the view must be read here");
        };
        let refused = runtime::block_on(super::views::export_view(&target, &args)).unwrap_err();
        assert!(refused.to_string().contains("not in the worktree"), "{refused:#}");
    }

    #[test]
    fn a_thread_whose_project_closed_acts_on_no_other() {
        let agent = WorktreeAgent::new();
        agent.call(Tool::GetStatus, json!({})).unwrap();
        agent.ide.update(|ide| ide.close_local_project(0, false)).unwrap();
        for tool in [Tool::GetStatus, Tool::Build, Tool::Stop, Tool::ReadFile] {
            let refused = agent.call(tool, json!({ "path": agent.mine.join("lib.rs") })).unwrap_err();
            assert!(format!("{refused:#}").contains("which is not open in code-code"), "{}: {refused:#}", tool.name());
        }
        let shown = agent.call_as_another(Tool::GetStatus, json!({})).unwrap();
        assert_eq!(Path::new(shown["project"].as_str().unwrap()), agent.shown);
        assert_eq!(shown["status"], json!("Ready"));
    }

    #[test]
    fn image_reads_preserve_binary_bytes_and_respect_the_threads_worktree() {
        let agent = WorktreeAgent::new();
        let mine = agent.mine.join("icon.PNG");
        std::fs::write(&mine, [0x89, 0x50, 0x4e, 0x47, 0, 0xff]).unwrap();
        let read = |path| agent.call(Tool::ReadFile, json!({ "path": path, "image": true }));
        assert_eq!(read(mine.clone()).unwrap()["image_base64"], "iVBORwD/");
        assert!(read(agent.mine.join("lib.rs")).is_err());
        let refused = read(agent.app.join("icon.png")).unwrap_err();
        assert!(format!("{refused:#}").contains("not in the worktree"), "{refused:#}");
        std::fs::File::create(&mine).unwrap().set_len(16 * 1024 * 1024 + 1).unwrap();
        assert!(read(mine).unwrap_err().to_string().contains("16 MiB"));
    }

    #[test]
    fn a_threads_unsaved_change_is_what_its_project_reads_and_nothing_else_changes() {
        let agent = WorktreeAgent::new();
        let mine = agent.mine.join("lib.rs");
        agent.call(Tool::WriteFile, json!({ "path": mine, "text": "edited", "save": false })).unwrap();
        let qualified = agent.call(Tool::ReadFile, json!({ "project": agent.app, "path": mine })).unwrap();
        let unqualified = agent.call(Tool::ReadFile, json!({ "path": mine })).unwrap();
        assert_eq!((&qualified["text"], &qualified["unsaved"]), (&json!("edited"), &json!(true)));
        assert_eq!(qualified, unqualified);
        assert_eq!(std::fs::read_to_string(&mine).unwrap(), "original\n");
        assert_eq!(std::fs::read_to_string(agent.app.join("lib.rs")).unwrap(), "original\n");

        let status = agent.call(Tool::GetStatus, json!({ "project": agent.mine })).unwrap();
        assert_eq!(status["open_files"], json!([{ "path": mine, "unsaved": true }]));
        let original = agent.ide.update(|ide| ide.loaded_workspace(0)).unwrap().read().id();
        assert_eq!(agent.ide.read().owner_of(original), Some((0, WorkspaceKey::Original)));
        let original = agent.call_as_another(Tool::GetStatus, json!({ "project": agent.app })).unwrap();
        assert_eq!(original["open_files"], json!([]));
        let shown = agent.call_as_another(Tool::GetStatus, json!({ "project": agent.shown })).unwrap();
        assert_eq!(shown["open_files"], json!([]));
        assert_eq!(agent.ide.read().selected_thread(), None);
    }

    #[test]
    fn copying_or_moving_out_of_a_threads_worktree_is_refused_before_anything_changes() {
        let agent = WorktreeAgent::new();
        let mine = agent.mine.join("lib.rs");
        let (theirs, ours) = (WorktreeAgent::listing(&agent.app), WorktreeAgent::listing(&agent.mine));
        for tool in [Tool::CopyFile, Tool::Move] {
            let refused = agent.call(tool, json!({ "project": agent.app, "path": mine, "to_folder": agent.app })).unwrap_err();
            assert!(format!("{refused:#}").contains("not in the worktree"), "{}: {refused:#}", tool.name());
        }
        #[cfg(unix)]
        {
            let escape = agent.mine.join("escape");
            std::os::unix::fs::symlink(&agent.app, &escape).unwrap();
            let refused = agent.call(Tool::CopyFile, json!({ "path": mine, "to_folder": escape })).unwrap_err();
            assert!(format!("{refused:#}").contains("not in the worktree"), "{refused:#}");
            std::fs::remove_file(&escape).unwrap();
        }
        let climbing = format!("{}/../../../repo/app", agent.mine.display());
        assert!(agent.call(Tool::CopyFile, json!({ "path": mine, "to_folder": climbing })).is_err());
        assert_eq!((WorktreeAgent::listing(&agent.app), WorktreeAgent::listing(&agent.mine)), (theirs, ours));
        assert_eq!(std::fs::read_to_string(&mine).unwrap(), "original\n");
    }

    #[test]
    fn opening_a_file_of_a_threads_worktree_shows_its_project_with_the_thread() {
        let agent = WorktreeAgent::new();
        let mine = agent.mine.join("lib.rs");
        agent.call(Tool::WriteFile, json!({ "path": mine, "text": "edited", "save": false })).unwrap();
        assert_eq!((agent.ide.read().active(), agent.ide.read().selected_thread()), (Some(1), None));
        let opened = agent.call(Tool::OpenFile, json!({ "path": mine })).unwrap();
        assert_eq!(opened["project"], json!("app"));
        assert_eq!((agent.ide.read().active(), agent.ide.read().selected_thread()), (Some(0), Some("t1")));
        let status = agent.call(Tool::GetStatus, json!({})).unwrap();
        assert_eq!(status["active_file"], json!(mine));
    }

    #[test]
    fn a_threads_wait_hears_of_its_own_workspace_only() {
        let agent = WorktreeAgent::new();
        let (mine, theirs) = (agent.mine.join("lib.rs"), agent.app.join("lib.rs"));
        agent.call_as_another(Tool::GetStatus, json!({ "project": agent.app })).unwrap();
        let next = agent.call(Tool::WaitForEvents, json!({ "timeout_seconds": 1 })).unwrap()["next"].clone();
        agent.call_as_another(Tool::WriteFile, json!({ "path": theirs, "text": "theirs", "save": false })).unwrap();
        agent.call(Tool::WriteFile, json!({ "path": mine, "text": "mine", "save": false })).unwrap();
        let edited = |events: &Value| -> Vec<PathBuf> { events["events"].as_array().unwrap().iter().filter_map(|event| event["path"].as_str()).map(PathBuf::from).collect() };
        let heard = agent.call(Tool::WaitForEvents, json!({ "since": next, "events": ["file_edited"], "timeout_seconds": 5 })).unwrap();
        assert_eq!(edited(&heard), vec![mine.clone()], "{heard}");
        assert_eq!(heard["closed"], json!(false));
        let heard = agent.call_as_another(Tool::WaitForEvents, json!({ "project": agent.app, "since": next, "events": ["file_edited"], "timeout_seconds": 5 })).unwrap();
        assert_eq!(edited(&heard), vec![theirs], "{heard}");
    }

    #[test]
    fn a_wait_distinguishes_two_plugin_instances_at_the_same_path() {
        use code_code_core::plugin::fixture::{self, NotebookPlugin};

        let scratch = Scratch::new("notebook-events");
        std::fs::create_dir_all(&scratch.0).unwrap();
        let dir = code_code_core::paths::canonical(&scratch.0).unwrap();
        std::fs::write(dir.join(fixture::MARKER), "").unwrap();
        let ide = Ide::in_memory(Plugins::new(vec![Box::new(NotebookPlugin)], Vec::new()));
        ide.update(|ide| ide.open_project(dir.clone())).unwrap();
        let tools = RemoteCalls::new(&ide, Vec::new());
        let call = |thread: &str, tool: Tool, args| {
            let binding = ThreadBinding {
                thread: thread.into(),
                project: dir.clone(),
                kind: fixture::KIND.into(),
                choice: fixture::SCRATCH.into(),
                provisioning: Provisioning::NewInstance,
                settings: None,
                label: None,
                cwd: dir.clone(),
                checkout: None,
                state: BindingState::Ready,
                revision: 1,
            };
            runtime::block_on(tools.call_in_thread(binding, tool.name().into(), args)).unwrap()
        };
        let file = dir.join("note.txt");
        std::fs::write(&file, "original").unwrap();
        let since = ide.read().activity().read().next_seq();
        for thread in ["a", "b"] {
            call(thread, Tool::WriteFile, json!({ "path": file, "text": thread, "save": false }));
        }
        let wait = json!({ "since": since, "events": ["file_edited"], "timeout_seconds": 2 });
        let a = call("a", Tool::WaitForEvents, wait.clone());
        let b = call("b", Tool::WaitForEvents, wait);
        assert_eq!(a["events"].as_array().unwrap().len(), 1, "{a}");
        assert_eq!(b["events"].as_array().unwrap().len(), 1, "{b}");
        assert_ne!(a["events"], b["events"]);
    }

    #[test]
    fn opening_a_file_from_another_thread_also_routes_its_chat() {
        let agent = WorktreeAgent::new();
        agent.ide.update(|ide| ide.show_chat(Some(0), Some("t2".into()))).unwrap();
        assert_eq!(agent.ide.update(Ide::take_chat_selection), Some(code_code_core::ide::ChatSelection::Open("t2".into())));
        agent.call(Tool::OpenFile, json!({"path":agent.mine.join("lib.rs")})).unwrap();
        assert_eq!(agent.ide.read().selected_thread(), Some("t1"));
        assert_eq!(agent.ide.update(Ide::take_chat_selection), Some(code_code_core::ide::ChatSelection::Reveal("t1".into())));
    }
}
