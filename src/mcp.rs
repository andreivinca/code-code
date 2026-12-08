//! MCP (Model Context Protocol) server, so coding agents can drive code-code: list projects,
//! build and read the errors, start/stop the startup projects, read terminal output, open files.
//!
//! The server speaks Streamable HTTP on `http://127.0.0.1:<port>/mcp` (JSON responses, no SSE).
//! `code-code --mcp-stdio` is a stdio bridge to it, for clients that launch MCP servers as commands.
//! Protocol messages are answered on the server thread; tool calls run on the UI thread
//! (see `Shell::run_tool`) and answer through `ToolCall::reply`.

use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};

use serde_json::{Value, json};
use smol::channel::{Sender, bounded};

pub const DEFAULT_PORT: u16 = 47811;

const PROTOCOL_VERSIONS: &[&str] = &["2025-06-18", "2025-03-26", "2024-11-05"];

const INSTRUCTIONS: &str = "code-code is a minimal Visual Studio-like IDE for .NET. Each open solution is a \
project. Most tools take an optional `project` (its name, git branch or solution path); without it they act \
on the project shown in the IDE. `build` compiles and returns the compiler errors and warnings. `start` is \
Visual Studio's F5: it builds the startup projects and runs them, each in its own terminal tab; read their \
output with `get_terminal_output` and end them with `stop`.";

/// A `tools/call` for the UI thread to run.
pub struct ToolCall {
    pub name: String,
    pub args: Value,
    pub reply: Sender<Result<Value, String>>,
}

/// Listen on localhost in the background. Fails when the port is taken (e.g. by another code-code).
pub fn serve(port: u16, calls: Sender<ToolCall>) -> std::io::Result<()> {
    let listener = TcpListener::bind(("127.0.0.1", port))?;
    std::thread::Builder::new().name("mcp-server".into()).spawn(move || {
        for stream in listener.incoming().flatten() {
            let calls = calls.clone();
            let _ = std::thread::Builder::new().name("mcp-connection".into()).spawn(move || {
                let _ = handle_connection(stream, &calls);
            });
        }
    })?;
    Ok(())
}

fn handle_connection(stream: TcpStream, calls: &Sender<ToolCall>) -> std::io::Result<()> {
    let mut reader = BufReader::new(stream.try_clone()?);
    let mut out = stream;
    loop {
        let mut request_line = String::new();
        if reader.read_line(&mut request_line)? == 0 {
            return Ok(());
        }
        let mut parts = request_line.split_whitespace();
        let method = parts.next().unwrap_or_default().to_string();
        let path = parts.next().unwrap_or_default().split('?').next().unwrap_or_default().to_string();

        let (mut length, mut origin, mut close) = (0usize, None::<String>, false);
        loop {
            let mut line = String::new();
            if reader.read_line(&mut line)? == 0 {
                return Ok(());
            }
            let line = line.trim_end();
            if line.is_empty() {
                break;
            }
            if let Some((name, value)) = line.split_once(':') {
                let value = value.trim();
                match name.trim().to_ascii_lowercase().as_str() {
                    "content-length" => length = value.parse().unwrap_or(0),
                    "origin" => origin = Some(value.to_string()),
                    "connection" => close = value.eq_ignore_ascii_case("close"),
                    _ => {}
                }
            }
        }
        let mut body = vec![0; length];
        reader.read_exact(&mut body)?;

        // Browsers send an Origin; only local pages may talk to us (DNS rebinding protection).
        let (status, payload) = if origin.as_deref().is_some_and(|o| !is_local_origin(o)) {
            (403, None)
        } else if path != "/mcp" && path != "/" {
            (404, None)
        } else if method != "POST" {
            (405, None)
        } else {
            match serde_json::from_slice::<Value>(&body) {
                Ok(message) => match handle_payload(message, calls) {
                    Some(response) => (200, Some(response)),
                    None => (202, None),
                },
                Err(_) => (200, Some(error_response(Value::Null, -32700, "Parse error"))),
            }
        };
        write_response(&mut out, status, payload.as_ref())?;
        if close {
            return Ok(());
        }
    }
}

fn is_local_origin(origin: &str) -> bool {
    let host = origin.split("://").nth(1).unwrap_or(origin);
    let host = host.split('/').next().unwrap_or_default();
    let host = host.rsplit_once(':').map_or(host, |(h, port)| if port.chars().all(|c| c.is_ascii_digit()) { h } else { host });
    matches!(host, "localhost" | "127.0.0.1" | "[::1]")
}

fn write_response(out: &mut TcpStream, status: u16, payload: Option<&Value>) -> std::io::Result<()> {
    let reason = match status {
        200 => "OK",
        202 => "Accepted",
        403 => "Forbidden",
        404 => "Not Found",
        405 => "Method Not Allowed",
        _ => "Error",
    };
    let body = payload.map(|p| p.to_string()).unwrap_or_default();
    let mut head = format!("HTTP/1.1 {status} {reason}\r\nContent-Length: {}\r\n", body.len());
    if payload.is_some() {
        head.push_str("Content-Type: application/json\r\n");
    }
    if status == 405 {
        head.push_str("Allow: POST\r\n");
    }
    head.push_str("\r\n");
    out.write_all(head.as_bytes())?;
    out.write_all(body.as_bytes())?;
    out.flush()
}

/// One message or a batch; `None` when nothing needs answering (notifications, responses).
fn handle_payload(payload: Value, calls: &Sender<ToolCall>) -> Option<Value> {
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
        "tools/list" => Ok(json!({ "tools": tools() })),
        "tools/call" => call_tool(&params, calls),
        _ => Err((-32601, format!("Method not found: {method}"))),
    };
    Some(match result {
        Ok(result) => json!({ "jsonrpc": "2.0", "id": id, "result": result }),
        Err((code, message)) => error_response(id, code, &message),
    })
}

fn error_response(id: Value, code: i64, message: &str) -> Value {
    json!({ "jsonrpc": "2.0", "id": id, "error": { "code": code, "message": message } })
}

fn call_tool(params: &Value, calls: &Sender<ToolCall>) -> Result<Value, (i64, String)> {
    let name = params.get("name").and_then(Value::as_str).ok_or((-32602, "Missing tool name".to_string()))?;
    if !tools().iter().any(|t| t["name"] == name) {
        return Err((-32602, format!("Unknown tool: {name}")));
    }
    let args = params.get("arguments").cloned().unwrap_or_else(|| json!({}));
    let (reply, answer) = bounded(1);
    calls
        .send_blocking(ToolCall { name: name.to_string(), args, reply })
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

fn tools() -> Vec<Value> {
    let project = json!({
        "type": "string",
        "description": "Project name, git branch or solution path. Defaults to the project shown in the IDE."
    });
    let wait = |what: &str| json!({ "type": "boolean", "description": format!("Wait until {what} (default true)."), "default": true });
    let timeout = json!({ "type": "integer", "description": "Seconds to wait at most (default 600).", "default": 600 });
    let schema = |properties: Value, required: &[&str]| json!({ "type": "object", "properties": properties, "required": required });
    vec![
        json!({
            "name": "list_projects",
            "title": "List projects",
            "description": "The projects (open solutions) in code-code, with their path, git branch and whether they are building or running.",
            "inputSchema": schema(json!({}), &[]),
            "annotations": { "readOnlyHint": true },
        }),
        json!({
            "name": "get_status",
            "title": "Get project status",
            "description": "A project's state: idle/building/running, configuration, startup selection and its options, open files, terminal tabs.",
            "inputSchema": schema(json!({ "project": project }), &[]),
            "annotations": { "readOnlyHint": true },
        }),
        json!({
            "name": "build",
            "title": "Build",
            "description": "Build the solution (or only the startup projects) in a Build terminal tab. Returns success and the compiler errors and warnings with file, line and column.",
            "inputSchema": schema(json!({
                "project": project,
                "target": { "type": "string", "enum": ["solution", "startup"], "description": "What to build (default solution).", "default": "solution" },
                "rebuild": { "type": "boolean", "description": "Rebuild everything (--no-incremental).", "default": false },
                "wait": wait("the build finishes"),
                "timeout_seconds": timeout,
            }), &[]),
        }),
        json!({
            "name": "get_build_errors",
            "title": "Get build errors",
            "description": "The errors and warnings of the project's last build.",
            "inputSchema": schema(json!({ "project": project }), &[]),
            "annotations": { "readOnlyHint": true },
        }),
        json!({
            "name": "start",
            "title": "Start (F5)",
            "description": "Build the startup projects and run them, each in its own terminal tab, like F5 in Visual Studio. Returns the build result; when it succeeded the apps are running.",
            "inputSchema": schema(json!({ "project": project, "wait": wait("the build finishes and the apps start"), "timeout_seconds": timeout }), &[]),
        }),
        json!({
            "name": "stop",
            "title": "Stop",
            "description": "Stop the build and the running apps of a project (Shift+F5).",
            "inputSchema": schema(json!({ "project": project }), &[]),
        }),
        json!({
            "name": "restart",
            "title": "Restart",
            "description": "Stop the running apps, rebuild and start them again (Ctrl+Shift+F5).",
            "inputSchema": schema(json!({ "project": project, "wait": wait("the build finishes and the apps start"), "timeout_seconds": timeout }), &[]),
        }),
        json!({
            "name": "get_terminal_output",
            "title": "Get terminal output",
            "description": "The text of a terminal tab: an app's console log, the build output or a shell.",
            "inputSchema": schema(json!({
                "project": project,
                "terminal": { "type": ["string", "integer"], "description": "Tab title (e.g. 'Build' or a project name) or index from get_status. Defaults to the selected tab." },
                "tail_lines": { "type": "integer", "description": "Only the last N lines (default 200, 0 for all).", "default": 200 },
            }), &[]),
            "annotations": { "readOnlyHint": true },
        }),
        json!({
            "name": "set_startup",
            "title": "Set startup",
            "description": "Choose what start runs: a launch profile from the .slnLaunch file or a single project (names from get_status). Optionally change the configuration.",
            "inputSchema": schema(json!({
                "project": project,
                "startup": { "type": "string", "description": "Launch profile or project name." },
                "configuration": { "type": "string", "description": "Debug, Release, ..." },
            }), &[]),
        }),
        json!({
            "name": "open_project",
            "title": "Open project",
            "description": "Open a solution, or a folder such as your git worktree, as a project in code-code and show it. A worktree folder without a solution at its top opens the same solution as an open project of that repository. Returns the project's path: pass it as `project` to build, start and the other tools so they act on your worktree.",
            "inputSchema": schema(json!({
                "path": { "type": "string", "description": "Absolute path of a .sln/.slnx/project file, or of a folder (e.g. a git worktree)." },
            }), &["path"]),
        }),
        json!({
            "name": "list_worktrees",
            "title": "List git worktrees",
            "description": "The git worktrees of a project's repository: path, branch, and the project already open for it, if any.",
            "inputSchema": schema(json!({ "project": project }), &[]),
            "annotations": { "readOnlyHint": true },
        }),
        json!({
            "name": "open_file",
            "title": "Open file",
            "description": "Show a file in the editor, optionally at a line and column, switching to its project.",
            "inputSchema": schema(json!({
                "path": { "type": "string", "description": "Absolute file path." },
                "line": { "type": "integer", "description": "1-based line." },
                "column": { "type": "integer", "description": "1-based column." },
                "project": project,
            }), &["path"]),
        }),
    ]
}

/// `code-code --mcp-stdio`: relay newline-delimited JSON-RPC between stdin/stdout and the running code-code.
pub fn stdio_bridge(port: u16) -> anyhow::Result<()> {
    let stdin = std::io::stdin();
    let mut stdout = std::io::stdout();
    for line in stdin.lock().lines() {
        let line = line?;
        if line.trim().is_empty() {
            continue;
        }
        let reply = match post(port, &line) {
            Ok(body) if body.trim().is_empty() => continue,
            Ok(body) => serde_json::from_str::<Value>(&body).map(|v| v.to_string()).unwrap_or(body),
            Err(e) => {
                // Answer requests so the client doesn't hang; notifications need no answer.
                let Ok(message) = serde_json::from_str::<Value>(&line) else { continue };
                let Some(id) = message.get("id").cloned() else { continue };
                error_response(id, -32000, &format!("code-code is not running (nothing on 127.0.0.1:{port}): {e}")).to_string()
            }
        };
        writeln!(stdout, "{reply}")?;
        stdout.flush()?;
    }
    Ok(())
}

fn post(port: u16, body: &str) -> std::io::Result<String> {
    let mut stream = TcpStream::connect(("127.0.0.1", port))?;
    write!(
        stream,
        "POST /mcp HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nContent-Type: application/json\r\nAccept: application/json, text/event-stream\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
        body.len()
    )?;
    let mut response = String::new();
    stream.read_to_string(&mut response)?;
    Ok(response.split_once("\r\n\r\n").map(|(_, b)| b.to_string()).unwrap_or_default())
}

#[cfg(test)]
mod tests {
    use super::{handle_payload, is_local_origin};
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
    fn only_local_origins_are_allowed() {
        assert!(is_local_origin("http://localhost:3000"));
        assert!(is_local_origin("http://127.0.0.1"));
        assert!(!is_local_origin("https://evil.example"));
        assert!(!is_local_origin("http://localhost.evil.example"));
    }
}
