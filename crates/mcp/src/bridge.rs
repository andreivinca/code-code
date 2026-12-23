//! The stdio bridge, for MCP clients that launch servers as commands, and the
//! `context` command, for agents' hooks that run commands.

use std::io::{BufRead, BufReader, Read, Write};
use std::net::{Ipv4Addr, TcpStream};
use std::path::Path;
use std::time::{Duration, Instant};

use anyhow::{Context, ensure};
use serde_json::{Value, json};

use super::caller::{CALLER_FOLDER, CALLER_THREAD};
use super::protocol::{CALLER_UNAVAILABLE, error_response};
use crate::Tool;

/// `code-code --mcp-stdio [--thread <id>]`: relay newline-delimited JSON-RPC between stdin/stdout and the
/// running code-code, telling it in each request the folder the client works in and, for the agent of a chat's
/// thread, the thread. `port` says where that code-code serves MCP, which another one started
/// meanwhile may have changed.
pub fn stdio_bridge(port: impl Fn() -> u16, thread: Option<&str>) -> anyhow::Result<()> {
    let folder = std::env::current_dir()?;
    let stdin = std::io::stdin();
    let mut stdout = std::io::stdout();
    for line in stdin.lock().lines() {
        let line = line?;
        if line.trim().is_empty() {
            continue;
        }
        let reply = match serde_json::from_str::<Value>(&line) {
            Ok(mut request) => {
                mark_payload(&mut request, &folder, thread);
                match post(port(), &request) {
                    Ok(reply) => reply,
                    Err(error) => transport_error(&request, &format!("{error:#}")),
                }
            }
            Err(_) => Some(error_response(Value::Null, -32700, "Parse error")),
        };
        let Some(reply) = reply else {
            continue;
        };
        writeln!(stdout, "{reply}")?;
        stdout.flush()?;
    }
    Ok(())
}

/// `code-code context [project]`: print what the user has in front of them in the running
/// code-code (`get_editor_context`) as JSON, for an agent's hook to hand to the agent.
pub fn print_context(port: u16, project: Option<&str>) -> anyhow::Result<()> {
    let arguments = project.map_or_else(|| json!({}), |project| json!({ "project": project }));
    println!("{}", call_tool(port, Tool::GetEditorContext, arguments)?);
    Ok(())
}

/// Seconds `code-code hook post-edit` lets the language server take to catch up with a change.
const POST_EDIT_TIMEOUT: u64 = 20;

/// `code-code hook post-edit`: a Claude Code `PostToolUse` hook for the tools that write
/// a file (`Edit`, `Write`, `MultiEdit`). It reads the hook's input on stdin and, when the
/// running code-code's language server finds errors in the file written, prints them for
/// the agent to read with the tool's result. It prints nothing otherwise, also when
/// code-code is not running or reads no such file: a hook must not stand in the agent's way.
pub fn post_edit_hook(port: u16) -> anyhow::Result<()> {
    let mut input = String::new();
    std::io::stdin().read_to_string(&mut input)?;
    let Some(path) = serde_json::from_str::<Value>(&input).ok().and_then(|hook| hook.pointer("/tool_input/file_path")?.as_str().map(str::to_string)) else {
        return Ok(());
    };
    let arguments = json!({ "path": path, "severity": "error", "timeout_seconds": POST_EDIT_TIMEOUT });
    let Ok(report) = call_tool(port, Tool::GetDiagnostics, arguments) else {
        return Ok(());
    };
    if let Some(answer) = serde_json::from_str::<Value>(&report).ok().and_then(|report| errors_for_agent(&path, &report)) {
        println!("{answer}");
    }
    Ok(())
}

/// What the post-edit hook hands the agent of `get_diagnostics`'s `report` on `path`;
/// `None` when it finds no error.
fn errors_for_agent(path: &str, report: &Value) -> Option<Value> {
    let errors = report["errors"].as_u64().filter(|errors| *errors > 0)?;
    let listed = report["files"].as_array().into_iter().flatten().flat_map(|file| file["diagnostics"].as_array().into_iter().flatten());
    let lines: Vec<String> = listed
        .map(|d| {
            let code = d["code"].as_str().map(|code| format!(" [{code}]")).unwrap_or_default();
            format!("{}:{} {}{code}", d["line"], d["column"], d["message"].as_str().unwrap_or_default())
        })
        .collect();
    let context = format!("code-code: the language server finds {errors} error(s) in {path} after this change:\n{}", lines.join("\n"));
    Some(json!({ "hookSpecificOutput": { "hookEventName": "PostToolUse", "additionalContext": context } }))
}

/// Call `tool` of the running code-code with `arguments`; its answer's text.
fn call_tool(port: u16, tool: Tool, arguments: Value) -> anyhow::Result<String> {
    let request = json!({
        "jsonrpc": "2.0",
        "id": 1,
        "method": "tools/call",
        "params": { "name": tool.name(), "arguments": arguments },
    });
    let reply = post(port, &request)?.context("No MCP reply")?;
    let text = reply.pointer("/result/content/0/text").and_then(Value::as_str).ok_or_else(|| anyhow::anyhow!("Unexpected answer: {reply}"))?;
    anyhow::ensure!(reply.pointer("/result/isError") != Some(&Value::Bool(true)), "{text}");
    Ok(text.to_string())
}

/// Respond to each request in a failed exchange, leaving notifications unanswered.
fn transport_error(request: &Value, message: &str) -> Option<Value> {
    let reply = |item: &Value| Some(error_response(item.get("id")?.clone(), -32000, message));
    match request {
        Value::Array(items) => {
            let errors: Vec<_> = items.iter().filter_map(reply).collect();
            (!errors.is_empty()).then_some(Value::Array(errors))
        }
        item => reply(item),
    }
}

/// Tell the IDE which folder and thread sent each request.
fn mark_payload(payload: &mut Value, folder: &Path, thread: Option<&str>) {
    match payload {
        Value::Array(messages) => {
            for message in messages {
                mark_caller(message, folder, thread);
            }
        }
        message => mark_caller(message, folder, thread),
    }
}

fn mark_caller(message: &mut Value, folder: &Path, thread: Option<&str>) {
    let Some(request) = message.as_object_mut().filter(|message| message.contains_key("method") && message.contains_key("id")) else {
        return;
    };
    let Some(params) = request.entry("params").or_insert_with(|| json!({})).as_object_mut() else {
        return;
    };
    if let Some(meta) = params.entry("_meta").or_insert_with(|| json!({})).as_object_mut() {
        meta.insert(CALLER_FOLDER.into(), folder.to_string_lossy().into());
        if let Some(thread) = thread {
            meta.insert(CALLER_THREAD.into(), thread.into());
        }
    }
}

/// Whether what listens on `port` answers MCP as a code-code does.
pub(crate) fn is_code_code(port: u16) -> bool {
    let request = json!({ "jsonrpc": "2.0", "id": 1, "method": "initialize", "params": {} });
    let reply = exchange(port, wire(port, &request).as_bytes(), true);
    reply.is_ok_and(|reply| reply.is_some_and(|reply| reply["result"]["serverInfo"]["name"] == "code-code"))
}

/// `request` as it goes to the MCP server on `port`.
fn wire(port: u16, request: &Value) -> String {
    let body = request.to_string();
    format!(
        "POST /mcp HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nContent-Type: application/json\r\nAccept: application/json, text/event-stream\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
        body.len()
    )
}

fn post(port: u16, request: &Value) -> anyhow::Result<Option<Value>> {
    let wire = wire(port, request);
    deliver(request, |discovery| {
        exchange(port, wire.as_bytes(), discovery)
            .inspect_err(|error| {
                if let Some(io) = error.downcast_ref::<std::io::Error>() {
                    super::transport_failure(&format!("bridge {error}"), io);
                }
            })
            .with_context(|| format!("code-code MCP at 127.0.0.1:{port}"))
    })
}

/// Only discovery can be replayed after a lost response. A tool (including a
/// SQL batch) may have already run even if no bytes of its reply arrived.
fn deliver(request: &Value, mut send: impl FnMut(bool) -> anyhow::Result<Option<Value>>) -> anyhow::Result<Option<Value>> {
    let discovery = matches!(request.get("method").and_then(Value::as_str), Some("initialize" | "tools/list"));
    let started = Instant::now();
    let mut delays = [100, 250, 500, 1000, 1500].into_iter().map(Duration::from_millis);
    loop {
        let result = send(discovery);
        let retry = match &result {
            Ok(Some(reply)) => reply.pointer("/error/code").and_then(Value::as_i64) == Some(CALLER_UNAVAILABLE),
            Ok(None) => false,
            Err(error) => error.is::<std::io::Error>(),
        };
        let Some(delay) = delays.next().filter(|delay| discovery && retry && started.elapsed() + *delay < Duration::from_secs(5)) else {
            return result;
        };
        std::thread::sleep(delay);
    }
}

fn exchange(port: u16, wire: &[u8], discovery: bool) -> anyhow::Result<Option<Value>> {
    let addr = (Ipv4Addr::LOCALHOST, port).into();
    let mut stream = TcpStream::connect_timeout(&addr, Duration::from_secs(1)).context("connecting")?;
    if discovery {
        let timeout = Some(Duration::from_secs(3));
        stream.set_read_timeout(timeout)?;
        stream.set_write_timeout(timeout)?;
    }
    stream.write_all(wire).context("writing request")?;
    read_response(BufReader::new(stream))
}

/// The IDE sends Content-Length even for an empty 202. Once those bytes
/// arrive, a later socket reset cannot invalidate a complete reply.
fn read_response(mut reader: impl BufRead) -> anyhow::Result<Option<Value>> {
    let mut headers = reader.by_ref().take(16384).lines();
    let mut next = || headers.next().unwrap_or_else(|| Err(std::io::ErrorKind::UnexpectedEof.into())).context("reading HTTP headers");
    let status = next()?;
    let mut fields = status.split_whitespace();
    ensure!(fields.next() == Some("HTTP/1.1"), "Invalid MCP HTTP response");
    let code = fields.next().context("Missing HTTP status")?.parse::<u16>()?;
    ensure!(matches!(code, 200 | 202), "HTTP status {code}");
    let mut length = None;
    loop {
        let line = next()?;
        if line.is_empty() {
            break;
        }
        if let Some((name, value)) = line.split_once(':')
            && name.eq_ignore_ascii_case("content-length")
        {
            ensure!(length.is_none(), "Duplicate Content-Length");
            length = Some(value.trim().parse::<u64>().context("Invalid Content-Length")?);
        }
    }
    let length = length.context("Missing Content-Length")?;
    let mut body = String::new();
    let mut limited = reader.take(length);
    limited.read_to_string(&mut body).context("reading MCP response body")?;
    if limited.limit() != 0 {
        return Err(std::io::Error::from(std::io::ErrorKind::UnexpectedEof)).context("incomplete MCP response body");
    }
    if code == 202 {
        return Ok(None);
    }
    Ok(Some(serde_json::from_str(&body).context("invalid MCP JSON response")?))
}

#[cfg(test)]
mod tests {
    use std::path::Path;

    use serde_json::json;

    use super::{CALLER_UNAVAILABLE, deliver, errors_for_agent, mark_payload, read_response, transport_error};

    #[test]
    fn a_complete_response_needs_no_socket_close() {
        let body = r#"{"result":"ă"}"#;
        let wire = format!("HTTP/1.1 200 OK\r\ncontent-length: {}\r\n\r\n{body}trailing bytes", body.len());
        let mut reader = wire.as_bytes();
        assert_eq!(read_response(&mut reader).unwrap(), Some(json!({"result":"ă"})));
        assert_eq!(reader, b"trailing bytes");
        assert_eq!(read_response(&b"HTTP/1.1 202 Accepted\r\nContent-Length: 0\r\n\r\n"[..]).unwrap(), None);
    }

    #[test]
    fn failed_and_truncated_responses_are_errors() {
        for wire in [
            "HTTP/1.1 503 Service Unavailable\r\nContent-Length: 0\r\n\r\n",
            "HTTP/1.1 200 OK\r\n\r\n{}",
            "HTTP/1.1 200 OK\r\nContent-Length: 2\r\n",
            "HTTP/1.1 200 OK\r\nContent-Length: 3\r\n\r\n{}",
            "HTTP/1.1 200 OK\r\nContent-Length: 2\r\n\r\n??",
        ] {
            assert!(read_response(wire.as_bytes()).is_err(), "{wire}");
        }
    }

    #[test]
    fn discovery_recovers_from_a_reset_or_a_reconnecting_host() {
        for method in ["initialize", "tools/list"] {
            let mut attempts = 0;
            let reply = deliver(&json!({"id":1, "method":method}), |discovery| {
                assert!(discovery);
                attempts += 1;
                match attempts {
                    1 => Err(std::io::Error::from(std::io::ErrorKind::ConnectionReset).into()),
                    2 => Ok(Some(json!({"error":{"code":CALLER_UNAVAILABLE}}))),
                    _ => Ok(Some(json!({"result":"ready"}))),
                }
            }).unwrap();
            assert_eq!(reply, Some(json!({"result":"ready"})));
            assert_eq!(attempts, 3);
        }
    }

    #[test]
    fn a_lost_query_response_never_replays_the_query_or_its_batch() {
        let query = json!({"id":1, "method":"tools/call", "params":{"name":"run_query"}});
        let batch = json!([query, {"id":2,"method":"tools/list"}, {"method":"notifications/initialized"}]);
        for request in [&query, &batch] {
            let mut attempts = 0;
            let result = deliver(request, |_| {
                attempts += 1;
                Err(std::io::Error::from(std::io::ErrorKind::ConnectionReset).into())
            });
            assert!(result.is_err());
            assert_eq!(attempts, 1);
        }
        let errors = transport_error(&batch, "reset").unwrap();
        assert_eq!(errors.as_array().unwrap().len(), 2);
        assert_eq!(errors[0]["id"], 1);
        assert_eq!(errors[1]["id"], 2);
    }

    #[test]
    fn the_post_edit_hook_hands_the_agent_the_errors_only() {
        let diagnostic = json!({ "line": 4, "column": 9, "severity": "error", "message": "Cannot find type 'Ordr'", "code": "CS0246" });
        let report = json!({ "errors": 1, "warnings": 0, "files": [{ "path": "/src/A.cs", "diagnostics": [diagnostic] }] });
        let answer = errors_for_agent("/src/A.cs", &report).unwrap();
        assert_eq!(answer["hookSpecificOutput"]["hookEventName"], "PostToolUse");
        let context = answer["hookSpecificOutput"]["additionalContext"].as_str().unwrap();
        assert!(context.ends_with("4:9 Cannot find type 'Ordr' [CS0246]"), "{context}");
        assert!(errors_for_agent("/src/A.cs", &json!({ "errors": 0, "files": [] })).is_none());
    }

    #[test]
    fn requests_say_the_folder_and_thread_they_come_from() {
        let call = json!({ "jsonrpc": "2.0", "id": 1, "method": "tools/call", "params": { "name": "build", "_meta": { "progressToken": 7 } } });
        let list = json!({ "jsonrpc": "2.0", "id": 2, "method": "tools/list" });
        let notification = json!({ "jsonrpc": "2.0", "method": "notifications/initialized" });
        let mut sent = json!([call, list.clone(), notification]);
        mark_payload(&mut sent, Path::new("/src/app"), None);
        assert_eq!(sent[0]["params"]["_meta"], json!({ "progressToken": 7, "code-code/folder": "/src/app" }));
        assert_eq!(sent[1]["params"]["_meta"], json!({ "code-code/folder": "/src/app" }));
        assert_eq!(sent[2], notification);
        let mut from_thread = list;
        mark_payload(&mut from_thread, Path::new("/tmp/mockups"), Some("t1"));
        assert_eq!(from_thread["params"]["_meta"], json!({ "code-code/folder": "/tmp/mockups", "code-code/thread": "t1" }));
    }
}
