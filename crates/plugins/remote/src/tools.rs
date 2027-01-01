//! The plugin's MCP tools: what Add Remote code-code Machine, and Edit and Open Project on
//! a machine, do in the palette, for agents.

use std::path::PathBuf;

use code_code_core::machine_name::{added_by, joined};
use code_code_core::plugin::remote::{AgentToolReply, Found};
use code_code_core::runtime::LocalFuture;
use code_code_remote_protocol::calls;
use serde_json::{Value, json};

use crate::hosts::Reach;
use crate::machine::CodeCodeMachine;
use crate::workspace::CodeCodeWorkspace;

/// One of the plugin's MCP tools.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Tool {
    AddMachine,
    EditMachine,
    ListDirectory,
    CreateFolder,
    OpenProject,
}

impl Tool {
    const ALL: [Tool; 5] = [Tool::AddMachine, Tool::EditMachine, Tool::ListDirectory, Tool::CreateFolder, Tool::OpenProject];

    /// The name agents call it by.
    fn name(self) -> &'static str {
        match self {
            Tool::AddMachine => "add_machine",
            Tool::EditMachine => "edit_machine",
            Tool::ListDirectory => "list_remote_directory",
            Tool::CreateFolder => "create_remote_folder",
            Tool::OpenProject => "open_remote_project",
        }
    }

    /// The tool agents call `name`.
    fn named(name: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|tool| tool.name() == name)
    }

    /// Whether it only runs on a machine that was added.
    fn needs_added_machine(self) -> bool {
        self != Tool::AddMachine
    }
}

/// What `tools/list` says of the tools.
pub(crate) fn definitions() -> Vec<Value> {
    let host = json!({ "type": "string", "description": "The machine, as ssh names it: a host name, user@host or a Host of ~/.ssh/config." });
    let program = json!({ "type": "string", "description": "Where code-code is on that machine (C:\\Tools\\code-code\\code-code.exe), when it is not on its PATH. Remembered for the machine." });
    vec![
        json!({
            "name": Tool::AddMachine.name(),
            "title": "Add machine",
            "description": "Add another machine's code-code, reached with ssh (`code-code` on that machine's PATH; a password, when the machine wants one, is asked in the code-code window), and show it: its projects in the Projects panel and its Lead (the chat whose agents lead the work there, in its home folder) in the Lead panel. Starts a code-code without a window there when none runs. The project list follows the projects that machine has open; list_projects gives them with their `host`. Pass `machine` with project \"@lead\" to the chat tools to work with its Lead.",
            "inputSchema": { "type": "object", "properties": { "host": host, "program": program }, "required": ["host"] },
        }),
        json!({
            "name": Tool::EditMachine.name(),
            "title": "Edit machine",
            "description": "Change where a machine added with add_machine is reached (its IP address changed, say), once its code-code answered there. It keeps its place in the Projects panel; its open projects are listed again under the new host. One that another machine added (workpc/buildbox) is changed on that machine, which reaches it. Returns its projects.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "host": { "type": "string", "description": "The machine's host now, as list_machines gives it." },
                    "new_host": { "type": "string", "description": "Where to reach it from now on, as ssh names it on the machine that added it: a host name, user@host or a Host of ~/.ssh/config." },
                    "program": program,
                },
                "required": ["host", "new_host"],
            },
        }),
        json!({
            "name": Tool::ListDirectory.name(),
            "title": "List a remote folder",
            "description": "The folders, and the files that open as projects, in a folder of a machine added with add_machine, to find a project to open there with open_remote_project.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "host": host,
                    "path": { "type": "string", "description": "Absolute path of the folder on that machine (default: the home folder)." },
                },
                "required": ["host"],
            },
            "annotations": { "readOnlyHint": true },
        }),
        json!({
            "name": Tool::CreateFolder.name(),
            "title": "Create a remote folder",
            "description": "Create a folder on a machine added with add_machine, in any of its folders, to open as a new project there with open_remote_project. Returns its path. In a project open on that machine, create_folder does it too.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "host": host,
                    "path": { "type": "string", "description": "Absolute path on that machine of the folder to create it in, which must exist." },
                    "name": { "type": "string", "description": "The new folder's name, without a folder." },
                },
                "required": ["host", "path", "name"],
            },
        }),
        json!({
            "name": Tool::OpenProject.name(),
            "title": "Open remote project",
            "description": "Open a project on a machine added with add_machine, in that machine's code-code, and show it here. Both machines share its workspace: files, terminals, builds and debugging. Every tool given its returned `path` as `project` (or acting on it while it is shown) runs on that machine.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "host": host,
                    "path": { "type": "string", "description": "Absolute path on that machine of a .sln/.slnx/project file or of a folder." },
                },
                "required": ["host", "path"],
            },
        }),
    ]
}

/// Run tool `name`.
pub(crate) fn call(name: &str, args: Value, reach: &Reach) -> LocalFuture<anyhow::Result<AgentToolReply>> {
    let (name, reach) = (name.to_string(), reach.clone());
    Box::pin(async move {
        let tool = Tool::named(&name).ok_or_else(|| anyhow::anyhow!("Unknown tool: {name}"))?;
        let named = text(&args, "host").ok_or_else(|| anyhow::anyhow!("`host` is required"))?;
        anyhow::ensure!(!tool.needs_added_machine() || reach.hosts.added_machine(&named).is_some(), "{named} is not added; add it with add_machine first");
        let machine = match tool {
            Tool::EditMachine => {
                let to = text(&args, "new_host").ok_or_else(|| anyhow::anyhow!("`new_host` is required"))?;
                let to = joined(added_by(&named), &to);
                reach.prepare_edit(&named, &to)?;
                to
            }
            Tool::AddMachine | Tool::ListDirectory | Tool::CreateFolder | Tool::OpenProject => named.clone(),
        };
        if let Some(program) = text(&args, "program") {
            reach.hosts.set_program(&machine, &program);
        }
        let replied = run(tool, &named, &machine, &args, &reach).await;
        match replied {
            Err(_) if reach.hosts.program_missing(&machine) => {
                anyhow::bail!("No code-code runs on {machine}, and none is on its PATH; start one there, or pass `program`: where code-code is there")
            }
            replied => replied,
        }
    })
}

/// Run `tool`, called on the machine added as `named`, on `machine`: the same one, except
/// where an edited one is reached from now on.
async fn run(tool: Tool, named: &str, machine: &str, args: &Value, reach: &Reach) -> anyhow::Result<AgentToolReply> {
    match tool {
        Tool::AddMachine => {
            let projects = reach.host(machine).call(calls::list_projects()).await?;
            let value = json!({
                "host": machine,
                "projects": projects,
                "hint": "Its projects are listed with this host; pass a project's path as `project` to build, start and the other tools, which run on that machine. Its Lead is the chat of project \"@lead\" with `machine` set to this host.",
            });
            Ok(AgentToolReply { value, found: Some(Found::Machine(CodeCodeMachine::added(machine, reach))) })
        }
        Tool::EditMachine => {
            let projects = reach.edit(named, machine).await?;
            let found = Found::Edited { was: named.to_string(), machine: CodeCodeMachine::added(machine, reach) };
            Ok(AgentToolReply { value: json!({ "was": named, "host": machine, "projects": projects }), found: Some(found) })
        }
        Tool::ListDirectory => {
            let listing = reach.host(machine).call(calls::list_directory(text(args, "path").map(PathBuf::from))).await?;
            let value = json!({ "host": machine, "path": listing.path, "parent": listing.parent, "entries": listing.entries });
            Ok(AgentToolReply { value, found: None })
        }
        Tool::CreateFolder => {
            let parent = text(args, "path").ok_or_else(|| anyhow::anyhow!("`path` is required"))?;
            let name = text(args, "name").ok_or_else(|| anyhow::anyhow!("`name` is required"))?;
            let created = reach.host(machine).call(calls::create_folder(PathBuf::from(parent), name)).await?;
            Ok(AgentToolReply { value: json!({ "host": machine, "path": created.path }), found: None })
        }
        Tool::OpenProject => {
            let path = text(args, "path").ok_or_else(|| anyhow::anyhow!("`path` is required"))?;
            let project = CodeCodeWorkspace::open(&reach.host(machine), PathBuf::from(path), reach).await?;
            let value = json!({
                "project": project.info.name,
                "host": machine,
                "path": project.info.path,
                "branch": project.info.detail,
                "hint": "Pass this path as `project` to build, start and the other tools; they run on that machine.",
            });
            Ok(AgentToolReply { value, found: Some(Found::Projects(vec![project])) })
        }
    }
}

/// A string argument; a blank one counts as not given.
fn text(args: &Value, key: &str) -> Option<String> {
    args.get(key).and_then(Value::as_str).map(str::trim).filter(|s| !s.is_empty()).map(str::to_string)
}
