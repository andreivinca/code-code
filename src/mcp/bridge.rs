//! The stdio bridge, for MCP clients that launch servers as commands.

use std::io::{BufRead, Read, Write};
use std::net::TcpStream;

use serde_json::Value;

use super::protocol::error_response;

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
