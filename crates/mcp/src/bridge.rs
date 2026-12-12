//! The stdio bridge, for MCP clients that launch servers as commands, and the
//! `context` command, for agents' hooks that run commands.

use std::io::{BufRead, Read, Write};
use std::net::TcpStream;

use serde_json::{Value, json};

use super::protocol::error_response;
use crate::Tool;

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
