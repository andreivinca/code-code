//! The tools agents can call: their names, their descriptions for `tools/list`
//! and the arguments of a call. `handlers` runs them.

mod args;
mod definitions;
mod id;
mod plugin;
mod schema;

use serde_json::{Value, json};
use strum::{EnumIter, EnumString, IntoEnumIterator as _, IntoStaticStr};

pub use args::ToolArgs;
pub(crate) use id::ToolId;
pub(crate) use plugin::PluginTool;

use schema::machine;

use code_code_core::plugin::Capabilities;

use crate::caller::Caller;

/// Every tool of the server, in the order `tools/list` reports them; a tool's name is
/// its variant's in snake_case. Adding a variant makes the compiler ask for its
/// description in `definitions`, whether it acts on a project, and its handler in `handlers`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, EnumIter, EnumString, IntoStaticStr)]
#[strum(serialize_all = "snake_case")]
pub enum Tool {
    ListProjects,
    GetStatus,
    Build,
    GetBuildErrors,
    Start,
    Stop,
    Restart,
    GetTerminalOutput,
    ListTerminals,
    OpenTerminal,
    SelectTerminal,
    CloseTerminal,
    ExecuteTerminalCommand,
    SendTerminalInput,
    PasteTerminalImage,
    RenameTerminal,
    MoveTerminal,
    SelectTerminalText,
    GetTerminalSelection,
    SetBottomPanelVisibility,
    SetRunOptions,
    OpenProject,
    ListWorktrees,
    SwitchWorktree,
    OpenFile,
    NavigateBack,
    NavigateForward,
    RevealInExplorer,
    SetBreakpoints,
    ListBreakpoints,
    GetDebugState,
    Continue,
    Step,
    Pause,
    Evaluate,
    AddWatch,
    RemoveWatch,
    GetWatches,
    CreateFile,
    CreateFolder,
    Rename,
    Move,
    CopyFile,
    Delete,
    GoToDefinition,
    GoToImplementation,
    FindReferences,
    GetFileOutline,
    GetHover,
    SearchSymbols,
    GetSymbol,
    EditSymbol,
    RenameSymbol,
    GetCodeActions,
    ApplyCodeAction,
    GetDiagnostics,
    ReadFile,
    EditFile,
    WriteFile,
    SaveFile,
    SaveAll,
    CloseFile,
    ReloadFile,
    MoveFileTab,
    SetFileView,
    SearchFiles,
    ListFiles,
    RunExplorerAction,
    GetGitChanges,
    RevertGitChanges,
    ListBranches,
    SwitchBranch,
    CloseProject,
    MoveProject,
    ListMachines,
    RemoveMachine,
    WaitForEvents,
    GetEditorContext,
    GetAgentInstructions,
    OpenAgentInstructions,
    ListChatThreads,
    ListThreadWorkspaces,
    SendChatMessage,
    GetChatThread,
    StopChat,
    SetChatThread,
    ListChatModels,
    AnswerChatRequest,
    ManageChatQueue,
    RetryChatTurn,
    GetChatAgentInfo,
    ListProjectForms,
    TestProjectForm,
    CreateProject,
    GetTree,
    RefreshTree,
    RunTreeAction,
    OpenQuery,
    RunQuery,
    CancelQuery,
    ListQueryContexts,
    SetQueryContext,
    GetQueryCompletions,
    ListViews,
    GetView,
    EditView,
    GetViewChanges,
    ApplyViewChanges,
    RefreshView,
    SelectView,
    CloseView,
    ExportView,
    EditProject,
    PublishArtifact,
    ListArtifacts,
    GetArtifact,
    CopyToClipboard,
}

impl Tool {
    pub fn name(self) -> &'static str {
        self.into()
    }

    pub fn from_name(name: &str) -> Option<Tool> {
        name.parse().ok()
    }

    /// What the tool acts on, which decides where a call of it is routed.
    pub fn scope(self) -> Scope {
        match self {
            Tool::ListProjects | Tool::OpenProject | Tool::ListMachines | Tool::RemoveMachine | Tool::GetAgentInstructions
            | Tool::OpenAgentInstructions | Tool::ListProjectForms | Tool::TestProjectForm | Tool::CreateProject | Tool::PublishArtifact
            | Tool::ListArtifacts | Tool::GetArtifact | Tool::CopyToClipboard => Scope::Global,
            Tool::CloseProject | Tool::MoveProject => Scope::Entry,
            Tool::ListWorktrees | Tool::SwitchWorktree | Tool::EditProject | Tool::ListChatThreads | Tool::ListThreadWorkspaces
            | Tool::SendChatMessage | Tool::GetChatThread | Tool::StopChat | Tool::SetChatThread | Tool::ListChatModels
            | Tool::AnswerChatRequest | Tool::ManageChatQueue | Tool::RetryChatTurn | Tool::GetChatAgentInfo => Scope::Owner,
            Tool::GetStatus | Tool::Build | Tool::GetBuildErrors | Tool::Start | Tool::Stop | Tool::Restart
            | Tool::GetTerminalOutput | Tool::ListTerminals | Tool::OpenTerminal | Tool::SelectTerminal | Tool::CloseTerminal
            | Tool::ExecuteTerminalCommand | Tool::SendTerminalInput | Tool::PasteTerminalImage | Tool::RenameTerminal
            | Tool::MoveTerminal | Tool::SelectTerminalText | Tool::GetTerminalSelection | Tool::SetBottomPanelVisibility
            | Tool::SetRunOptions | Tool::OpenFile | Tool::NavigateBack | Tool::NavigateForward | Tool::RevealInExplorer
            | Tool::SetBreakpoints | Tool::ListBreakpoints | Tool::GetDebugState | Tool::Continue | Tool::Step | Tool::Pause
            | Tool::Evaluate | Tool::AddWatch | Tool::RemoveWatch | Tool::GetWatches | Tool::CreateFile | Tool::CreateFolder
            | Tool::Rename | Tool::Move | Tool::CopyFile | Tool::Delete | Tool::GoToDefinition | Tool::GoToImplementation
            | Tool::FindReferences | Tool::GetFileOutline | Tool::GetHover | Tool::SearchSymbols | Tool::GetSymbol | Tool::EditSymbol
            | Tool::RenameSymbol | Tool::GetCodeActions | Tool::ApplyCodeAction | Tool::GetDiagnostics | Tool::ReadFile
            | Tool::EditFile | Tool::WriteFile | Tool::SaveFile | Tool::SaveAll | Tool::CloseFile | Tool::ReloadFile
            | Tool::MoveFileTab | Tool::SetFileView | Tool::SearchFiles | Tool::ListFiles | Tool::RunExplorerAction
            | Tool::GetGitChanges | Tool::RevertGitChanges | Tool::ListBranches | Tool::SwitchBranch | Tool::WaitForEvents
            | Tool::GetEditorContext | Tool::GetTree | Tool::RefreshTree | Tool::RunTreeAction | Tool::OpenQuery | Tool::RunQuery
            | Tool::CancelQuery | Tool::ListQueryContexts | Tool::SetQueryContext | Tool::GetQueryCompletions | Tool::ListViews
            | Tool::GetView | Tool::EditView | Tool::GetViewChanges | Tool::ApplyViewChanges | Tool::RefreshView | Tool::SelectView
            | Tool::CloseView => Scope::Workspace,
            Tool::ExportView => Scope::Replica,
        }
    }

    /// Whether the tool acts on one project (the one `project` names, else the one the
    /// caller works for, else the active one) rather than on the list of projects.
    pub fn acts_on_project(self) -> bool {
        self.scope() != Scope::Global
    }

    /// Whether a call naming a `machine` runs there: a tool that acts on a project, or
    /// one that acts on what a machine keeps (its artifacts).
    pub fn runs_on_machine(self) -> bool {
        self.scope().runs_where_its_project_does() || matches!(self, Tool::PublishArtifact | Tool::ListArtifacts | Tool::GetArtifact)
    }

    /// Whether the tool's `thread`, when the call gives none, is the chat thread of the
    /// agent calling it.
    pub fn defaults_to_callers_thread(self) -> bool {
        matches!(self, Tool::PublishArtifact | Tool::ListArtifacts)
    }

    /// What a project needs for the tool to act on it; `None` when every project can.
    pub fn needs(self) -> Option<Feature> {
        match self {
            Tool::Build | Tool::GetBuildErrors | Tool::Start | Tool::Stop | Tool::Restart | Tool::SetRunOptions | Tool::SetBreakpoints
            | Tool::ListBreakpoints | Tool::GetDebugState | Tool::Continue | Tool::Step | Tool::Pause | Tool::Evaluate | Tool::AddWatch
            | Tool::RemoveWatch | Tool::GetWatches => Some(Feature::Runs),
            Tool::ListWorktrees | Tool::SwitchWorktree | Tool::OpenFile | Tool::NavigateBack | Tool::NavigateForward | Tool::RevealInExplorer
            | Tool::CreateFile | Tool::CreateFolder | Tool::Rename | Tool::Move | Tool::CopyFile | Tool::Delete | Tool::GoToDefinition
            | Tool::GoToImplementation | Tool::FindReferences | Tool::GetFileOutline | Tool::GetHover | Tool::SearchSymbols | Tool::GetSymbol | Tool::EditSymbol | Tool::RenameSymbol | Tool::GetCodeActions | Tool::ApplyCodeAction | Tool::GetDiagnostics | Tool::ReadFile
            | Tool::EditFile | Tool::WriteFile | Tool::ReloadFile | Tool::MoveFileTab | Tool::SetFileView | Tool::SearchFiles
            | Tool::ListFiles | Tool::RunExplorerAction | Tool::GetGitChanges | Tool::RevertGitChanges | Tool::ListBranches | Tool::SwitchBranch => Some(Feature::Files),
            Tool::GetTree | Tool::RefreshTree | Tool::RunTreeAction => Some(Feature::Tree),
            Tool::OpenQuery | Tool::RunQuery | Tool::CancelQuery | Tool::ListQueryContexts | Tool::SetQueryContext
            | Tool::GetQueryCompletions => Some(Feature::Queries),
            Tool::ListViews | Tool::GetView | Tool::EditView | Tool::GetViewChanges | Tool::ApplyViewChanges | Tool::RefreshView
            | Tool::SelectView | Tool::CloseView | Tool::ExportView => Some(Feature::Views),
            Tool::GetTerminalOutput | Tool::ListTerminals | Tool::OpenTerminal | Tool::SelectTerminal | Tool::CloseTerminal
            | Tool::ExecuteTerminalCommand | Tool::SendTerminalInput | Tool::PasteTerminalImage | Tool::RenameTerminal | Tool::MoveTerminal
            | Tool::SelectTerminalText | Tool::GetTerminalSelection | Tool::SetBottomPanelVisibility => Some(Feature::Terminals),
            Tool::ListProjects | Tool::GetStatus | Tool::OpenProject
            | Tool::SaveFile | Tool::SaveAll | Tool::CloseFile | Tool::CloseProject | Tool::MoveProject | Tool::ListMachines
            | Tool::RemoveMachine | Tool::WaitForEvents | Tool::GetEditorContext | Tool::GetAgentInstructions | Tool::OpenAgentInstructions
            | Tool::ListChatThreads | Tool::ListThreadWorkspaces | Tool::SendChatMessage | Tool::GetChatThread | Tool::StopChat | Tool::SetChatThread
            | Tool::ListChatModels | Tool::AnswerChatRequest | Tool::ManageChatQueue | Tool::RetryChatTurn | Tool::GetChatAgentInfo
            | Tool::ListProjectForms | Tool::TestProjectForm | Tool::CreateProject | Tool::EditProject | Tool::PublishArtifact
            | Tool::ListArtifacts | Tool::GetArtifact | Tool::CopyToClipboard => None,
        }
    }

    /// Whether the tool only changes what a person sees of the project (the tab shown,
    /// the order of tabs, a highlight), which the work itself never needs.
    pub fn is_ui(self) -> bool {
        matches!(
            self,
            Tool::OpenFile
                | Tool::NavigateBack
                | Tool::NavigateForward
                | Tool::RevealInExplorer
                | Tool::SelectTerminal
                | Tool::MoveTerminal
                | Tool::SelectTerminalText
                | Tool::SetBottomPanelVisibility
                | Tool::MoveFileTab
                | Tool::SetFileView
                | Tool::MoveProject
                | Tool::OpenAgentInstructions
                | Tool::SelectView
        )
    }

    /// What `tools/list` says of the tool: its definition, with the `machine` argument
    /// when it runs on a machine, marked when it is a UI tool.
    fn listed(self) -> Value {
        let mut definition = self.definition();
        if self.runs_on_machine() {
            definition["inputSchema"]["properties"]["machine"] = machine();
        }
        if self.is_ui() {
            ui_tool(definition)
        } else {
            definition
        }
    }
}

/// What a tool acts on ([`Tool::scope`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Scope {
    /// No project: the list of projects, machines, settings, artifacts.
    Global,
    /// A project's entry in this machine's list (closing it, moving it), wherever the
    /// project runs.
    Entry,
    /// A project as its chat and its configuration know it: the original, whichever
    /// workspace the caller's thread works in. A remote project's machine runs the call.
    Owner,
    /// One of a project's workspaces: the one the caller's thread works in, else the
    /// original. A remote project's machine runs the call.
    Workspace,
    /// What one of a project's workspaces shows, read here: a remote project's from
    /// its copy on this machine.
    Replica,
}

impl Scope {
    /// Whether a call for a remote project runs on that project's machine.
    pub fn runs_where_its_project_does(self) -> bool {
        matches!(self, Scope::Owner | Scope::Workspace)
    }
}

/// What a project has that some tools need ([`Tool::needs`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq, EnumIter)]
pub enum Feature {
    /// Files, in the explorer.
    Files,
    /// A run menu: it builds, runs and debugs.
    Runs,
    /// A tree in place of the files (a server's databases).
    Tree,
    /// Texts that run (queries).
    Queries,
    /// Its plugin's grids and texts (rows, designs, results).
    Views,
    /// Terminals, in the bottom panel.
    Terminals,
}

impl Feature {
    /// Every feature.
    pub const ALL: [Feature; 6] = [Feature::Files, Feature::Runs, Feature::Tree, Feature::Queries, Feature::Views, Feature::Terminals];

    /// What some project can have, when the plugins registered can show `capabilities`
    /// besides files: every project of files has files, a run menu and terminals.
    pub fn offered(capabilities: Capabilities) -> Vec<Feature> {
        let has = |feature: &Feature| match feature {
            Feature::Files | Feature::Runs | Feature::Terminals => true,
            Feature::Tree => capabilities.tree,
            Feature::Queries => capabilities.runs_text,
            Feature::Views => capabilities.tree || capabilities.runs_text,
        };
        Feature::iter().filter(has).collect()
    }

    /// What a project lacking it lacks, as an error says it.
    pub fn noun(self) -> &'static str {
        match self {
            Feature::Files => "files",
            Feature::Runs => "run menu",
            Feature::Tree => "tree in place of files",
            Feature::Queries => "documents that run",
            Feature::Views => "views",
            Feature::Terminals => "terminals",
        }
    }
}

/// What `tools/list` answers: the server's tools, then the window's, then the plugins'.
/// For an agent of a project's chat ([`Caller`]), only the tools its project can take;
/// for another caller, those some project of the plugins registered can take (`offered`).
pub(super) fn catalog(plugin_tools: &[PluginTool], window_tools: &[Value], caller: Option<&Caller>, offered: &[Feature]) -> Vec<Value> {
    let takes = |feature: Feature| match caller {
        Some(caller) => caller.has(feature),
        None => offered.contains(&feature),
    };
    let tools = Tool::iter().filter(|tool| tool.needs().is_none_or(takes));
    let window = window_tools.iter().cloned().map(ui_tool);
    let plugins = plugin_tools.iter().filter(|tool| caller.is_none_or(|caller| tool.id.is_for(&caller.kind)));
    tools.map(Tool::listed).chain(window).chain(plugins.map(|tool| tool.definition.clone())).collect()
}

/// What the description of a UI tool starts with.
const UI_PREFIX: &str = "UI tool: ";

/// Mark `definition` as a UI tool's: it only changes what a person sees, to show them
/// what is happening, and is never needed for the work. Its description starts with
/// [`UI_PREFIX`], and its `_meta` gives its category.
fn ui_tool(mut definition: Value) -> Value {
    let description = definition["description"].as_str().unwrap_or_default();
    definition["description"] = json!(format!("{UI_PREFIX}{description}"));
    definition["_meta"] = json!({ "code-code/category": "ui" });
    definition
}

#[cfg(test)]
mod tests {
    use serde_json::json;
    use strum::IntoEnumIterator as _;

    use super::Tool;

    #[test]
    fn every_tool_is_listed_under_its_own_name() {
        let listed: Vec<String> = super::catalog(&[], &[], None, &super::Feature::ALL).iter().map(|t| t["name"].as_str().unwrap_or_default().to_string()).collect();
        let names: Vec<&str> = Tool::iter().map(Tool::name).collect();
        assert_eq!(listed, names);
        for tool in Tool::iter() {
            assert_eq!(Tool::from_name(tool.name()), Some(tool));
        }
        assert_eq!(Tool::from_name("nope"), None);
    }

    #[test]
    fn the_tools_keep_their_names_and_their_order() {
        let expected = [
            "list_projects", "get_status", "build", "get_build_errors", "start", "stop", "restart",
            "get_terminal_output", "list_terminals", "open_terminal", "select_terminal", "close_terminal",
            "execute_terminal_command", "send_terminal_input", "paste_terminal_image", "rename_terminal",
            "move_terminal", "select_terminal_text", "get_terminal_selection", "set_bottom_panel_visibility",
            "set_run_options", "open_project", "list_worktrees", "switch_worktree", "open_file", "navigate_back",
            "navigate_forward", "reveal_in_explorer", "set_breakpoints", "list_breakpoints", "get_debug_state",
            "continue", "step", "pause", "evaluate", "add_watch", "remove_watch", "get_watches", "create_file",
            "create_folder", "rename", "move", "copy_file", "delete", "go_to_definition", "go_to_implementation", "find_references", "get_file_outline", "get_hover",
            "search_symbols", "get_symbol", "edit_symbol", "rename_symbol", "get_code_actions", "apply_code_action", "get_diagnostics", "read_file", "edit_file",
            "write_file", "save_file", "save_all", "close_file", "reload_file", "move_file_tab", "set_file_view", "search_files", "list_files",
            "run_explorer_action", "get_git_changes", "revert_git_changes", "list_branches", "switch_branch", "close_project",
            "move_project", "list_machines", "remove_machine", "wait_for_events", "get_editor_context",
            "get_agent_instructions", "open_agent_instructions", "list_chat_threads", "list_thread_workspaces", "send_chat_message",
            "get_chat_thread", "stop_chat", "set_chat_thread", "list_chat_models", "answer_chat_request",
            "manage_chat_queue", "retry_chat_turn", "get_chat_agent_info", "list_project_forms", "test_project_form",
            "create_project", "get_tree", "refresh_tree", "run_tree_action", "open_query", "run_query", "cancel_query",
            "list_query_contexts", "set_query_context", "get_query_completions", "list_views", "get_view", "edit_view",
            "get_view_changes", "apply_view_changes", "refresh_view", "select_view", "close_view",
            "export_view", "edit_project", "publish_artifact", "list_artifacts", "get_artifact",
            "copy_to_clipboard",
        ];
        let listed: Vec<String> = super::catalog(&[], &[], None, &super::Feature::ALL).iter().map(|t| t["name"].as_str().unwrap_or_default().to_string()).collect();
        assert_eq!(listed, expected);
    }

    #[test]
    fn a_caller_in_no_project_is_offered_only_what_registered_plugins_give() {
        use code_code_core::plugin::Capabilities;
        let names = |capabilities| -> Vec<String> {
            super::catalog(&[], &[], None, &super::Feature::offered(capabilities)).iter().map(|t| t["name"].as_str().unwrap_or_default().to_string()).collect()
        };
        let files_only = names(Capabilities::default());
        assert!(files_only.iter().any(|name| name == "build") && files_only.iter().any(|name| name == "read_file"));
        assert!(!files_only.iter().any(|name| ["get_tree", "run_query", "get_view"].contains(&name.as_str())), "{files_only:?}");
        let with_tree = names(Capabilities { tree: true, ..Capabilities::default() });
        assert!(with_tree.iter().any(|name| name == "get_tree") && with_tree.iter().any(|name| name == "get_view") && !with_tree.iter().any(|name| name == "run_query"));
    }

    #[test]
    fn ui_tools_say_so_and_the_others_do_not() {
        let window_tool = json!({ "name": "select_right_panel_tab", "description": "Show a tab." });
        let listed = super::catalog(&[], &[window_tool], None, &super::Feature::ALL);
        let find = |name: &str| listed.iter().find(|t| t["name"] == name).cloned().unwrap_or_default();
        for name in ["select_right_panel_tab", "open_file", "reveal_in_explorer", "set_file_view"] {
            assert!(find(name)["description"].as_str().unwrap_or_default().starts_with("UI tool: "), "{name}");
            assert_eq!(find(name)["_meta"]["code-code/category"], "ui", "{name}");
        }
        assert!(!find("get_git_changes")["description"].as_str().unwrap_or_default().starts_with("UI tool: "));
        assert!(find("get_git_changes").get("_meta").is_none());
    }
}
