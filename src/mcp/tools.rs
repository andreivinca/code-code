//! The tools agents can call: their names, their descriptions for `tools/list`
//! and the arguments of a call. `Shell` runs them (see `shell/tools.rs`).

use serde_json::{Value, json};

/// Every tool of the server. Adding a variant makes the compiler ask for its
/// name, its description here and its handler in the shell.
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
    SetStartup,
    OpenProject,
    ListWorktrees,
    OpenFile,
}

impl Tool {
    /// Every tool, in the order `tools/list` reports them. A new tool goes here too.
    const ALL: [Tool; 12] = [
        Tool::ListProjects,
        Tool::GetStatus,
        Tool::Build,
        Tool::GetBuildErrors,
        Tool::Start,
        Tool::Stop,
        Tool::Restart,
        Tool::GetTerminalOutput,
        Tool::SetStartup,
        Tool::OpenProject,
        Tool::ListWorktrees,
        Tool::OpenFile,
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
            Tool::SetStartup => "set_startup",
            Tool::OpenProject => "open_project",
            Tool::ListWorktrees => "list_worktrees",
            Tool::OpenFile => "open_file",
        }
    }

    pub fn from_name(name: &str) -> Option<Tool> {
        Tool::ALL.into_iter().find(|tool| tool.name() == name)
    }

    /// The tool as `tools/list` describes it: name, title, description and input schema.
    fn definition(self) -> Value {
        let name = self.name();
        match self {
            Tool::ListProjects => json!({
                "name": name,
                "title": "List projects",
                "description": "The projects (open solutions) in code-code, with their path, git branch and whether they are building or running.",
                "inputSchema": schema(json!({}), &[]),
                "annotations": { "readOnlyHint": true },
            }),
            Tool::GetStatus => json!({
                "name": name,
                "title": "Get project status",
                "description": "A project's state: idle/building/running, configuration, startup selection and its options, open files, terminal tabs.",
                "inputSchema": schema(json!({ "project": project() }), &[]),
                "annotations": { "readOnlyHint": true },
            }),
            Tool::Build => json!({
                "name": name,
                "title": "Build",
                "description": "Build the solution (or only the startup projects) in a Build terminal tab. Returns success and the compiler errors and warnings with file, line and column.",
                "inputSchema": schema(json!({
                    "project": project(),
                    "target": { "type": "string", "enum": ["solution", "startup"], "description": "What to build (default solution).", "default": "solution" },
                    "rebuild": { "type": "boolean", "description": "Rebuild everything (--no-incremental).", "default": false },
                    "wait": wait("the build finishes"),
                    "timeout_seconds": timeout(),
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
                "description": "Build the startup projects and run them, each in its own terminal tab, like F5 in Visual Studio. Returns the build result; when it succeeded the apps are running.",
                "inputSchema": schema(json!({ "project": project(), "wait": wait("the build finishes and the apps start"), "timeout_seconds": timeout() }), &[]),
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
                "description": "Stop the running apps, rebuild and start them again (Ctrl+Shift+F5).",
                "inputSchema": schema(json!({ "project": project(), "wait": wait("the build finishes and the apps start"), "timeout_seconds": timeout() }), &[]),
            }),
            Tool::GetTerminalOutput => json!({
                "name": name,
                "title": "Get terminal output",
                "description": "The text of a terminal tab: an app's console log, the build output or a shell.",
                "inputSchema": schema(json!({
                    "project": project(),
                    "terminal": { "type": ["string", "integer"], "description": "Tab title (e.g. 'Build' or a project name) or index from get_status. Defaults to the selected tab." },
                    "tail_lines": { "type": "integer", "description": "Only the last N lines (default 200, 0 for all).", "default": 200 },
                }), &[]),
                "annotations": { "readOnlyHint": true },
            }),
            Tool::SetStartup => json!({
                "name": name,
                "title": "Set startup",
                "description": "Choose what start runs: a launch profile from the .slnLaunch file or a single project (names from get_status). Optionally change the configuration.",
                "inputSchema": schema(json!({
                    "project": project(),
                    "startup": { "type": "string", "description": "Launch profile or project name." },
                    "configuration": { "type": "string", "description": "Debug, Release, ..." },
                }), &[]),
            }),
            Tool::OpenProject => json!({
                "name": name,
                "title": "Open project",
                "description": "Open a solution, or a folder such as your git worktree, as a project in code-code and show it. A worktree folder without a solution at its top opens the same solution as an open project of that repository. Returns the project's path: pass it as `project` to build, start and the other tools so they act on your worktree.",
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
        }
    }
}

/// What `tools/list` answers.
pub(super) fn catalog() -> Vec<Value> {
    Tool::ALL.into_iter().map(Tool::definition).collect()
}

/// The `project` argument most tools take.
fn project() -> Value {
    json!({
        "type": "string",
        "description": "Project name, git branch or solution path. Defaults to the project shown in the IDE."
    })
}

fn wait(what: &str) -> Value {
    json!({ "type": "boolean", "description": format!("Wait until {what} (default true)."), "default": true })
}

fn timeout() -> Value {
    json!({ "type": "integer", "description": "Seconds to wait at most (default 600).", "default": 600 })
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

    pub fn flag(&self, key: &str, default: bool) -> bool {
        self.0.get(key).and_then(Value::as_bool).unwrap_or(default)
    }

    pub fn number(&self, key: &str) -> Option<u64> {
        self.0.get(key).and_then(Value::as_u64)
    }

    /// An argument that may be of several types, as sent.
    pub fn value(&self, key: &str) -> Option<&Value> {
        self.0.get(key)
    }
}

#[cfg(test)]
mod tests {
    use super::Tool;

    #[test]
    fn every_tool_is_listed_under_its_own_name() {
        let listed: Vec<String> = super::catalog().iter().map(|t| t["name"].as_str().unwrap_or_default().to_string()).collect();
        let names: Vec<&str> = Tool::ALL.iter().map(|t| t.name()).collect();
        assert_eq!(listed, names);
        for tool in Tool::ALL {
            assert_eq!(Tool::from_name(tool.name()), Some(tool));
        }
        assert_eq!(Tool::from_name("nope"), None);
    }
}
