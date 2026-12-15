//! The stdio bridge, for MCP clients that launch servers as commands, and the
//! `context` command, for agents' hooks that run commands.

use std::io::{BufRead, Read, Write};
use std::net::TcpStream;
use std::path::Path;

use serde_json::{Value, json};

use super::caller::{CALLER_FOLDER, CALLER_THREAD};
use super::protocol::error_response;
use crate::Tool;

/// `code-code --mcp-stdio [--thread <id>]`: relay newline-delimited JSON-RPC between stdin/stdout and the
/// running code-code, telling it in each request the folder the client works in and, for the agent of a chat's
/// thread, the thread.
pub fn stdio_bridge(port: u16, thread: Option<&str>) -> anyhow::Result<()> {
    let folder = std::env::current_dir()?;
    let stdin = std::io::stdin();
    let mut stdout = std::io::stdout();
    for line in stdin.lock().lines() {
        let line = line?;
        if line.trim().is_empty() {
            continue;
        }
        let reply = match post(port, &from_caller(&line, &folder, thread)) {
            Ok(body) if body.trim().is_empty() => continue,
            Ok(body) => serde_json::from_str::<Value>(&body).map(|v| v.to_string()).unwrap_or(body),
            Err(e) => {
                // Answer requests so the client doesn't hang; notifications need no answer.
                let Ok(message) = serde_json::from_str::<Value>(&line) else {
                    continue;
                };
                let Some(id) = message.get("id").cloned() else {
                    continue;
                };
                error_response(id, -32000, &format!("code-code is not running (nothing on 127.0.0.1:{port}): {e}")).to_string()
            }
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
    let request = json!({
        "jsonrpc": "2.0",
        "id": 1,
        "method": "tools/call",
        "params": { "name": Tool::GetEditorContext.name(), "arguments": arguments },
    });
    let body = post(port, &request.to_string()).map_err(|e| anyhow::anyhow!("code-code is not running (nothing on 127.0.0.1:{port}): {e}"))?;
    let reply: Value = serde_json::from_str(&body)?;
    let text = reply.pointer("/result/content/0/text").and_then(Value::as_str).ok_or_else(|| anyhow::anyhow!("Unexpected answer: {body}"))?;
    anyhow::ensure!(reply.pointer("/result/isError") != Some(&Value::Bool(true)), "{text}");
    println!("{text}");
    Ok(())
}

/// `line` with each request in it saying that it comes from `folder` ([`CALLER_FOLDER`])
/// and, when there is one, from the agent of `thread` ([`CALLER_THREAD`]); as it is when
/// it is not JSON.
fn from_caller(line: &str, folder: &Path, thread: Option<&str>) -> String {
    let Ok(mut payload) = serde_json::from_str::<Value>(line) else {
        return line.to_string();
    };
    match &mut payload {
        Value::Array(messages) => {
            for message in messages {
                mark_caller(message, folder, thread);
            }
        }
        message => mark_caller(message, folder, thread),
    }
    payload.to_string()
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
    use std::path::Path;

    use serde_json::{Value, json};

    use super::from_caller;

    #[test]
    fn requests_say_the_folder_and_thread_they_come_from() {
        let call = json!({ "jsonrpc": "2.0", "id": 1, "method": "tools/call", "params": { "name": "build", "_meta": { "progressToken": 7 } } });
        let list = json!({ "jsonrpc": "2.0", "id": 2, "method": "tools/list" });
        let notification = json!({ "jsonrpc": "2.0", "method": "notifications/initialized" });
        let sent: Value = serde_json::from_str(&from_caller(&json!([call, list.clone(), notification]).to_string(), Path::new("/src/app"), None)).unwrap();
        assert_eq!(sent[0]["params"]["_meta"], json!({ "progressToken": 7, "code-code/folder": "/src/app" }));
        assert_eq!(sent[1]["params"]["_meta"], json!({ "code-code/folder": "/src/app" }));
        assert_eq!(sent[2], notification);
        let from_thread: Value = serde_json::from_str(&from_caller(&list.to_string(), Path::new("/tmp/mockups"), Some("t1"))).unwrap();
        assert_eq!(from_thread["params"]["_meta"], json!({ "code-code/folder": "/tmp/mockups", "code-code/thread": "t1" }));
        assert_eq!(from_caller("not json", Path::new("/src/app"), None), "not json");
    }
}
