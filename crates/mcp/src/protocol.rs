//! The JSON-RPC messages of MCP: the handshake and the tool list are answered here,
//! tool calls are handed to the engine's thread.

use std::sync::Arc;

use code_code_core::agent_instructions;
use serde_json::{Value, json};
use smol::channel::{Sender, bounded};

use super::tools::{PluginTool, Tool, ToolArgs, catalog};

const PROTOCOL_VERSIONS: &[&str] = &["2025-06-18", "2025-03-26", "2024-11-05"];

const INSTRUCTIONS: &str = "code-code is a minimal Visual Studio-like IDE. Each open solution or folder is a \
project; plugins add what a kind of project builds, runs and debugs (.NET solutions, Node.js packages). Most tools take an \
optional `project` (its name, git branch or path); without it they act on the project shown in the IDE. \
`build` compiles and returns the compiler errors and warnings. `start` is Visual Studio's F5: it builds what \
the project starts (`get_status` run.options) and runs it, each app in its own terminal tab; read their \
output with `get_terminal_output` and end them with `stop`. Use `list_terminals` for every bottom-panel \
tab and its stable id, `open_terminal` for a new shell, and `execute_terminal_command` or \
`send_terminal_input` for an existing live PTY. Submitted input runs asynchronously; read its output \
separately. Debugger output-only tabs cannot accept terminal input. `project: \"@lead\"` is the machine's Lead, the \
terminal where the agent leading the work on that machine runs. `list_machines` lists the other machines added; any \
tool given `machine` runs there, so `get_terminal_output` and `send_terminal_input` with `project: \"@lead\"` and \
`machine` read and talk to the agent leading the work on that machine. Tools whose description starts with \"UI tool:\" only \
change what the user sees in the code-code window (a panel, a tab, a highlight): use them to show the user what is \
happening or when the user asks to see something, never to get the work done; the other tools read and do everything \
the work needs. The user's suggestions for agents follow; `get_agent_instructions` reads them again.";

/// Which tool a call is for.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ToolId {
    Server(Tool),
    /// A plugin's tool, for the projects of its `kind`.
    Plugin { kind: String, name: String },
    /// A tool of the remote plugin of `kind`.
    Remote { kind: String, name: String },
    /// A tool of the window that serves MCP ([`crate::WindowTools`]).
    Window(String),
}

impl ToolId {
    /// The server's tool called `name`, else the plugin tool of `plugin_tools` called so.
    pub(crate) fn find(name: &str, plugin_tools: &[PluginTool]) -> Option<ToolId> {
        Tool::from_name(name).map(ToolId::Server).or_else(|| {
            let tool = plugin_tools.iter().find(|tool| tool.name == name)?;
            let (kind, name) = (tool.kind.clone(), tool.name.clone());
            Some(match tool.remote {
                true => ToolId::Remote { kind, name },
                false => ToolId::Plugin { kind, name },
            })
        })
    }

    pub fn name(&self) -> &str {
        match self {
            ToolId::Server(tool) => tool.name(),
            ToolId::Plugin { name, .. } | ToolId::Remote { name, .. } | ToolId::Window(name) => name,
        }
    }

    /// Whether the call acts on one project; see [`Tool::acts_on_project`].
    pub(crate) fn acts_on_project(&self) -> bool {
        match self {
            ToolId::Server(tool) => tool.acts_on_project(),
            ToolId::Plugin { .. } => true,
            ToolId::Remote { .. } | ToolId::Window(_) => false,
        }
    }
}

/// A `tools/call` for the engine's thread to run.
pub struct ToolCall {
    pub tool: ToolId,
    pub args: ToolArgs,
    pub reply: Sender<Result<Value, String>>,
}

/// Where the server thread sends tool calls, and the tools the app's plugins and its
/// window add.
#[derive(Clone)]
pub struct Router {
    calls: Sender<ToolCall>,
    plugin_tools: Arc<[PluginTool]>,
    /// What `tools/list` says of the window's tools.
    window_tools: Arc<[Value]>,
}

impl Router {
    pub fn new(calls: Sender<ToolCall>, plugin_tools: Vec<PluginTool>, window_tools: Vec<Value>) -> Self {
        Self { calls, plugin_tools: plugin_tools.into(), window_tools: window_tools.into() }
    }

    fn tool(&self, name: &str) -> Option<ToolId> {
        ToolId::find(name, &self.plugin_tools).or_else(|| {
            let listed = self.window_tools.iter().any(|tool| tool["name"] == name);
            listed.then(|| ToolId::Window(name.to_string()))
        })
    }
}

/// One message or a batch; `None` when nothing needs answering (notifications, responses).
pub(super) fn handle_payload(payload: Value, router: &Router) -> Option<Value> {
    match payload {
        Value::Array(messages) => {
            let responses: Vec<Value> = messages.into_iter().filter_map(|m| handle_message(m, router)).collect();
            (!responses.is_empty()).then(|| Value::Array(responses))
        }
        message => handle_message(message, router),
    }
}

fn handle_message(message: Value, router: &Router) -> Option<Value> {
    let method = message.get("method")?.as_str()?.to_string();
    let id = message.get("id")?.clone();
    let params = message.get("params").cloned().unwrap_or(Value::Null);
    let result = match method.as_str() {
        "initialize" => {
            let requested = params.get("protocolVersion").and_then(Value::as_str).unwrap_or_default();
            let version = PROTOCOL_VERSIONS.iter().find(|v| **v == requested).unwrap_or(&PROTOCOL_VERSIONS[0]);
            Ok(json!({
                "protocolVersion": version,
                "capabilities": { "tools": { "listChanged": false } },
                "serverInfo": { "name": "code-code", "title": "code-code", "version": env!("CARGO_PKG_VERSION") },
                "instructions": instructions(),
            }))
        }
        "ping" => Ok(json!({})),
        "tools/list" => Ok(json!({ "tools": catalog(&router.plugin_tools, &router.window_tools) })),
        "tools/call" => call_tool(&params, router),
        _ => Err((-32601, format!("Method not found: {method}"))),
    };
    Some(match result {
        Ok(result) => json!({ "jsonrpc": "2.0", "id": id, "result": result }),
        Err((code, message)) => error_response(id, code, &message),
    })
}

/// What the server tells agents at the handshake: how its tools fit together, then the
/// user's suggestions, read again for each session so changes to the file count at once.
fn instructions() -> String {
    format!("{INSTRUCTIONS}\n\n{}", agent_instructions::read())
}

pub(super) fn error_response(id: Value, code: i64, message: &str) -> Value {
    json!({ "jsonrpc": "2.0", "id": id, "error": { "code": code, "message": message } })
}

fn call_tool(params: &Value, router: &Router) -> Result<Value, (i64, String)> {
    let name = params.get("name").and_then(Value::as_str).ok_or((-32602, "Missing tool name".to_string()))?;
    let Some(tool) = router.tool(name) else {
        return Err((-32602, format!("Unknown tool: {name}")));
    };
    let args = ToolArgs::new(params.get("arguments").cloned().unwrap_or_else(|| json!({})));
    let (reply, answer) = bounded(1);
    router
        .calls
        .send_blocking(ToolCall { tool, args, reply })
        .map_err(|_| (-32603, "code-code is shutting down".to_string()))?;
    let outcome = answer.recv_blocking().map_err(|_| (-32603, "code-code dropped the request".to_string()))?;
    // Tool failures are results the model should see, not protocol errors.
    Ok(match outcome {
        Ok(value) => {
            let text = if let Value::String(s) = &value { s.clone() } else { serde_json::to_string_pretty(&value).unwrap_or_default() };
            json!({ "content": [{ "type": "text", "text": text }], "isError": false })
        }
        Err(message) => json!({ "content": [{ "type": "text", "text": message }], "isError": true }),
    })
}

#[cfg(test)]
mod tests {
    use super::{PluginTool, Router, ToolId, handle_payload};
    use serde_json::json;

    #[test]
    fn answers_protocol_messages_without_the_engine() {
        let (tx, _rx) = smol::channel::unbounded();
        let router = Router::new(tx, Vec::new(), Vec::new());
        let init = handle_payload(json!({"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"2025-03-26"}}), &router).unwrap();
        assert_eq!(init["result"]["protocolVersion"], "2025-03-26");
        assert!(handle_payload(json!({"jsonrpc":"2.0","method":"notifications/initialized"}), &router).is_none());
        let list = handle_payload(json!({"jsonrpc":"2.0","id":2,"method":"tools/list"}), &router).unwrap();
        assert!(list["result"]["tools"].as_array().unwrap().iter().any(|t| t["name"] == "build"));
        let unknown = handle_payload(json!({"jsonrpc":"2.0","id":3,"method":"nope"}), &router).unwrap();
        assert_eq!(unknown["error"]["code"], -32601);
    }

    #[test]
    fn the_handshake_ends_with_the_users_suggestions() {
        let (tx, _rx) = smol::channel::unbounded();
        let router = Router::new(tx, Vec::new(), Vec::new());
        let init = handle_payload(json!({"jsonrpc":"2.0","id":1,"method":"initialize","params":{}}), &router).unwrap();
        let instructions = init["result"]["instructions"].as_str().unwrap();
        assert!(instructions.starts_with(super::INSTRUCTIONS));
        assert!(instructions.ends_with(&code_code_core::agent_instructions::read()));
        assert!(!crate::Tool::GetAgentInstructions.acts_on_project());
        assert!(!crate::Tool::OpenAgentInstructions.acts_on_project());
    }

    #[test]
    fn navigation_tools_are_listed_and_routed_with_project_scope() {
        let (tx, rx) = smol::channel::unbounded::<crate::ToolCall>();
        let router = Router::new(tx, Vec::new(), Vec::new());
        let worker = std::thread::spawn(move || {
            for expected in [crate::Tool::NavigateBack, crate::Tool::NavigateForward] {
                let call = rx.recv_blocking().unwrap();
                assert_eq!(call.tool, ToolId::Server(expected));
                assert_eq!(call.args.text("project"), Some("sample"));
                call.reply.send_blocking(Ok(json!({ "moved": false, "location": null, "can_go_back": false, "can_go_forward": false }))).unwrap();
            }
        });
        let list = handle_payload(json!({ "jsonrpc": "2.0", "id": 1, "method": "tools/list" }), &router).unwrap();
        for (id, name) in [(2, "navigate_back"), (3, "navigate_forward")] {
            let definition = list["result"]["tools"].as_array().unwrap().iter().find(|tool| tool["name"] == name).unwrap();
            assert_eq!(definition["inputSchema"]["properties"]["project"]["type"], "string");
            let response = handle_payload(json!({ "jsonrpc": "2.0", "id": id, "method": "tools/call", "params": { "name": name, "arguments": { "project": "sample" } } }), &router).unwrap();
            assert_eq!(response["result"]["isError"], false);
            let result: serde_json::Value = serde_json::from_str(response["result"]["content"][0]["text"].as_str().unwrap()).unwrap();
            assert_eq!(result["moved"], false);
            assert_eq!(result["location"], serde_json::Value::Null);
        }
        worker.join().unwrap();
    }

    #[test]
    fn plugin_tools_and_run_options_publish_and_route_their_arguments() {
        let (tx, rx) = smol::channel::unbounded::<crate::ToolCall>();
        let definition = json!({
            "name": "create_startup_configuration",
            "inputSchema": { "type": "object", "properties": { "name": { "type": "string" } }, "required": ["name"] },
        });
        let router = Router::new(tx, vec![PluginTool::new("dotnet", definition)], Vec::new());
        let list = handle_payload(json!({ "jsonrpc": "2.0", "id": 1, "method": "tools/list" }), &router).unwrap();
        let tools = list["result"]["tools"].as_array().unwrap();
        let create = tools.iter().find(|tool| tool["name"] == "create_startup_configuration").unwrap();
        assert_eq!(create["inputSchema"]["required"], json!(["name"]));
        assert_eq!(create["inputSchema"]["properties"]["project"]["type"], "string");
        for name in ["start", "restart", "set_run_options"] {
            let definition = tools.iter().find(|tool| tool["name"] == name).unwrap();
            assert_eq!(definition["inputSchema"]["properties"]["options"]["type"], "object");
        }
        let worker = std::thread::spawn(move || {
            let create = rx.recv_blocking().unwrap();
            assert_eq!(create.tool, ToolId::Plugin { kind: "dotnet".into(), name: "create_startup_configuration".into() });
            assert_eq!(create.args.text("name"), Some("Services"));
            create.reply.send_blocking(Ok(json!({ "created": "Services" }))).unwrap();
            for expected in [crate::Tool::Start, crate::Tool::Restart] {
                let start = rx.recv_blocking().unwrap();
                assert_eq!(start.tool, ToolId::Server(expected));
                assert_eq!(start.args.text("project"), Some("App"));
                let options = start.args.run_options().unwrap();
                assert!(options.contains(&("Startup".to_string(), "Services".to_string())));
                assert!(options.contains(&("Configuration".to_string(), "Release".to_string())));
                start.reply.send_blocking(Ok(json!({ "state": "building" }))).unwrap();
            }
        });
        let response = handle_payload(json!({ "jsonrpc": "2.0", "id": 2, "method": "tools/call", "params": {
            "name": "create_startup_configuration", "arguments": { "name": "Services" }
        } }), &router).unwrap();
        assert_eq!(response["result"]["isError"], false);
        for (id, name) in [(3, "start"), (4, "restart")] {
            let response = handle_payload(json!({ "jsonrpc": "2.0", "id": id, "method": "tools/call", "params": {
                "name": name, "arguments": { "project": "App", "options": { "Startup": "Services", "Configuration": "Release" } }
            } }), &router).unwrap();
            assert_eq!(response["result"]["isError"], false);
        }
        worker.join().unwrap();
    }

    #[test]
    fn worktree_switch_is_a_separate_tool_with_explicit_replacement_semantics() {
        let (tx, rx) = smol::channel::unbounded::<crate::ToolCall>();
        let router = Router::new(tx, Vec::new(), Vec::new());
        let list = handle_payload(json!({ "jsonrpc": "2.0", "id": 1, "method": "tools/list" }), &router).unwrap();
        let tools = list["result"]["tools"].as_array().unwrap();
        let switch = tools.iter().find(|tool| tool["name"] == "switch_worktree").unwrap();
        assert_eq!(switch["inputSchema"]["required"], json!(["worktree"]));
        assert_eq!(switch["inputSchema"]["properties"]["project"]["type"], "string");
        assert_eq!(switch["inputSchema"]["properties"]["worktree"]["type"], "string");
        let worker = std::thread::spawn(move || {
            let call = rx.recv_blocking().unwrap();
            assert_eq!(call.tool, ToolId::Server(crate::Tool::SwitchWorktree));
            assert_eq!(call.args.text("project"), Some("E:/repo/src/App.slnx"));
            assert_eq!(call.args.text("worktree"), Some("E:/repo-feature"));
            call.reply.send_blocking(Ok(json!({
                "mode": "replace", "changed": true, "reused_existing": false,
                "previous_path": "E:/repo/src/App.slnx", "path": "E:/repo-feature/src/App.slnx"
            }))).unwrap();
        });
        let response = handle_payload(json!({ "jsonrpc": "2.0", "id": 2, "method": "tools/call", "params": {
            "name": "switch_worktree", "arguments": { "project": "E:/repo/src/App.slnx", "worktree": "E:/repo-feature" }
        } }), &router).unwrap();
        assert_eq!(response["result"]["isError"], false);
        let result: serde_json::Value = serde_json::from_str(response["result"]["content"][0]["text"].as_str().unwrap()).unwrap();
        assert_eq!(result["mode"], "replace");
        assert_eq!(result["path"], "E:/repo-feature/src/App.slnx");
        worker.join().unwrap();
    }

    #[test]
    fn terminal_tools_publish_their_contracts_and_preserve_project_ids_and_control_input() {
        use crate::Tool;

        let (tx, rx) = smol::channel::unbounded::<crate::ToolCall>();
        let router = Router::new(tx, Vec::new(), Vec::new());
        let list = handle_payload(json!({ "jsonrpc": "2.0", "id": 1, "method": "tools/list" }), &router).unwrap();
        let tools = list["result"]["tools"].as_array().unwrap();
        for (name, required) in [
            ("list_terminals", json!([])), ("open_terminal", json!([])),
            ("select_terminal", json!(["terminal"])), ("close_terminal", json!(["terminal"])),
            ("execute_terminal_command", json!(["terminal", "command"])),
            ("send_terminal_input", json!(["terminal"])), ("rename_terminal", json!(["terminal", "title"])),
            ("set_bottom_panel_visibility", json!(["visible"])),
        ] {
            let definition = tools.iter().find(|tool| tool["name"] == name).unwrap();
            assert_eq!(definition["inputSchema"]["required"], required, "{name}");
        }
        let requests = vec![
            (Tool::ListTerminals, json!({ "project": "App" })),
            (Tool::OpenTerminal, json!({ "project": "App", "title": "Agent shell", "select": false })),
            (Tool::SelectTerminal, json!({ "project": "App", "terminal": "panel:debug", "section": "watch" })),
            (Tool::ExecuteTerminalCommand, json!({ "project": "App", "terminal": "terminal:123", "command": "echo hello" })),
            (Tool::SendTerminalInput, json!({ "project": "App", "terminal": "terminal:123", "text": "\u{3}", "press_enter": false })),
            (Tool::RenameTerminal, json!({ "project": "App", "terminal": "terminal:123", "title": "Renamed" })),
            (Tool::SetBottomPanelVisibility, json!({ "project": "App", "visible": false })),
            (Tool::CloseTerminal, json!({ "project": "App", "terminal": "terminal:123" })),
        ];
        let expected = requests.clone();
        let worker = std::thread::spawn(move || {
            for (tool, arguments) in expected {
                let call = rx.recv_blocking().unwrap();
                assert_eq!(call.tool, ToolId::Server(tool));
                assert_eq!(call.args.text("project"), Some("App"));
                for (key, value) in arguments.as_object().unwrap() {
                    assert_eq!(call.args.value(key), Some(value));
                }
                call.reply.send_blocking(Ok(json!({ "submitted": true }))).unwrap();
            }
        });
        for (index, (tool, arguments)) in requests.into_iter().enumerate() {
            let response = handle_payload(json!({ "jsonrpc": "2.0", "id": index + 2, "method": "tools/call", "params": {
                "name": tool.name(), "arguments": arguments
            } }), &router).unwrap();
            assert_eq!(response["result"]["isError"], false);
        }
        worker.join().unwrap();
    }
}
