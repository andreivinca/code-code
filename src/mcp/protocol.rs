//! The JSON-RPC messages of MCP: the handshake and the tool list are answered here,
//! tool calls are handed to the UI thread.

use serde_json::{Value, json};
use smol::channel::{Sender, bounded};

use super::tools::{Tool, ToolArgs, catalog};

const PROTOCOL_VERSIONS: &[&str] = &["2025-06-18", "2025-03-26", "2024-11-05"];

const INSTRUCTIONS: &str = "code-code is a minimal Visual Studio-like IDE for .NET. Each open solution is a \
project. Most tools take an optional `project` (its name, git branch or solution path); without it they act \
on the project shown in the IDE. `build` compiles and returns the compiler errors and warnings. `start` is \
Visual Studio's F5: it builds the startup projects and runs them, each in its own terminal tab; read their \
output with `get_terminal_output` and end them with `stop`. Use `list_terminals` for every bottom-panel \
tab and its stable id, `open_terminal` for a new shell, and `execute_terminal_command` or \
`send_terminal_input` for an existing live PTY. Submitted input runs asynchronously; read its output \
separately. Debugger output-only tabs cannot accept terminal input.";

/// A `tools/call` for the UI thread to run.
pub struct ToolCall {
    pub tool: Tool,
    pub args: ToolArgs,
    pub reply: Sender<Result<Value, String>>,
}

/// One message or a batch; `None` when nothing needs answering (notifications, responses).
pub(super) fn handle_payload(payload: Value, calls: &Sender<ToolCall>) -> Option<Value> {
    match payload {
        Value::Array(messages) => {
            let responses: Vec<Value> = messages.into_iter().filter_map(|m| handle_message(m, calls)).collect();
            (!responses.is_empty()).then(|| Value::Array(responses))
        }
        message => handle_message(message, calls),
    }
}

fn handle_message(message: Value, calls: &Sender<ToolCall>) -> Option<Value> {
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
                "instructions": INSTRUCTIONS,
            }))
        }
        "ping" => Ok(json!({})),
        "tools/list" => Ok(json!({ "tools": catalog() })),
        "tools/call" => call_tool(&params, calls),
        _ => Err((-32601, format!("Method not found: {method}"))),
    };
    Some(match result {
        Ok(result) => json!({ "jsonrpc": "2.0", "id": id, "result": result }),
        Err((code, message)) => error_response(id, code, &message),
    })
}

pub(super) fn error_response(id: Value, code: i64, message: &str) -> Value {
    json!({ "jsonrpc": "2.0", "id": id, "error": { "code": code, "message": message } })
}

fn call_tool(params: &Value, calls: &Sender<ToolCall>) -> Result<Value, (i64, String)> {
    let name = params.get("name").and_then(Value::as_str).ok_or((-32602, "Missing tool name".to_string()))?;
    let Some(tool) = Tool::from_name(name) else {
        return Err((-32602, format!("Unknown tool: {name}")));
    };
    let args = ToolArgs::new(params.get("arguments").cloned().unwrap_or_else(|| json!({})));
    let (reply, answer) = bounded(1);
    calls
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
    use super::handle_payload;
    use serde_json::json;

    #[test]
    fn answers_protocol_messages_without_the_ui() {
        let (tx, _rx) = smol::channel::unbounded();
        let init = handle_payload(json!({"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"2025-03-26"}}), &tx).unwrap();
        assert_eq!(init["result"]["protocolVersion"], "2025-03-26");
        assert!(handle_payload(json!({"jsonrpc":"2.0","method":"notifications/initialized"}), &tx).is_none());
        let list = handle_payload(json!({"jsonrpc":"2.0","id":2,"method":"tools/list"}), &tx).unwrap();
        assert!(list["result"]["tools"].as_array().unwrap().iter().any(|t| t["name"] == "build"));
        let unknown = handle_payload(json!({"jsonrpc":"2.0","id":3,"method":"nope"}), &tx).unwrap();
        assert_eq!(unknown["error"]["code"], -32601);
    }

    #[test]
    fn navigation_tools_are_listed_and_routed_with_project_scope() {
        let (tx, rx) = smol::channel::unbounded::<crate::mcp::ToolCall>();
        let worker = std::thread::spawn(move || {
            for expected in [crate::mcp::Tool::NavigateBack, crate::mcp::Tool::NavigateForward] {
                let call = rx.recv_blocking().unwrap();
                assert_eq!(call.tool, expected);
                assert_eq!(call.args.text("project"), Some("sample"));
                call.reply.send_blocking(Ok(json!({ "moved": false, "location": null, "can_go_back": false, "can_go_forward": false }))).unwrap();
            }
        });
        let list = handle_payload(json!({ "jsonrpc": "2.0", "id": 1, "method": "tools/list" }), &tx).unwrap();
        for (id, name) in [(2, "navigate_back"), (3, "navigate_forward")] {
            let definition = list["result"]["tools"].as_array().unwrap().iter().find(|tool| tool["name"] == name).unwrap();
            assert_eq!(definition["inputSchema"]["properties"]["project"]["type"], "string");
            let response = handle_payload(json!({ "jsonrpc": "2.0", "id": id, "method": "tools/call", "params": { "name": name, "arguments": { "project": "sample" } } }), &tx).unwrap();
            assert_eq!(response["result"]["isError"], false);
            let result: serde_json::Value = serde_json::from_str(response["result"]["content"][0]["text"].as_str().unwrap()).unwrap();
            assert_eq!(result["moved"], false);
            assert_eq!(result["location"], serde_json::Value::Null);
        }
        worker.join().unwrap();
    }

    #[test]
    fn startup_creation_and_direct_start_publish_and_route_their_arguments() {
        let (tx, rx) = smol::channel::unbounded::<crate::mcp::ToolCall>();
        let list = handle_payload(json!({ "jsonrpc": "2.0", "id": 1, "method": "tools/list" }), &tx).unwrap();
        let tools = list["result"]["tools"].as_array().unwrap();
        let create = tools.iter().find(|tool| tool["name"] == "create_startup_configuration").unwrap();
        assert_eq!(create["inputSchema"]["required"], json!(["name", "startup_projects"]));
        assert_eq!(create["inputSchema"]["properties"]["startup_projects"]["minItems"], 1);
        assert_eq!(create["inputSchema"]["properties"]["select"]["default"], true);
        for name in ["start", "restart", "set_startup"] {
            let definition = tools.iter().find(|tool| tool["name"] == name).unwrap();
            for argument in ["startup", "configuration"] {
                assert_eq!(definition["inputSchema"]["properties"][argument]["type"], "string");
            }
        }
        let worker = std::thread::spawn(move || {
            let create = rx.recv_blocking().unwrap();
            assert_eq!(create.tool, crate::mcp::Tool::CreateStartupConfiguration);
            assert_eq!(create.args.text("name"), Some("Services"));
            assert_eq!(create.args.value("startup_projects"), Some(&json!(["Api", "Worker"])));
            assert!(!create.args.flag("select", true));
            create.reply.send_blocking(Ok(json!({ "created": "Services" }))).unwrap();
            for expected in [crate::mcp::Tool::Start, crate::mcp::Tool::Restart] {
                let start = rx.recv_blocking().unwrap();
                assert_eq!(start.tool, expected);
                assert_eq!(start.args.text("project"), Some("App"));
                assert_eq!(start.args.text("startup"), Some("Services"));
                assert_eq!(start.args.text("configuration"), Some("Release"));
                start.reply.send_blocking(Ok(json!({ "state": "building" }))).unwrap();
            }
        });
        let response = handle_payload(json!({ "jsonrpc": "2.0", "id": 2, "method": "tools/call", "params": {
            "name": "create_startup_configuration", "arguments": { "name": "Services", "startup_projects": ["Api", "Worker"], "select": false }
        } }), &tx).unwrap();
        assert_eq!(response["result"]["isError"], false);
        for (id, name) in [(3, "start"), (4, "restart")] {
            let response = handle_payload(json!({ "jsonrpc": "2.0", "id": id, "method": "tools/call", "params": {
                "name": name, "arguments": { "project": "App", "startup": "Services", "configuration": "Release" }
            } }), &tx).unwrap();
            assert_eq!(response["result"]["isError"], false);
        }
        worker.join().unwrap();
    }

    #[test]
    fn worktree_switch_is_a_separate_tool_with_explicit_replacement_semantics() {
        let (tx, rx) = smol::channel::unbounded::<crate::mcp::ToolCall>();
        let list = handle_payload(json!({ "jsonrpc": "2.0", "id": 1, "method": "tools/list" }), &tx).unwrap();
        let tools = list["result"]["tools"].as_array().unwrap();
        let switch = tools.iter().find(|tool| tool["name"] == "switch_worktree").unwrap();
        assert_eq!(switch["inputSchema"]["required"], json!(["worktree"]));
        assert_eq!(switch["inputSchema"]["properties"]["project"]["type"], "string");
        assert_eq!(switch["inputSchema"]["properties"]["worktree"]["type"], "string");
        let worker = std::thread::spawn(move || {
            let call = rx.recv_blocking().unwrap();
            assert_eq!(call.tool, crate::mcp::Tool::SwitchWorktree);
            assert_eq!(call.args.text("project"), Some("E:/repo/src/App.slnx"));
            assert_eq!(call.args.text("worktree"), Some("E:/repo-feature"));
            call.reply.send_blocking(Ok(json!({
                "mode": "replace", "changed": true, "reused_existing": false,
                "previous_path": "E:/repo/src/App.slnx", "path": "E:/repo-feature/src/App.slnx"
            }))).unwrap();
        });
        let response = handle_payload(json!({ "jsonrpc": "2.0", "id": 2, "method": "tools/call", "params": {
            "name": "switch_worktree", "arguments": { "project": "E:/repo/src/App.slnx", "worktree": "E:/repo-feature" }
        } }), &tx).unwrap();
        assert_eq!(response["result"]["isError"], false);
        let result: serde_json::Value = serde_json::from_str(response["result"]["content"][0]["text"].as_str().unwrap()).unwrap();
        assert_eq!(result["mode"], "replace");
        assert_eq!(result["path"], "E:/repo-feature/src/App.slnx");
        worker.join().unwrap();
    }

    #[test]
    fn terminal_tools_publish_their_contracts_and_preserve_project_ids_and_control_input() {
        use crate::mcp::Tool;

        let (tx, rx) = smol::channel::unbounded::<crate::mcp::ToolCall>();
        let list = handle_payload(json!({ "jsonrpc": "2.0", "id": 1, "method": "tools/list" }), &tx).unwrap();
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
                assert_eq!(call.tool, tool);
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
            } }), &tx).unwrap();
            assert_eq!(response["result"]["isError"], false);
        }
        worker.join().unwrap();
    }
}
