//! The MCP tools, run on the engine's thread through the same methods every frontend uses.
//! `Tool` lists them; each has its handler here, grouped by what it acts on.

mod activity;
mod artifacts;
mod chat;
mod debugging;
mod diagnostics;
mod editing;
mod explorer;
mod files;
mod following;
mod git;
mod instructions;
mod memory;
mod phone;
mod projects;
mod refactoring;
mod remote_calls;
mod run;
mod symbols;
mod target;
mod terminals;
mod test_runs;
#[cfg(test)]
mod tests;
mod views;

use std::rc::Rc;
use std::sync::LazyLock;
use std::time::{Duration, Instant};

use code_code_core::Ide;
use code_code_core::events::FrontendId;
use code_code_core::plugin::remote::CallerChange;
use code_code_core::runtime::{self, Model};
use serde_json::Value;

use crate::caller::{Calling, Origin, Role, Threads};
use crate::{Tool, ToolArgs, ToolCall, ToolId, window};

pub(crate) use remote_calls::RemoteCalls;
use target::{Asker, Route, Target};

/// How often a call that waits for the engine looks again.
const POLL: Duration = Duration::from_millis(300);

/// Who agents are to the workspaces: the editor their changes come from, so that
/// every window takes them as another's.
static AGENTS: LazyLock<FrontendId> = LazyLock::new(FrontendId::next);

/// Run `call` and answer it; failures are answers too, for the model to read. What the
/// chat's host keeps of the caller's thread comes from `threads`.
pub(crate) async fn run(ide: Model<Ide>, threads: Rc<Threads>, call: Box<ToolCall>) {
    let ToolCall { tool, args, origin, reply } = *call;
    let result = answer(&ide, &threads, tool, args, &origin).await.map_err(|e| format!("{e:#}"));
    let _ = reply.send(result).await;
}

/// The answer to a call of `tool` with `args` from `origin`: on the workspace its thread
/// works in, when its chat bound it to one; failing when the chat's host cannot say
/// where that is. The agent of a thread follows the threads it sends work to ([`following`]).
async fn answer(ide: &Model<Ide>, threads: &Threads, tool: ToolId, args: ToolArgs, origin: &Origin) -> anyhow::Result<Value> {
    let record = threads.of(origin).await?;
    if tool == ToolId::Server(Tool::GetAgentInstructions) {
        let calling = Calling::from_record(ide, origin, record.as_ref()).await;
        return instructions::get_agent_instructions(&calling);
    }
    let args = with_callers_thread(&tool, args, origin);
    let args = with_leads_permissions(&tool, args, Role::of(record.as_ref()));
    let args = following::with_starter(&tool, args, origin);
    let sender = record.as_ref().and_then(|record| record.spawned_by.clone());
    let asker = {
        let ide = ide.read();
        let home = origin.project(&ide, record.as_ref()).map(|ix| ide.projects()[ix].reference());
        Asker::of(record.and_then(|record| record.binding), home)
    };
    let route = Route::of(ide, &tool, &args, asker).await?;
    let following = following::Following::of(ide, &tool, &args, origin, sender.as_deref(), route.machine())?;
    let mut result = run_on(ide, tool, &args, route, None).await?;
    following.after(ide, &mut result);
    Ok(result)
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

/// `args` of a call of `tool` by a caller of `role`, saying that a thread started by the
/// agent of a machine's Lead runs in `auto`: the user talks to the Lead, so a thread
/// that asked before every tool would wait for approvals nobody sees.
fn with_leads_permissions(tool: &ToolId, args: ToolArgs, role: Role) -> ToolArgs {
    if role == Role::Lead && *tool == ToolId::Server(Tool::SendChatMessage) {
        return args.with_text(chat::NEW_THREAD_PERMISSION_MODE, "auto".to_string());
    }
    args
}

/// Run a call of `tool` with `args` for `asker` where it goes ([`Route::of`]). What it shows,
/// it shows to `frontend`, the caller's own, else in the window attached that was used last.
async fn call_tool(ide: &Model<Ide>, tool: ToolId, args: &ToolArgs, asker: Asker, frontend: Option<FrontendId>) -> anyhow::Result<Value> {
    let route = Route::of(ide, &tool, args, asker).await?;
    run_on(ide, tool, args, route, frontend).await
}

/// Run a call of `tool` with `args` on `route`, showing what it shows to `frontend` as
/// [`call_tool`] says.
async fn run_on(ide: &Model<Ide>, tool: ToolId, args: &ToolArgs, route: Route, frontend: Option<FrontendId>) -> anyhow::Result<Value> {
    let target = match route {
        Route::Machine { machine, args } => return machine.call_tool(tool.name().to_string(), args).await,
        Route::Remote { workspace, args } => {
            if tool == ToolId::Server(Tool::OpenFile) {
                let attached = ide.read().window_in_front().cloned();
                if let Some(attached) = attached {
                    let project = ide.read().reference_of(&workspace)?;
                    return attached.window.open_file(project, args).await;
                }
                Ide::show_remote(ide, &workspace).await?;
            }
            return workspace.call_tool(tool.name().to_string(), args).await;
        }
        Route::Global => None,
        Route::Here(mut target) => {
            target.bind_editor(frontend);
            target.ensure_takes(ide, &tool)?;
            if frontend.is_none() && shows_project(&tool, args)? {
                target.show_in_window(ide).await?;
            }
            Some(target)
        }
    };
    let here = || target.as_ref().ok_or_else(|| anyhow::anyhow!("{} acts on no project", tool.name()));
    match &tool {
        ToolId::Server(server) => server_tool(ide, *server, target.as_ref(), args).await,
        ToolId::Plugin { kind, name } => run::plugin_tool(kind, name, here()?, args),
        ToolId::Remote { kind, name } => projects::remote_plugin_tool(kind, name, ide, args).await,
        ToolId::Window(name) => window::call(ide, name, args).await,
    }
}

/// Whether a call of `tool` with `args` is to show the user something in its project.
fn shows_project(tool: &ToolId, args: &ToolArgs) -> anyhow::Result<bool> {
    match tool {
        ToolId::Server(Tool::OpenFile | Tool::NavigateBack | Tool::NavigateForward | Tool::RevealInExplorer | Tool::SelectTerminal | Tool::OpenProjectMemory | Tool::OpenTest | Tool::OpenTestOutput) => Ok(true),
        ToolId::Server(Tool::OpenTerminal) => args.boolean("select", true),
        _ => Ok(false),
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
        Tool::RunTests => test_runs::run_tests(ide, here()?, args).await,
        Tool::FindTests => test_runs::find_tests(here()?, args).await,
        Tool::ListTestRuns => test_runs::list_test_runs(here()?),
        Tool::GetTestRun => test_runs::get_test_run(here()?, args).await,
        Tool::StopTestRun => test_runs::stop_test_run(here()?, args),
        Tool::ChooseTestMachine => test_runs::choose_test_machine(ide, here()?, args),
        Tool::DeleteTestCopy => test_runs::delete_test_copy(ide, here()?, args).await,
        Tool::ChooseTestCommand => test_runs::choose_test_command(ide, here()?, args),
        Tool::RemoveTestCommand => test_runs::remove_test_command(ide, here()?, args),
        Tool::OpenTest => test_runs::open_test(ide, here()?, args),
        Tool::OpenTestOutput => test_runs::open_test_output(ide, here()?, args),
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
        Tool::OpenProject => projects::open_project(ide, args).await,
        Tool::ListWorktrees => projects::list_worktrees(ide, here()?).await,
        Tool::SwitchWorktree => projects::switch_worktree(ide, here()?, args).await,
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
        Tool::GoToDefinition => symbols::go_to_definition(here()?, args).await,
        Tool::GoToImplementation => symbols::go_to_implementation(here()?, args).await,
        Tool::FindReferences => symbols::find_references(here()?, args).await,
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
        Tool::ListMachines => Ok(projects::list_machines(ide).await),
        Tool::RemoveMachine => projects::remove_machine(ide, args).await,
        Tool::RemoveParent => projects::change_callers(ide, args, CallerChange::Remove).await,
        Tool::BlockParent => projects::change_callers(ide, args, CallerChange::Block).await,
        Tool::UnblockParent => projects::change_callers(ide, args, CallerChange::Unblock).await,
        Tool::SetTestMachine => projects::set_test_machine(ide, args).await,
        Tool::WaitForEvents => activity::wait_for_events(ide, here()?, args).await,
        Tool::GetEditorContext => activity::get_editor_context(ide, here()?),
        Tool::GetAgentInstructions => instructions::get_agent_instructions(&Calling::external()),
        Tool::OpenAgentInstructions => instructions::open_agent_instructions(ide),
        Tool::GetProjectMemory => memory::get_project_memory(here()?),
        Tool::SaveProjectMemory => memory::save_project_memory(here()?, args),
        Tool::DeleteProjectMemory => memory::delete_project_memory(here()?, args),
        Tool::OpenProjectMemory => memory::open_project_memory(here()?),
        Tool::GetPhoneNotifications => phone::get_phone_notifications(ide),
        Tool::SetPhoneNotifications => phone::set_phone_notifications(ide, args).await,
        Tool::ListChatThreads => chat::list_chat_threads(ide, here()?).await,
        Tool::ListThreadWorkspaces => chat::list_thread_workspaces(ide, here()?).await,
        Tool::SendChatMessage => chat::send_chat_message(ide, here()?, args).await,
        Tool::GetChatThread => chat::get_chat_thread(ide, here()?, args).await,
        Tool::ReportResult => chat::report_result(args).await,
        Tool::StopChat => chat::stop_chat(ide, here()?, args).await,
        Tool::StopBackgroundTask => chat::stop_background_task(ide, here()?, args).await,
        Tool::CloseChatThread => chat::close_chat_thread(ide, here()?, args).await,
        Tool::SetChatThread => chat::set_chat_thread(ide, here()?, args).await,
        Tool::ListChatModels => chat::list_chat_models(args).await,
        Tool::AnswerChatRequest => chat::answer_chat_request(ide, here()?, args).await,
        Tool::ManageChatQueue => chat::manage_chat_queue(ide, here()?, args).await,
        Tool::RetryChatTurn => chat::retry_chat_turn(ide, here()?, args).await,
        Tool::GetChatAgentInfo => chat::get_chat_agent_info(ide, here()?, args).await,
        Tool::ResetChatAgentLimits => chat::reset_chat_agent_limits(args).await,
        Tool::ListProjectForms => Ok(projects::list_project_forms(ide)),
        Tool::TestProjectForm => projects::test_project_form(ide, args).await,
        Tool::CreateProject => projects::create_project(ide, args).await,
        Tool::EditProject => projects::edit_project(ide, here()?, args),
        Tool::GetTree => views::get_tree(here()?, args).await,
        Tool::RefreshTree => views::refresh_tree(here()?, args).await,
        Tool::RunTreeAction => views::run_tree_action(here()?, args).await,
        Tool::OpenQuery => views::open_query(here()?, args),
        Tool::RunQuery => views::run_query(here()?, args).await,
        Tool::CancelQuery => views::cancel_query(here()?),
        Tool::ListQueryContexts => views::list_query_contexts(here()?).await,
        Tool::SetQueryContext => views::set_query_context(here()?, args),
        Tool::GetQuery => views::get_query(here()?, args),
        Tool::SetQueryText => views::set_query_text(here()?, args),
        Tool::CloseQuery => views::close_query(here()?, args),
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
