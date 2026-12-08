//! The HTTP side of the MCP server: one thread accepting connections on localhost,
//! one thread per connection.

use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};

use serde_json::Value;
use smol::channel::Sender;

use super::protocol::{ToolCall, error_response, handle_payload};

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

#[cfg(test)]
mod tests {
    use super::is_local_origin;

    #[test]
    fn only_local_origins_are_allowed() {
        assert!(is_local_origin("http://localhost:3000"));
        assert!(is_local_origin("http://127.0.0.1"));
        assert!(!is_local_origin("https://evil.example"));
        assert!(!is_local_origin("http://localhost.evil.example"));
    }
}
