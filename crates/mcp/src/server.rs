//! The HTTP side of the MCP server: one thread accepting connections on localhost,
//! one thread per connection.

use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};

use serde_json::Value;
use super::protocol::{Router, error_response, handle_payload};

/// Listen on localhost in the background. Fails when the port is taken (e.g. by another code-code).
pub fn serve(port: u16, router: Router) -> std::io::Result<()> {
    let listener = TcpListener::bind(("127.0.0.1", port))?;
    std::thread::Builder::new().name("mcp-server".into()).spawn(move || {
        for stream in listener.incoming().flatten() {
            let router = router.clone();
            let _ = std::thread::Builder::new().name("mcp-connection".into()).spawn(move || {
                let _ = handle_connection(stream, &router);
            });
        }
    })?;
    Ok(())
}

/// One HTTP request, as much of it as the server reads.
struct Request {
    /// `POST`, or what the client sent instead.
    method: String,
    /// The path asked for, without its query.
    path: String,
    /// The `Origin` header, when the client sent one.
    origin: Option<String>,
    /// Whether the client asked to close the connection after the answer.
    close: bool,
    /// As many bytes as `Content-Length` says.
    body: Vec<u8>,
}

fn handle_connection(stream: TcpStream, router: &Router) -> std::io::Result<()> {
    let mut reader = BufReader::new(stream.try_clone()?);
    let mut out = stream;
    while let Some(request) = read_request(&mut reader)? {
        let (status, payload) = answer(&request, router);
        write_response(&mut out, status, payload.as_ref())?;
        if request.close {
            return Ok(());
        }
    }
    Ok(())
}

/// The next request of the connection; `None` when the client ended it.
fn read_request(reader: &mut BufReader<TcpStream>) -> std::io::Result<Option<Request>> {
    let mut request_line = String::new();
    if reader.read_line(&mut request_line)? == 0 {
        return Ok(None);
    }
    let mut parts = request_line.split_whitespace();
    let method = parts.next().unwrap_or_default().to_string();
    let path = parts.next().unwrap_or_default().split('?').next().unwrap_or_default().to_string();

    let mut request = Request { method, path, origin: None, close: false, body: Vec::new() };
    let mut length = 0usize;
    loop {
        let mut line = String::new();
        if reader.read_line(&mut line)? == 0 {
            return Ok(None);
        }
        let line = line.trim_end();
        if line.is_empty() {
            break;
        }
        if let Some((name, value)) = line.split_once(':') {
            let value = value.trim();
            match name.trim().to_ascii_lowercase().as_str() {
                "content-length" => length = value.parse().unwrap_or(0),
                "origin" => request.origin = Some(value.to_string()),
                "connection" => request.close = value.eq_ignore_ascii_case("close"),
                _ => {}
            }
        }
    }
    request.body = vec![0; length];
    reader.read_exact(&mut request.body)?;
    Ok(Some(request))
}

/// The status and the JSON that answer `request`.
fn answer(request: &Request, router: &Router) -> (u16, Option<Value>) {
    // Browsers send an Origin; only local pages may talk to us (DNS rebinding protection).
    if request.origin.as_deref().is_some_and(|o| !is_local_origin(o)) {
        (403, None)
    } else if request.path != "/mcp" && request.path != "/" {
        (404, None)
    } else if request.method != "POST" {
        (405, None)
    } else {
        match serde_json::from_slice::<Value>(&request.body) {
            Ok(message) => match handle_payload(message, router) {
                Some(response) => (200, Some(response)),
                None => (202, None),
            },
            Err(_) => (200, Some(error_response(Value::Null, -32700, "Parse error"))),
        }
    }
}

fn is_local_origin(origin: &str) -> bool {
    let host = origin.split("://").nth(1).unwrap_or(origin);
    let host = host.split('/').next().unwrap_or_default();
    let host = host.rsplit_once(':').filter(|(_, port)| port.chars().all(|c| c.is_ascii_digit())).map_or(host, |(name, _)| name);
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
