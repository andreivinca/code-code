//! The tools agents can call: their names, their descriptions for `tools/list`
//! and the arguments of a call. `handlers` runs them.

use std::path::{Path, PathBuf};

use code_code_core::paths;
use serde_json::{Value, json};

/// Every tool of the server. Adding a variant makes the compiler ask for its
/// name, its description here and its handler in `handlers`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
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
    ReadFile,
    EditFile,
    WriteFile,
    SaveFile,
    SaveAll,
    CloseFile,
    MoveFileTab,
    SearchFiles,
    ListFiles,
    RunExplorerAction,
    GetGitChanges,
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
}

impl Tool {
    /// Every tool, in the order `tools/list` reports them. A new tool goes here too.
    const ALL: [Tool; 66] = [
        Tool::ListProjects,
        Tool::GetStatus,
        Tool::Build,
        Tool::GetBuildErrors,
        Tool::Start,
        Tool::Stop,
        Tool::Restart,
        Tool::GetTerminalOutput,
        Tool::ListTerminals,
        Tool::OpenTerminal,
        Tool::SelectTerminal,
        Tool::CloseTerminal,
        Tool::ExecuteTerminalCommand,
        Tool::SendTerminalInput,
        Tool::PasteTerminalImage,
        Tool::RenameTerminal,
        Tool::MoveTerminal,
        Tool::SelectTerminalText,
        Tool::GetTerminalSelection,
        Tool::SetBottomPanelVisibility,
        Tool::SetRunOptions,
        Tool::OpenProject,
        Tool::ListWorktrees,
        Tool::SwitchWorktree,
        Tool::OpenFile,
        Tool::NavigateBack,
        Tool::NavigateForward,
        Tool::RevealInExplorer,
        Tool::SetBreakpoints,
        Tool::ListBreakpoints,
        Tool::GetDebugState,
        Tool::Continue,
        Tool::Step,
        Tool::Pause,
        Tool::Evaluate,
        Tool::AddWatch,
        Tool::RemoveWatch,
        Tool::GetWatches,
        Tool::CreateFile,
        Tool::CreateFolder,
        Tool::Rename,
        Tool::Move,
        Tool::CopyFile,
        Tool::Delete,
        Tool::GoToDefinition,
        Tool::ReadFile,
        Tool::EditFile,
        Tool::WriteFile,
        Tool::SaveFile,
        Tool::SaveAll,
        Tool::CloseFile,
        Tool::MoveFileTab,
        Tool::SearchFiles,
        Tool::ListFiles,
        Tool::RunExplorerAction,
        Tool::GetGitChanges,
        Tool::ListBranches,
        Tool::SwitchBranch,
        Tool::CloseProject,
        Tool::MoveProject,
        Tool::ListMachines,
        Tool::RemoveMachine,
        Tool::WaitForEvents,
        Tool::GetEditorContext,
        Tool::GetAgentInstructions,
        Tool::OpenAgentInstructions,
    ];

    pub fn name(self) -> &'static str {
        match self {
            Tool::ListProjects => "list_projects",
            Tool::GetStatus => "get_status",
            Tool::Build => "build",
            Tool::GetBuildErrors => "get_build_errors",
            Tool::Start => "start",
            Tool::Stop => "stop",
            Tool::Restart => "restart",
            Tool::GetTerminalOutput => "get_terminal_output",
            Tool::ListTerminals => "list_terminals",
            Tool::OpenTerminal => "open_terminal",
            Tool::SelectTerminal => "select_terminal",
            Tool::CloseTerminal => "close_terminal",
            Tool::ExecuteTerminalCommand => "execute_terminal_command",
            Tool::SendTerminalInput => "send_terminal_input",
            Tool::PasteTerminalImage => "paste_terminal_image",
            Tool::RenameTerminal => "rename_terminal",
            Tool::MoveTerminal => "move_terminal",
            Tool::SelectTerminalText => "select_terminal_text",
            Tool::GetTerminalSelection => "get_terminal_selection",
            Tool::SetBottomPanelVisibility => "set_bottom_panel_visibility",
            Tool::SetRunOptions => "set_run_options",
            Tool::OpenProject => "open_project",
            Tool::ListWorktrees => "list_worktrees",
            Tool::SwitchWorktree => "switch_worktree",
            Tool::OpenFile => "open_file",
            Tool::NavigateBack => "navigate_back",
            Tool::NavigateForward => "navigate_forward",
            Tool::RevealInExplorer => "reveal_in_explorer",
            Tool::SetBreakpoints => "set_breakpoints",
            Tool::ListBreakpoints => "list_breakpoints",
            Tool::GetDebugState => "get_debug_state",
            Tool::Continue => "continue",
            Tool::Step => "step",
            Tool::Pause => "pause",
            Tool::Evaluate => "evaluate",
            Tool::AddWatch => "add_watch",
            Tool::RemoveWatch => "remove_watch",
            Tool::GetWatches => "get_watches",
            Tool::CreateFile => "create_file",
            Tool::CreateFolder => "create_folder",
            Tool::Rename => "rename",
            Tool::Move => "move",
            Tool::CopyFile => "copy_file",
            Tool::Delete => "delete",
            Tool::GoToDefinition => "go_to_definition",
            Tool::ReadFile => "read_file",
            Tool::EditFile => "edit_file",
            Tool::WriteFile => "write_file",
            Tool::SaveFile => "save_file",
            Tool::SaveAll => "save_all",
            Tool::CloseFile => "close_file",
            Tool::MoveFileTab => "move_file_tab",
            Tool::SearchFiles => "search_files",
            Tool::ListFiles => "list_files",
            Tool::RunExplorerAction => "run_explorer_action",
            Tool::GetGitChanges => "get_git_changes",
            Tool::ListBranches => "list_branches",
            Tool::SwitchBranch => "switch_branch",
            Tool::CloseProject => "close_project",
            Tool::MoveProject => "move_project",
            Tool::ListMachines => "list_machines",
            Tool::RemoveMachine => "remove_machine",
            Tool::WaitForEvents => "wait_for_events",
            Tool::GetEditorContext => "get_editor_context",
            Tool::GetAgentInstructions => "get_agent_instructions",
            Tool::OpenAgentInstructions => "open_agent_instructions",
        }
    }

    pub fn from_name(name: &str) -> Option<Tool> {
        Tool::ALL.into_iter().find(|tool| tool.name() == name)
    }

    /// Whether the tool acts on one project (the one `project` names, else the active
    /// one) rather than on the list of projects. Such a call for a remote project runs
    /// where that project runs, and one that names a `machine` runs on that machine.
    pub fn acts_on_project(self) -> bool {
        !matches!(
            self,
            Tool::ListProjects
                | Tool::OpenProject
                | Tool::CloseProject
                | Tool::MoveProject
                | Tool::ListMachines
                | Tool::RemoveMachine
                | Tool::GetAgentInstructions
                | Tool::OpenAgentInstructions
        )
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
                | Tool::MoveProject
                | Tool::OpenAgentInstructions
        )
    }

    /// What `tools/list` says of the tool: its definition, with the `machine` argument
    /// when it acts on a project, marked when it is a UI tool.
    fn listed(self) -> Value {
        let mut definition = self.definition();
        if self.acts_on_project() {
            definition["inputSchema"]["properties"]["machine"] = machine();
        }
        if self.is_ui() {
            ui_tool(definition)
        } else {
            definition
        }
    }

    /// The tool as `tools/list` describes it: name, title, description and input schema.
    fn definition(self) -> Value {
        let name = self.name();
        match self {
            Tool::ListProjects => json!({
                "name": name,
                "title": "List projects",
                "description": "The projects open in code-code (solutions, folders), with their kind, path, git branch and whether they are building or running.",
                "inputSchema": schema(json!({}), &[]),
                "annotations": { "readOnlyHint": true },
            }),
            Tool::GetStatus => json!({
                "name": name,
                "title": "Get project status",
                "description": "A project's state: its kind, open files, terminal metadata and bottom_panel (every tab, including Debug and its sections), and for a project that builds and runs, `run`: idle/building/running, what start runs, the run options (sections such as Startup and Configuration, each choice with its id and whether it is selected) and the last build's counts.",
                "inputSchema": schema(json!({ "project": project() }), &[]),
                "annotations": { "readOnlyHint": true },
            }),
            Tool::Build => json!({
                "name": name,
                "title": "Build",
                "description": "Build the project (or only what start runs) in a Build terminal tab. Returns success and the compiler errors and warnings with file, line and column.",
                "inputSchema": schema(json!({
                    "project": project(),
                    "target": { "type": "string", "enum": ["all", "startup"], "description": "What to build: the whole project, or what start runs (default all).", "default": "all" },
                    "rebuild": { "type": "boolean", "description": "Rebuild everything (--no-incremental).", "default": false },
                    "wait": wait("the build finishes", true),
                    "timeout_seconds": timeout(600),
                }), &[]),
            }),
            Tool::GetBuildErrors => json!({
                "name": name,
                "title": "Get build errors",
                "description": "The errors and warnings of the project's last build.",
                "inputSchema": schema(json!({ "project": project() }), &[]),
                "annotations": { "readOnlyHint": true },
            }),
            Tool::Start => json!({
                "name": name,
                "title": "Start (F5)",
                "description": "Build what the project starts (its startup projects) and run them, each in its own terminal tab, like F5 in Visual Studio. Optionally choose run options in this call; these choices are remembered. Returns the build result; when it succeeded the apps are running. With `debug` they run under the debugger: set breakpoints first, then wait for a stop with get_debug_state.",
                "inputSchema": schema(json!({ "project": project(), "options": run_options(), "debug": debug(), "wait": wait("the build finishes and the apps start", true), "timeout_seconds": timeout(600) }), &[]),
            }),
            Tool::Stop => json!({
                "name": name,
                "title": "Stop",
                "description": "Stop the build and the running apps of a project (Shift+F5).",
                "inputSchema": schema(json!({ "project": project() }), &[]),
            }),
            Tool::Restart => json!({
                "name": name,
                "title": "Restart",
                "description": "Stop the running apps, rebuild and start them again (Ctrl+Shift+F5). Optionally choose run options; invalid choices are rejected before stopping the apps.",
                "inputSchema": schema(json!({ "project": project(), "options": run_options(), "debug": debug(), "wait": wait("the build finishes and the apps start", true), "timeout_seconds": timeout(600) }), &[]),
            }),
            Tool::GetTerminalOutput => json!({
                "name": name,
                "title": "Get terminal output",
                "description": "Read a shell, build, app-output or Debug tab. Defaults to the actual selected bottom-panel tab. Returns tab metadata, total_lines and text (scrollback included). For Debug, text is the selected section and debug contains cached call-stack/locals/watch rows; use the debugger tools to request fresh or deeper values.",
                "inputSchema": schema(json!({
                    "project": project(),
                    "terminal": terminal(),
                    "tail_lines": { "type": "integer", "minimum": 0, "description": "Only the last N lines (default 200, 0 for all).", "default": 200 },
                }), &[]),
                "annotations": { "readOnlyHint": true },
            }),
            Tool::ListTerminals => json!({
                "name": name, "title": "List terminals and bottom-panel tabs",
                "description": "List every bottom-panel tab in one project: shells, builds, app output and Debug (including its sections). Returns visible, active_tab and tabs with lifetime-stable ids, legacy terminal indexes, titles, kinds, selected/running flags, exit codes and accepts_input/closable capabilities. Use an id when tabs have duplicate titles or indexes may change.",
                "inputSchema": schema(json!({ "project": project() }), &[]),
                "annotations": { "readOnlyHint": true },
            }),
            Tool::OpenTerminal => json!({
                "name": name, "title": "Open terminal",
                "description": "Open a new default shell in a project's bottom panel. Optionally set its title, initial cwd, and a command to submit immediately. Selects the new tab by default; select=false preserves the current selection when one exists. Returns metadata with its stable id. The process persists for later commands; an initial command is asynchronous and submitted does not mean it has completed.",
                "inputSchema": schema(json!({
                    "project": project(), "title": { "type": "string", "minLength": 1 },
                    "cwd": { "type": "string", "description": "Initial working directory; relative paths are relative to the project. Defaults to the project folder." },
                    "command": { "type": "string", "minLength": 1, "description": "Optional initial command, followed by Enter." },
                    "select": { "type": "boolean", "default": true },
                }), &[]),
                "annotations": { "destructiveHint": true, "idempotentHint": false, "openWorldHint": true },
            }),
            Tool::SelectTerminal => json!({
                "name": name, "title": "Select bottom-panel tab",
                "description": "Select a terminal or Debug tab, show the bottom panel and switch to its project. Optionally choose a Debug section (call_stack, locals, watch). Returns selected tab metadata.",
                "inputSchema": schema(json!({ "project": project(), "terminal": terminal(), "section": { "type": "string", "enum": ["call_stack", "locals", "watch"] } }), &["terminal"]),
                "annotations": { "destructiveHint": false, "idempotentHint": true, "openWorldHint": false },
            }),
            Tool::CloseTerminal => json!({
                "name": name, "title": "Close terminal",
                "description": "Close a shell, build or app-output tab and terminate its process tree/debug target when running, exactly like its close button. Returns the closed tab and updated bottom panel. Debug itself is not closable; use stop to end debugging.",
                "inputSchema": schema(json!({ "project": project(), "terminal": terminal() }), &["terminal"]),
                "annotations": { "destructiveHint": true, "idempotentHint": false, "openWorldHint": false },
            }),
            Tool::ExecuteTerminalCommand => json!({
                "name": name, "title": "Execute terminal command",
                "description": "Submit a command plus Enter to an existing live interactive terminal process, preserving its shell environment and cwd. If another program is running there it receives the line as input. Returns submitted=true and byte count, not command completion or an exit code; read output with get_terminal_output. Rejects exited and debugger-output-only tabs.",
                "inputSchema": schema(json!({ "project": project(), "terminal": terminal(), "command": { "type": "string", "minLength": 1 } }), &["terminal", "command"]),
                "annotations": { "destructiveHint": true, "idempotentHint": false, "openWorldHint": true },
            }),
            Tool::SendTerminalInput => json!({
                "name": name, "title": "Send terminal input",
                "description": "Send raw UTF-8 text or control characters to an existing live PTY, optionally followed by Enter. Use a JSON \\u0003 character for Ctrl+C. No implicit newline or paste processing is added. Give text or press_enter=true. Rejects exited and debugger-output-only tabs. Returns submitted=true and byte count; read output separately.",
                "inputSchema": schema(json!({ "project": project(), "terminal": terminal(), "text": { "type": "string" }, "press_enter": { "type": "boolean", "default": false } }), &["terminal"]),
                "annotations": { "destructiveHint": true, "idempotentHint": false, "openWorldHint": true },
            }),
            Tool::PasteTerminalImage => json!({
                "name": name, "title": "Paste image into terminal",
                "description": "Paste an image into a terminal as pasting one from the clipboard does: the image is saved as a file on the machine the terminal runs on and its path is pasted, which Codex and Claude Code take as the image. Returns the tab and `path`, where the image was saved.",
                "inputSchema": schema(json!({ "project": project(), "terminal": terminal(), "image_base64": { "type": "string", "minLength": 1, "description": "The image file's bytes, base64-encoded." }, "extension": { "type": "string", "default": "png", "description": "The image's file extension: png, jpg, gif, webp..." } }), &["terminal", "image_base64"]),
                "annotations": { "destructiveHint": true, "idempotentHint": false, "openWorldHint": true },
            }),
            Tool::RenameTerminal => json!({
                "name": name, "title": "Rename terminal",
                "description": "Rename a terminal tab without changing its stable id or running process. Debug has a fixed title. Duplicate titles remain addressable by id.",
                "inputSchema": schema(json!({ "project": project(), "terminal": terminal(), "title": { "type": "string", "minLength": 1 } }), &["terminal", "title"]),
                "annotations": { "destructiveHint": false, "idempotentHint": true, "openWorldHint": false },
            }),
            Tool::MoveTerminal => json!({
                "name": name, "title": "Move terminal tab",
                "description": "Move a terminal tab to another place among its panel's terminals, as dragging it does; the tabs between shift over and the same tab stays selected. The Debug tab has a fixed place. Returns the panel's tabs in their new order.",
                "inputSchema": schema(json!({ "project": project(), "terminal": terminal(), "to": { "type": "integer", "minimum": 0, "description": "The zero-based terminal index it moves to." } }), &["terminal", "to"]),
                "annotations": { "destructiveHint": false, "idempotentHint": true, "openWorldHint": false },
            }),
            Tool::SelectTerminalText => json!({
                "name": name, "title": "Select terminal text",
                "description": "Select whole lines of a terminal's output, highlighted where the user sees them and scrolled into view, as dragging over them does. Lines are 1-based and counted from the first line of the full output, as get_terminal_output counts total_lines. Optionally copies them to the clipboard (only when a window runs). Returns the tab metadata and the selected text. The Debug tab has no text selection.",
                "inputSchema": schema(json!({
                    "project": project(), "terminal": terminal(),
                    "first_line": { "type": "integer", "minimum": 1 },
                    "last_line": { "type": "integer", "minimum": 1, "description": "Defaults to first_line." },
                    "copy": { "type": "boolean", "default": false, "description": "Also put the text on the clipboard." },
                }), &["terminal", "first_line"]),
                "annotations": { "destructiveHint": false, "idempotentHint": true, "openWorldHint": false },
            }),
            Tool::GetTerminalSelection => json!({
                "name": name, "title": "Get terminal selection",
                "description": "The text selected in a terminal, for example what the user highlighted to point at. Defaults to the selected bottom-panel tab. Returns the tab metadata and selection (null when nothing is selected).",
                "inputSchema": schema(json!({ "project": project(), "terminal": terminal() }), &[]),
                "annotations": { "readOnlyHint": true },
            }),
            Tool::SetBottomPanelVisibility => json!({
                "name": name, "title": "Show or hide bottom panel",
                "description": "Show or hide a project's bottom panel without closing its tabs or stopping processes. Returns the complete bottom-panel listing.",
                "inputSchema": schema(json!({ "project": project(), "visible": { "type": "boolean" } }), &["visible"]),
                "annotations": { "destructiveHint": false, "idempotentHint": true, "openWorldHint": false },
            }),
            Tool::SetRunOptions => json!({
                "name": name,
                "title": "Set run options",
                "description": "Choose what start runs and how, as the toolbar's run menu does: for a .NET solution the Startup (a startup profile or a runnable project), the Launch profile of a single startup project, and the Configuration (Debug, Release); for a Node.js package the Script of package.json. The sections and their choices are in get_status run.options. Returns the new status.",
                "inputSchema": schema(json!({ "project": project(), "options": run_options() }), &["options"]),
            }),
            Tool::OpenProject => json!({
                "name": name,
                "title": "Open project",
                "description": "Open a project file (.sln, .slnx, .csproj) or a folder as an additional project in code-code and show it, or activate it if already open. A file or folder opens with the plugin that knows it (a folder with a package.json is a Node.js package); any other folder opens as a folder. Does not replace another project. Returns action (added/activated) and the canonical path: pass path as project to other tools; Windows slash styles are interchangeable. Use switch_worktree to replace a project's checkout with its counterpart in another worktree.",
                "inputSchema": schema(json!({
                    "path": { "type": "string", "description": "Absolute path of a .sln/.slnx/project file, or of a folder (e.g. a git worktree)." },
                }), &["path"]),
            }),
            Tool::ListWorktrees => json!({
                "name": name,
                "title": "List git worktrees",
                "description": "The git worktrees of a project's repository: path, branch, and the project already open for it, if any.",
                "inputSchema": schema(json!({ "project": project() }), &[]),
                "annotations": { "readOnlyHint": true },
            }),
            Tool::SwitchWorktree => json!({
                "name": name,
                "title": "Switch project worktree",
                "description": "Replace the selected project's entry with the same solution/project file or folder in another existing, registered worktree of its Git repository. Keeps its relative location; does not create worktrees, change branches or modify Git files. Saves the old session and closes its terminals. Rejects unsaved editor changes and active builds/apps. If the target is already open, activates it and removes the source entry without duplicating it. Returns mode=replace, changed, reused_existing, previous_path, worktree and canonical target path (pass path as project in later calls).",
                "inputSchema": schema(json!({
                    "project": project(),
                    "worktree": { "type": "string", "description": "Path of an existing worktree root from list_worktrees. Windows forward/backslashes are both accepted." },
                }), &["worktree"]),
                "annotations": { "destructiveHint": true, "idempotentHint": false, "openWorldHint": false },
            }),
            Tool::OpenFile => json!({
                "name": name,
                "title": "Open file",
                "description": "Show a file in the editor, optionally at a line and column, switching to its project.",
                "inputSchema": schema(json!({
                    "path": { "type": "string", "description": "Absolute file path." },
                    "line": { "type": "integer", "description": "1-based line." },
                    "column": { "type": "integer", "description": "1-based column." },
                    "project": project(),
                }), &["path"]),
            }),
            Tool::RevealInExplorer => json!({
                "name": name,
                "title": "Reveal in explorer",
                "description": "Show a file selected in the explorer, its folders opened and its row scrolled into view, as Sync with Active Document (Ctrl+[) does, switching to its project. Returns revealed (the file) and project.",
                "inputSchema": schema(json!({
                    "path": { "type": "string", "description": "Absolute file path (default: the active file)." },
                    "project": project(),
                }), &[]),
                "annotations": { "destructiveHint": false, "idempotentHint": true, "openWorldHint": false },
            }),
            Tool::NavigateBack | Tool::NavigateForward => json!({
                "name": name,
                "title": if self == Tool::NavigateBack { "Navigate back" } else { "Navigate forward" },
                "description": "Navigate backward or forward through one project's editor locations, like Alt+Left/Right. History is separate for every project and never crosses into another project's history. Defaults to the selected project; an explicit project selects that project first. Returns moved, location (path, 1-based line and character column), can_go_back and can_go_forward. An empty history returns moved=false without changing the editor.",
                "inputSchema": schema(json!({ "project": project() }), &[]),
                "annotations": { "destructiveHint": false, "idempotentHint": false, "openWorldHint": false },
            }),
            Tool::SetBreakpoints => json!({
                "name": name,
                "title": "Set breakpoints",
                "description": "Replace the breakpoints of a file with breakpoints on the given lines (an empty list removes them). Apps under the debugger get them at once. Returns every breakpoint of the project.",
                "inputSchema": schema(json!({
                    "project": project(),
                    "path": { "type": "string", "description": "Absolute file path." },
                    "lines": { "type": "array", "items": { "type": "integer" }, "description": "1-based lines." },
                }), &["path", "lines"]),
            }),
            Tool::ListBreakpoints => json!({
                "name": name,
                "title": "List breakpoints",
                "description": "The breakpoints of a project: file and 1-based lines.",
                "inputSchema": schema(json!({ "project": project() }), &[]),
                "annotations": { "readOnlyHint": true },
            }),
            Tool::GetDebugState => json!({
                "name": name,
                "title": "Get debug state",
                "description": "Whether the apps under the debugger run or are paused, and the watched expressions. When paused: the app, why (breakpoint, step, exception and its message), the call stack, and the local variables and watch values of a frame.",
                "inputSchema": schema(json!({
                    "project": project(),
                    "frame": frame(),
                    "depth": depth(),
                    "wait": wait("an app pauses or the debugging ends", false),
                    "timeout_seconds": timeout(30),
                }), &[]),
                "annotations": { "readOnlyHint": true },
            }),
            Tool::Continue => json!({
                "name": name,
                "title": "Continue (F5)",
                "description": "Let the paused app run on to the next breakpoint. Returns the debug state once it pauses again, ends, or the timeout passes (then it still runs).",
                "inputSchema": schema(json!({ "project": project(), "depth": depth(), "wait": wait("the app pauses again or ends", true), "timeout_seconds": timeout(30) }), &[]),
            }),
            Tool::Step => json!({
                "name": name,
                "title": "Step",
                "description": "Step the paused app: over the current statement (F10), into the call it makes (F11) or out of the current method (Shift+F11). Returns the debug state where it stops.",
                "inputSchema": schema(json!({
                    "project": project(),
                    "kind": { "type": "string", "enum": ["over", "into", "out"], "description": "How to step (default over).", "default": "over" },
                    "depth": depth(),
                    "wait": wait("the step ends", true),
                    "timeout_seconds": timeout(30),
                }), &[]),
            }),
            Tool::Pause => json!({
                "name": name,
                "title": "Pause (Break All)",
                "description": "Pause the apps that run under the debugger. Returns the debug state once one has paused.",
                "inputSchema": schema(json!({ "project": project(), "depth": depth(), "wait": wait("an app has paused", true), "timeout_seconds": timeout(30) }), &[]),
            }),
            Tool::Evaluate => json!({
                "name": name,
                "title": "Evaluate",
                "description": "Evaluate an expression, in the paused app's language, in a frame of the paused app, like the Immediate window: a variable, a member path, a method call. Returns its value and type, and its members.",
                "inputSchema": schema(json!({
                    "project": project(),
                    "expression": { "type": "string", "description": "The expression, e.g. `order.Lines.Count`." },
                    "frame": frame(),
                    "depth": depth(),
                }), &["expression"]),
            }),
            Tool::AddWatch => json!({
                "name": name,
                "title": "Add watch",
                "description": "Watch an expression, as the Debug tab's Watch section does: it is evaluated wherever the app pauses, and saved with the project. Returns the watches and their values.",
                "inputSchema": schema(json!({
                    "project": project(),
                    "expression": { "type": "string", "description": "The expression, e.g. `order.Lines.Count`." },
                    "frame": frame(),
                    "depth": depth(),
                }), &["expression"]),
            }),
            Tool::RemoveWatch => json!({
                "name": name,
                "title": "Remove watch",
                "description": "Stop watching an expression. Returns the watches left and their values.",
                "inputSchema": schema(json!({
                    "project": project(),
                    "expression": { "type": "string", "description": "The watched expression, as get_watches lists it." },
                    "frame": frame(),
                    "depth": depth(),
                }), &["expression"]),
            }),
            Tool::GetWatches => json!({
                "name": name,
                "title": "Get watches",
                "description": "The watched expressions and, while an app is paused, their values in a frame: value, type and members, or the error that evaluating gave.",
                "inputSchema": schema(json!({ "project": project(), "frame": frame(), "depth": depth() }), &[]),
                "annotations": { "readOnlyHint": true },
            }),
            Tool::CreateFile => json!({
                "name": name,
                "title": "Create file",
                "description": "Create an empty file, as Add File in the Solution Explorer does, and open it in the editor. Returns its path.",
                "inputSchema": schema(json!({ "path": { "type": "string", "description": "Absolute path of the new file; its folder must exist." }, "project": project() }), &["path"]),
            }),
            Tool::CreateFolder => json!({
                "name": name,
                "title": "Create folder",
                "description": "Create a folder, as Add Folder in the Solution Explorer does. Returns its path.",
                "inputSchema": schema(json!({ "path": { "type": "string", "description": "Absolute path of the new folder; its parent must exist." }, "project": project() }), &["path"]),
            }),
            Tool::Rename => json!({
                "name": name,
                "title": "Rename",
                "description": "Rename a file or folder in its folder. Open editors and breakpoints follow it. Returns the new path.",
                "inputSchema": schema(json!({
                    "path": { "type": "string", "description": "Absolute path of the file or folder." },
                    "new_name": { "type": "string", "description": "The new name, without a folder." },
                    "project": project(),
                }), &["path", "new_name"]),
            }),
            Tool::Move => json!({
                "name": name,
                "title": "Move",
                "description": "Move a file or folder into another folder, as dragging it in the Solution Explorer does. Open editors and breakpoints follow it. Returns the new path.",
                "inputSchema": schema(json!({
                    "path": { "type": "string", "description": "Absolute path of the file or folder." },
                    "to_folder": { "type": "string", "description": "Absolute path of the folder to move it into." },
                    "project": project(),
                }), &["path", "to_folder"]),
            }),
            Tool::CopyFile => json!({
                "name": name,
                "title": "Copy file",
                "description": "Copy a file into a folder, as Copy and Paste in the Solution Explorer do: a name in use there becomes 'Name - Copy.ext'. Returns the new path.",
                "inputSchema": schema(json!({
                    "path": { "type": "string", "description": "Absolute path of the file." },
                    "to_folder": { "type": "string", "description": "Absolute path of the folder to copy it into." },
                    "project": project(),
                }), &["path", "to_folder"]),
            }),
            Tool::Delete => json!({
                "name": name,
                "title": "Delete",
                "description": "Delete a file or a folder with everything in it, permanently (not to the recycle bin). Its open editors close, unsaved changes included, and its breakpoints go.",
                "inputSchema": schema(json!({ "path": { "type": "string", "description": "Absolute path of the file or folder." }, "project": project() }), &["path"]),
                "annotations": { "destructiveHint": true },
            }),
            Tool::GoToDefinition => json!({
                "name": name,
                "title": "Go to definition (F12)",
                "description": "Where the symbol at a line and column of a file is defined, from the project's language server (Roslyn for C# in a .NET solution, TypeScript for TypeScript and JavaScript in a Node.js package): file, line, column and the text of that line. Framework symbols point to decompiled source. Unsaved editor changes count. The first call starts the language server and waits for it to load the project.",
                "inputSchema": schema(json!({
                    "path": { "type": "string", "description": "Absolute path of a file the language server reads (a .cs file in a .NET solution, a .ts/.tsx/.js/.jsx file in a Node.js package)." },
                    "line": { "type": "integer", "description": "1-based line." },
                    "column": { "type": "integer", "description": "1-based column of any character of the symbol." },
                    "project": project(),
                    "timeout_seconds": timeout(120),
                }), &["path", "line", "column"]),
                "annotations": { "readOnlyHint": true },
            }),
            Tool::ReadFile => json!({
                "name": name,
                "title": "Read file",
                "description": "The text of a file, as the editor has it: an open file's unsaved changes included. Returns total_lines, the lines asked for (1-based start_line, line_count) and whether it has unsaved changes.",
                "inputSchema": schema(json!({
                    "path": { "type": "string", "description": "Absolute file path." },
                    "start_line": { "type": "integer", "minimum": 1, "description": "1-based first line (default 1).", "default": 1 },
                    "line_count": { "type": "integer", "minimum": 0, "description": "Lines to return at most (default 2000).", "default": 2000 },
                    "project": project(),
                }), &["path"]),
                "annotations": { "readOnlyHint": true },
            }),
            Tool::EditFile => json!({
                "name": name,
                "title": "Edit file",
                "description": "Replace exact text in a file, as typing it in the editor does: old_text must occur once (give enough of the text around it), or set replace_all. An open file changes in its tab, live in every window; one not open changes on disk. Saved unless save=false (the change then waits unsaved in a tab). Line endings and encoding are kept. Returns the number of replacements.",
                "inputSchema": schema(json!({
                    "path": { "type": "string", "description": "Absolute file path." },
                    "old_text": { "type": "string", "minLength": 1, "description": "The exact text to replace." },
                    "new_text": { "type": "string", "description": "The text to put in its place." },
                    "replace_all": { "type": "boolean", "description": "Replace every occurrence (default false).", "default": false },
                    "save": save(),
                    "project": project(),
                }), &["path", "old_text", "new_text"]),
                "annotations": { "destructiveHint": true },
            }),
            Tool::WriteFile => json!({
                "name": name,
                "title": "Write file",
                "description": "Give a file all of its text, creating it (as Add File does, opened in the editor) when it does not exist; its folder must exist. An open file changes in its tab, live in every window. Saved unless save=false. Returns whether it was created.",
                "inputSchema": schema(json!({
                    "path": { "type": "string", "description": "Absolute file path." },
                    "text": { "type": "string", "description": "The whole text of the file." },
                    "save": save(),
                    "project": project(),
                }), &["path", "text"]),
                "annotations": { "destructiveHint": true },
            }),
            Tool::SaveFile => json!({
                "name": name,
                "title": "Save file (Ctrl+S)",
                "description": "Save the unsaved changes of a file open in the editor.",
                "inputSchema": schema(json!({ "path": { "type": "string", "description": "Absolute path of an open file." }, "project": project() }), &["path"]),
            }),
            Tool::SaveAll => json!({
                "name": name,
                "title": "Save all",
                "description": "Save every open file of a project that has unsaved changes. Returns how many were saved and how many could not be.",
                "inputSchema": schema(json!({ "project": project() }), &[]),
            }),
            Tool::CloseFile => json!({
                "name": name,
                "title": "Close file",
                "description": "Close a file's editor tab. A file with unsaved changes closes only with discard=true, which loses them.",
                "inputSchema": schema(json!({
                    "path": { "type": "string", "description": "Absolute path of an open file." },
                    "discard": discard(),
                    "project": project(),
                }), &["path"]),
            }),
            Tool::MoveFileTab => json!({
                "name": name,
                "title": "Move file tab",
                "description": "Move an open file's editor tab to another place among the tabs, as dragging it does; the tabs between shift over and the same tab stays active. The order is remembered with the project. Returns the open files in their new order.",
                "inputSchema": schema(json!({
                    "path": { "type": "string", "description": "Absolute path of an open file." },
                    "to": { "type": "integer", "minimum": 0, "description": "The zero-based tab index it moves to." },
                    "project": project(),
                }), &["path", "to"]),
                "annotations": { "destructiveHint": false, "idempotentHint": true },
            }),
            Tool::SearchFiles => json!({
                "name": name,
                "title": "Search in files",
                "description": "Search the project's files (those the explorer lists, so build output stays out) for text, a whole word or a regular expression, as the Search panel does. Reads the saved files. Returns the matching lines by file: 1-based line and column, and the line's text around the match.",
                "inputSchema": schema(json!({
                    "query": { "type": "string", "minLength": 1 },
                    "match_case": { "type": "boolean", "default": false },
                    "whole_word": { "type": "boolean", "default": false },
                    "regex": { "type": "boolean", "description": "query is a regular expression (Rust syntax).", "default": false },
                    "max_matches": { "type": "integer", "minimum": 1, "description": "Matches to return at most (default 200).", "default": 200 },
                    "project": project(),
                }), &["query"]),
                "annotations": { "readOnlyHint": true },
            }),
            Tool::ListFiles => json!({
                "name": name,
                "title": "List files (explorer)",
                "description": "The project's tree as the explorer shows it: for a .NET solution its folders, projects and their files; for a folder its files. Each row has its id, label, kind, path and the actions of its context menu (run them with run_explorer_action). Rows deeper than depth give only children_count.",
                "inputSchema": schema(json!({
                    "path": { "type": "string", "description": "Absolute path of a folder or file row to start from (default the whole tree)." },
                    "depth": { "type": "integer", "minimum": 0, "description": "Levels below the first row to include (default 3).", "default": 3 },
                    "project": project(),
                }), &[]),
                "annotations": { "readOnlyHint": true },
            }),
            Tool::RunExplorerAction => json!({
                "name": name,
                "title": "Run explorer action",
                "description": "Do what an entry of an explorer row's context menu does, e.g. build one project of a solution or Set as Startup Project. Rows and their actions are in list_files. A build runs on: follow it with get_status and get_build_errors.",
                "inputSchema": schema(json!({
                    "row": { "type": "string", "description": "The row id from list_files." },
                    "action": { "type": "string", "description": "The action's label, as list_files gives it (case does not matter)." },
                    "project": project(),
                }), &["row", "action"]),
            }),
            Tool::GetGitChanges => json!({
                "name": name,
                "title": "Get git changes",
                "description": "The changes of the project's git working tree, as the Source Control panel lists them: path, relative path and kind (modified, added, deleted, renamed, untracked, conflicted), and with diff=true each file's diff against HEAD.",
                "inputSchema": schema(json!({
                    "diff": { "type": "boolean", "description": "Include each file's unified diff (default false).", "default": false },
                    "project": project(),
                }), &[]),
                "annotations": { "readOnlyHint": true },
            }),
            Tool::ListBranches => json!({
                "name": name,
                "title": "List git branches",
                "description": "The current branch of the project's checkout, the repository's local branches and its worktrees, as the branch menu lists them.",
                "inputSchema": schema(json!({ "project": project() }), &[]),
                "annotations": { "readOnlyHint": true },
            }),
            Tool::SwitchBranch => json!({
                "name": name,
                "title": "Switch git branch",
                "description": "git switch the project's checkout to another branch, as the branch menu does; open files reload. Rejected while files have unsaved changes, or with git's message when git refuses. Use switch_worktree for a branch checked out in another worktree.",
                "inputSchema": schema(json!({ "branch": { "type": "string", "minLength": 1 }, "project": project() }), &["branch"]),
                "annotations": { "destructiveHint": true },
            }),
            Tool::CloseProject => json!({
                "name": name,
                "title": "Close project",
                "description": "Take a project out of code-code's list, as its close button does: its terminals and apps end. A project with unsaved changes closes only with discard=true. A remote project goes on running on its machine; only this code-code stops showing it. Returns the projects left.",
                "inputSchema": schema(json!({ "project": project(), "discard": discard() }), &[]),
                "annotations": { "destructiveHint": true },
            }),
            Tool::MoveProject => json!({
                "name": name,
                "title": "Move project",
                "description": "Move a project to another place in code-code's list, as dragging its row in the Projects panel does; the projects between shift over and the shown project stays shown. The order is remembered. Returns the projects in their new order.",
                "inputSchema": schema(json!({
                    "project": project(),
                    "to": { "type": "integer", "minimum": 0, "description": "The zero-based index in the list of projects (as list_projects returns them) it moves to." },
                }), &["to"]),
                "annotations": { "destructiveHint": false, "idempotentHint": true },
            }),
            Tool::ListMachines => json!({
                "name": name,
                "title": "List machines",
                "description": "The other machines added to this code-code (add_machine adds one), then those they added as far as they are known, reached through them (host workpc/buildbox, added_by workpc): each one's host, whether it is reached (idle, connecting, online, offline and why), whether the Projects and Lead panels show it, and how many of its projects are listed. Pass a host as `machine` to run a tool there, as project \"@lead\" to reach its Lead.",
                "inputSchema": schema(json!({}), &[]),
                "annotations": { "readOnlyHint": true },
            }),
            Tool::RemoveMachine => json!({
                "name": name,
                "title": "Remove machine",
                "description": "Remove a machine added to this code-code, with the machines it added and its projects from the list; its code-code, projects and Lead go on running there. A machine another machine added is removed there. Returns the machines left.",
                "inputSchema": schema(json!({ "host": { "type": "string", "minLength": 1, "description": "The machine's host, as list_machines gives it." } }), &["host"]),
                "annotations": { "destructiveHint": true },
            }),
            Tool::WaitForEvents => json!({
                "name": name,
                "title": "Wait for events",
                "description": "Wait until something happens in a project, instead of polling, and report it: build_started, build_finished (result, errors, warnings), app_started, app_exited (exit_code), app_ready (url), debugger_paused (app, reason, file, line), debugger_resumed, terminal_closed (a shell's tab closed), file_edited (got unsaved changes, in a window or by an agent), file_saved, branch_switched, error (title, message: something failed and the window showed it). Returns as soon as there are events, or at the timeout with none. Each event has a seq; pass the returned next as since in the following call so nothing is missed in between (without since, only what happens after the call counts). missed_some says events older than since were dropped.",
                "inputSchema": schema(json!({
                    "project": project(),
                    "events": { "type": "array", "items": { "type": "string", "enum": ["build_started", "build_finished", "app_started", "app_exited", "app_ready", "debugger_paused", "debugger_resumed", "terminal_closed", "file_edited", "file_saved", "branch_switched", "error"] }, "description": "Only these events (default all)." },
                    "since": { "type": "integer", "minimum": 0, "description": "Report events from this seq on: next of the previous call, or next_event of get_editor_context." },
                    "timeout_seconds": timeout(60),
                }), &[]),
                "annotations": { "readOnlyHint": true },
            }),
            Tool::GetEditorContext => json!({
                "name": name,
                "title": "Get editor context",
                "description": "What the user has in front of them in a project, to understand 'this' and 'here': the active file with the caret (1-based line and column) and the selected text with its range, the files with unsaved changes, the branch, the run state and the last build's counts, and the debugger's state with where it paused. next_event is the seq to pass as since to wait_for_events.",
                "inputSchema": schema(json!({ "project": project() }), &[]),
                "annotations": { "readOnlyHint": true },
            }),
            Tool::GetAgentInstructions => json!({
                "name": name,
                "title": "Get agent instructions",
                "description": "The user's suggestions on how to work with code-code, the same text the server's instructions end with. Read them first when your client does not show server instructions. Returns path (the file the user edits) and text.",
                "inputSchema": schema(json!({}), &[]),
                "annotations": { "readOnlyHint": true },
            }),
            Tool::OpenAgentInstructions => json!({
                "name": name,
                "title": "Open agent instructions",
                "description": "Show the file of suggestions for agents in an editor tab of the project shown, as the command palette's 'MCP: Open Agent Instructions' does, writing code-code's default suggestions there first when there is no file yet. Returns its path.",
                "inputSchema": schema(json!({}), &[]),
                "annotations": { "destructiveHint": false, "idempotentHint": true, "openWorldHint": false },
            }),
        }
    }
}

/// What `tools/list` answers: the server's tools, then the window's, then the plugins'.
pub(super) fn catalog(plugin_tools: &[PluginTool], window_tools: &[Value]) -> Vec<Value> {
    let window = window_tools.iter().cloned().map(ui_tool);
    Tool::ALL.into_iter().map(Tool::listed).chain(window).chain(plugin_tools.iter().map(|tool| tool.definition.clone())).collect()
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

/// A tool a plugin adds: a project plugin, for its kind of project, or a remote plugin.
#[derive(Clone)]
pub struct PluginTool {
    /// The kind of project it works on, or the remote plugin's kind.
    pub kind: String,
    pub name: String,
    /// Whether a remote plugin adds it.
    pub remote: bool,
    /// What `tools/list` says of it; a project plugin's tool takes the `project` argument every tool takes.
    pub definition: Value,
}

impl PluginTool {
    /// A tool of the project plugin for projects of `kind`.
    pub fn new(kind: &str, mut definition: Value) -> Self {
        if let Some(properties) = definition.pointer_mut("/inputSchema/properties").and_then(Value::as_object_mut) {
            properties.insert("project".into(), project());
        }
        Self::with(kind, false, definition)
    }

    /// A tool of the remote plugin of `kind`.
    pub fn remote(kind: &str, definition: Value) -> Self {
        Self::with(kind, true, definition)
    }

    fn with(kind: &str, remote: bool, definition: Value) -> Self {
        let name = definition["name"].as_str().unwrap_or_default().to_string();
        Self { kind: kind.to_string(), name, remote, definition }
    }
}

/// The `project` argument most tools take.
fn project() -> Value {
    json!({
        "type": "string",
        "description": "Project name, git branch or canonical project path returned by open_project/list_projects. Windows paths accept either slash style, case differences, trailing separators and dot segments. Defaults to the project shown in the IDE. \"@lead\" is this machine's Lead, the one terminal of the left panel (in no project), where the agent leading the work here runs, for the terminal tools, get_status and wait_for_events; it has no other terminal to open, move or hide."
    })
}

/// The `machine` argument of the tools that act on a project.
fn machine() -> Value {
    json!({
        "type": "string",
        "description": "Run the call on this machine added to code-code (a host of list_machines), as if called there: `project` then names one of its projects, or \"@lead\" for its Lead. Default: this machine, or the machine of the project `project` names."
    })
}

/// The `options` argument: run menu choices by section.
fn run_options() -> Value {
    json!({
        "type": "object",
        "additionalProperties": { "type": "string", "minLength": 1 },
        "description": "Run menu choices by section title, as get_status run.options lists them, e.g. {\"Startup\": \"Api\", \"Configuration\": \"Release\"}. A choice is its id or label; a .NET Startup also takes a runnable project's file path (absolute or relative to the solution). Profile names take precedence over project names. Existing choices only: nothing is created."
    })
}

fn terminal() -> Value {
    json!({ "type": ["string", "integer"], "minimum": 0, "description": "A stable tab id from list_terminals/open_terminal, an unambiguous case-insensitive title, or a zero-based terminal index. Debug uses id panel:debug and has no numeric terminal index. IDs last until the tab closes or the app restarts. For reads only, omission uses the selected tab." })
}

fn wait(what: &str, default: bool) -> Value {
    json!({ "type": "boolean", "description": format!("Wait until {what} (default {default})."), "default": default })
}

fn timeout(default: u64) -> Value {
    json!({ "type": "integer", "description": format!("Seconds to wait at most (default {default})."), "default": default })
}

fn debug() -> Value {
    json!({ "type": "boolean", "description": "Run under the debugger, so breakpoints stop the apps (default false).", "default": false })
}

/// The `save` argument of the tools that change a file's text.
fn save() -> Value {
    json!({ "type": "boolean", "description": "Save the file (default true); false leaves the change unsaved in its editor tab.", "default": true })
}

/// The `discard` argument of the tools that close what may have unsaved changes.
fn discard() -> Value {
    json!({ "type": "boolean", "description": "Close even with unsaved changes, losing them (default false).", "default": false })
}

/// The `frame` argument of the debugging tools.
fn frame() -> Value {
    json!({ "type": "integer", "description": "Call stack frame, 0 being where the app paused (default 0).", "default": 0 })
}

/// The `depth` argument of the debugging tools.
fn depth() -> Value {
    json!({ "type": "integer", "description": "Levels of object members to include (default 1).", "default": 1 })
}

fn schema(properties: Value, required: &[&str]) -> Value {
    json!({ "type": "object", "properties": properties, "required": required })
}

/// The arguments of a tool call, read by name.
pub struct ToolArgs(Value);

impl ToolArgs {
    pub fn new(arguments: Value) -> Self {
        Self(arguments)
    }

    /// A string argument; a blank one counts as not given.
    pub fn text(&self, key: &str) -> Option<&str> {
        self.0.get(key).and_then(Value::as_str).filter(|s| !s.trim().is_empty())
    }

    pub fn required_text(&self, key: &str) -> anyhow::Result<&str> {
        self.text(key).ok_or_else(|| anyhow::anyhow!("`{key}` is required"))
    }

    /// A string argument exactly as sent, blank included; an error when it is not a string.
    pub fn string(&self, key: &str) -> anyhow::Result<Option<&str>> {
        self.0.get(key).map(|value| value.as_str().ok_or_else(|| anyhow::anyhow!("`{key}` must be a string"))).transpose()
    }

    /// A required path argument, with its separators and dot segments normalized.
    pub fn required_path(&self, key: &str) -> anyhow::Result<PathBuf> {
        Ok(paths::normalize(Path::new(self.required_text(key)?)))
    }

    pub fn flag(&self, key: &str, default: bool) -> bool {
        self.0.get(key).and_then(Value::as_bool).unwrap_or(default)
    }

    /// Like [`Self::flag`], but an error when the argument is not a boolean.
    pub fn boolean(&self, key: &str, default: bool) -> anyhow::Result<bool> {
        match self.0.get(key) {
            None => Ok(default),
            Some(value) => value.as_bool().ok_or_else(|| anyhow::anyhow!("`{key}` must be a boolean")),
        }
    }

    pub fn required_boolean(&self, key: &str) -> anyhow::Result<bool> {
        anyhow::ensure!(self.0.get(key).is_some(), "`{key}` is required");
        self.boolean(key, false)
    }

    pub fn number(&self, key: &str) -> Option<u64> {
        self.0.get(key).and_then(Value::as_u64)
    }

    /// An argument that may be of several types, as sent.
    pub fn value(&self, key: &str) -> Option<&Value> {
        self.0.get(key)
    }

    /// Every argument, as sent.
    pub fn all(&self) -> &Value {
        &self.0
    }

    /// The `options` argument: run menu choices by section.
    pub fn run_options(&self) -> anyhow::Result<Vec<(String, String)>> {
        let Some(options) = self.0.get("options") else { return Ok(Vec::new()) };
        let options = options.as_object().ok_or_else(|| anyhow::anyhow!("`options` must be an object of section: choice"))?;
        options
            .iter()
            .map(|(section, choice)| {
                let choice = choice.as_str().ok_or_else(|| anyhow::anyhow!("The choice for {section} must be a string"))?;
                Ok((section.clone(), choice.to_string()))
            })
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::Tool;

    #[test]
    fn every_tool_is_listed_under_its_own_name() {
        let listed: Vec<String> = super::catalog(&[], &[]).iter().map(|t| t["name"].as_str().unwrap_or_default().to_string()).collect();
        let names: Vec<&str> = Tool::ALL.iter().map(|t| t.name()).collect();
        assert_eq!(listed, names);
        for tool in Tool::ALL {
            assert_eq!(Tool::from_name(tool.name()), Some(tool));
        }
        assert_eq!(Tool::from_name("nope"), None);
    }

    #[test]
    fn ui_tools_say_so_and_the_others_do_not() {
        let window_tool = json!({ "name": "select_right_panel_tab", "description": "Show a tab." });
        let listed = super::catalog(&[], &[window_tool]);
        let find = |name: &str| listed.iter().find(|t| t["name"] == name).cloned().unwrap_or_default();
        for name in ["select_right_panel_tab", "open_file", "reveal_in_explorer"] {
            assert!(find(name)["description"].as_str().unwrap_or_default().starts_with("UI tool: "), "{name}");
            assert_eq!(find(name)["_meta"]["code-code/category"], "ui", "{name}");
        }
        assert!(!find("get_git_changes")["description"].as_str().unwrap_or_default().starts_with("UI tool: "));
        assert!(find("get_git_changes").get("_meta").is_none());
    }
}
