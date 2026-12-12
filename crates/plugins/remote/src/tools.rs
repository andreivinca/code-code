//! The plugin's MCP tools: what Add Remote code-code Machine and Open Project on a machine
//! do in the palette, for agents.

use std::path::PathBuf;
use std::rc::Rc;

use code_code_core::events::Events;
use code_code_core::plugin::remote::{AgentToolReply, Found, LocalFuture};
use serde_json::{Value, json};

use crate::host::{Host, Hosts};
use crate::machine::CodeCodeMachine;
use crate::workspace::CodeCodeWorkspace;

const ADD_MACHINE: &str = "add_machine";
const LIST_DIRECTORY: &str = "list_remote_directory";
const OPEN_PROJECT: &str = "open_remote_project";

/// What `tools/list` says of the tools.
pub(crate) fn definitions() -> Vec<Value> {
    let host = json!({ "type": "string", "description": "The machine, as ssh names it: a host name, user@host or a Host of ~/.ssh/config." });
    let program = json!({ "type": "string", "description": "Where code-code is on that machine (C:\\Tools\\code-code\\code-code.exe), when it is not on its PATH. Remembered for the machine." });
    vec![
        json!({
            "name": ADD_MACHINE,
            "title": "Add machine",
            "description": "Add another machine's code-code, reached with ssh (`code-code` on that machine's PATH; a password, when the machine wants one, is asked in the code-code window), and show it: its projects in the Projects panel and its Lead (the terminal where the agent leading the work there runs) in the Lead panel. Starts a code-code without a window there when none runs. The project list follows the projects that machine has open; list_projects gives them with their `host`. Pass `machine` with project \"@lead\" to the terminal tools to work with its Lead.",
            "inputSchema": { "type": "object", "properties": { "host": host, "program": program }, "required": ["host"] },
        }),
        json!({
            "name": LIST_DIRECTORY,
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
            "name": OPEN_PROJECT,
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
pub(crate) fn call(name: &str, args: Value, hosts: &Hosts, events: &Events) -> LocalFuture<anyhow::Result<AgentToolReply>> {
    let (name, hosts, events) = (name.to_string(), hosts.clone(), events.clone());
    Box::pin(async move {
        let machine = text(&args, "host").ok_or_else(|| anyhow::anyhow!("`host` is required"))?;
        anyhow::ensure!(name == ADD_MACHINE || hosts.machine(&machine).is_some(), "{machine} is not added; add it with add_machine first");
        if let Some(program) = text(&args, "program") {
            hosts.set_program(&machine, &program);
        }
        let host = hosts.get(&machine, &events);
        let replied = run(&name, &args, &machine, &host, &hosts, &events).await;
        match replied {
            Err(_) if host.program_missing() => {
                anyhow::bail!("No code-code runs on {machine}, and none is on its PATH; start one there, or pass `program`: where code-code is there")
            }
            replied => replied,
        }
    })
}

/// Run tool `name` on `host`, the connection to `machine`.
async fn run(name: &str, args: &Value, machine: &str, host: &Rc<Host>, hosts: &Hosts, events: &Events) -> anyhow::Result<AgentToolReply> {
    match name {
        ADD_MACHINE => {
            let projects = host.list_projects().await?;
            let value = json!({
                "host": machine,
                "projects": projects,
                "hint": "Its projects are listed with this host; pass a project's path as `project` to build, start and the other tools, which run on that machine. Its Lead is project \"@lead\" with `machine` set to this host.",
            });
            Ok(AgentToolReply { value, found: Some(Found::Machine(CodeCodeMachine::added(machine, hosts, events))) })
        }
        LIST_DIRECTORY => {
            let listing = host.list_directory(text(args, "path").map(PathBuf::from)).await?;
            let value = json!({ "host": machine, "path": listing.path, "parent": listing.parent, "entries": listing.entries });
            Ok(AgentToolReply { value, found: None })
        }
        OPEN_PROJECT => {
            let path = text(args, "path").ok_or_else(|| anyhow::anyhow!("`path` is required"))?;
            let project = host.open_project(PathBuf::from(path)).await?;
            let value = json!({
                "project": project.name,
                "host": machine,
                "path": project.path,
                "branch": project.detail,
                "hint": "Pass this path as `project` to build, start and the other tools; they run on that machine.",
            });
            let found = Found::Projects(vec![CodeCodeWorkspace::project(machine, project, hosts, events)]);
            Ok(AgentToolReply { value, found: Some(found) })
        }
        _ => anyhow::bail!("Unknown tool: {name}"),
    }
}


/// A string argument; a blank one counts as not given.
fn text(args: &Value, key: &str) -> Option<String> {
    args.get(key).and_then(Value::as_str).map(str::trim).filter(|s| !s.is_empty()).map(str::to_string)
}
