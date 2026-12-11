//! The plugin's MCP tools: what Add Remote code-code Project does in the palette,
//! for agents.

use std::path::PathBuf;
use std::rc::Rc;

use code_code_core::events::Events;
use code_code_core::plugin::remote::{AgentToolReply, LocalFuture};
use serde_json::{Value, json};

use crate::host::{Host, Hosts};
use crate::workspace::CodeCodeWorkspace;

const LIST_PROJECTS: &str = "list_remote_projects";
const LIST_DIRECTORY: &str = "list_remote_directory";
const ADD_PROJECT: &str = "add_remote_project";
const ADD_ALL_PROJECTS: &str = "add_all_remote_projects";

/// What `tools/list` says of the tools.
pub(crate) fn definitions() -> Vec<Value> {
    let host = json!({ "type": "string", "description": "The machine, as ssh names it: a host name, user@host or a Host of ~/.ssh/config." });
    let program = json!({ "type": "string", "description": "Where code-code is on that machine (C:\\Tools\\code-code\\code-code.exe), when it is not on its PATH. Remembered for the machine." });
    vec![
        json!({
            "name": LIST_PROJECTS,
            "title": "List remote projects",
            "description": "The projects open in the code-code of another machine, reached with ssh (`code-code` on that machine's PATH; a password, when the machine wants one, is asked in the code-code window). Starts a code-code without a window there when none runs. Each project's name, path there, kind and branch.",
            "inputSchema": { "type": "object", "properties": { "host": host, "program": program }, "required": ["host"] },
            "annotations": { "readOnlyHint": true },
        }),
        json!({
            "name": LIST_DIRECTORY,
            "title": "List a remote folder",
            "description": "The folders, and the files that open as projects, in a folder of another machine, to find a project to add with add_remote_project.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "host": host,
                    "program": program,
                    "path": { "type": "string", "description": "Absolute path of the folder on that machine (default: the home folder)." },
                },
                "required": ["host"],
            },
            "annotations": { "readOnlyHint": true },
        }),
        json!({
            "name": ADD_PROJECT,
            "title": "Add remote project",
            "description": "Add a project of another machine to this code-code's list and show it, or activate it if already there. The project runs on that machine, opened in its code-code if need be, and both machines share its workspace: files, terminals, builds and debugging. Every tool given its returned `path` as `project` (or acting on it while it is shown) runs on that machine.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "host": host,
                    "program": program,
                    "path": { "type": "string", "description": "Absolute path on that machine of a .sln/.slnx/project file or of a folder." },
                },
                "required": ["host", "path"],
            },
        }),
        json!({
            "name": ADD_ALL_PROJECTS,
            "title": "Add all remote projects",
            "description": "Add every project of another machine's code-code to this code-code's list and show the first, as add_remote_project does for one. The machine stays imported: a project it gets later joins the list the next time this code-code connects to it; one closed here does not come back.",
            "inputSchema": { "type": "object", "properties": { "host": host, "program": program }, "required": ["host"] },
        }),
    ]
}

/// Run tool `name`.
pub(crate) fn call(name: &str, args: Value, hosts: &Hosts, events: &Events) -> LocalFuture<anyhow::Result<AgentToolReply>> {
    let (name, hosts, events) = (name.to_string(), hosts.clone(), events.clone());
    Box::pin(async move {
        let machine = text(&args, "host").ok_or_else(|| anyhow::anyhow!("`host` is required"))?;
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
        LIST_PROJECTS => {
            let projects = host.list_projects().await?;
            Ok(reply(json!({ "host": machine, "projects": projects })))
        }
        LIST_DIRECTORY => {
            let listing = host.list_directory(text(args, "path").map(PathBuf::from)).await?;
            Ok(reply(json!({ "host": machine, "path": listing.path, "parent": listing.parent, "entries": listing.entries })))
        }
        ADD_PROJECT => {
            let path = text(args, "path").ok_or_else(|| anyhow::anyhow!("`path` is required"))?;
            let project = host.open_project(PathBuf::from(path)).await?;
            let value = json!({
                "project": project.name,
                "host": machine,
                "path": project.path,
                "branch": project.detail,
                "hint": "Pass this path as `project` to build, start and the other tools; they run on that machine.",
            });
            Ok(AgentToolReply { value, add: vec![CodeCodeWorkspace::project(machine, project, hosts, events)] })
        }
        ADD_ALL_PROJECTS => {
            let projects = host.list_projects().await?;
            hosts.import_all(machine, &projects);
            let value = json!({
                "host": machine,
                "projects": projects,
                "hint": "Pass a project's path as `project` to build, start and the other tools; they run on that machine.",
            });
            let add = projects.into_iter().map(|project| CodeCodeWorkspace::project(machine, project, hosts, events)).collect();
            Ok(AgentToolReply { value, add })
        }
        _ => anyhow::bail!("Unknown tool: {name}"),
    }
}

fn reply(value: Value) -> AgentToolReply {
    AgentToolReply { value, add: Vec::new() }
}

/// A string argument; a blank one counts as not given.
fn text(args: &Value, key: &str) -> Option<String> {
    args.get(key).and_then(Value::as_str).map(str::trim).filter(|s| !s.is_empty()).map(str::to_string)
}
