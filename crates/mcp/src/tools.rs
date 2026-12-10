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
    RenameTerminal,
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
}

impl Tool {
    /// Every tool, in the order `tools/list` reports them. A new tool goes here too.
    const ALL: [Tool; 42] = [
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
        Tool::RenameTerminal,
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
            Tool::RenameTerminal => "rename_terminal",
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
        }
    }

    pub fn from_name(name: &str) -> Option<Tool> {
        Tool::ALL.into_iter().find(|tool| tool.name() == name)
    }

    /// Whether the tool acts on one project (the one `project` names, else the active
    /// one) rather than on the list of projects. Such a call for a remote project runs
    /// where that project runs.
    pub fn acts_on_project(self) -> bool {
        !matches!(self, Tool::ListProjects | Tool::OpenProject)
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
            Tool::RenameTerminal => json!({
                "name": name, "title": "Rename terminal",
                "description": "Rename a terminal tab without changing its stable id or running process. Debug has a fixed title. Duplicate titles remain addressable by id.",
                "inputSchema": schema(json!({ "project": project(), "terminal": terminal(), "title": { "type": "string", "minLength": 1 } }), &["terminal", "title"]),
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
        }
    }
}

/// What `tools/list` answers: the server's tools, then the plugins'.
pub(super) fn catalog(plugin_tools: &[PluginTool]) -> Vec<Value> {
    Tool::ALL.into_iter().map(Tool::definition).chain(plugin_tools.iter().map(|tool| tool.definition.clone())).collect()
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
        "description": "Project name, git branch or canonical project path returned by open_project/list_projects. Windows paths accept either slash style, case differences, trailing separators and dot segments. Defaults to the project shown in the IDE."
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
    use super::Tool;

    #[test]
    fn every_tool_is_listed_under_its_own_name() {
        let listed: Vec<String> = super::catalog(&[]).iter().map(|t| t["name"].as_str().unwrap_or_default().to_string()).collect();
        let names: Vec<&str> = Tool::ALL.iter().map(|t| t.name()).collect();
        assert_eq!(listed, names);
        for tool in Tool::ALL {
            assert_eq!(Tool::from_name(tool.name()), Some(tool));
        }
        assert_eq!(Tool::from_name("nope"), None);
    }
}
