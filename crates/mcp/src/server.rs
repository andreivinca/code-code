//! The HTTP side of the MCP server: one thread accepting connections on localhost,
//! one thread per connection. Besides MCP it serves the artifacts' pages (`pages`).

use std::io::{BufRead, BufReader, Read, Write};
use std::net::{Shutdown, TcpListener, TcpStream};

use serde_json::Value;
use super::pages;
use super::protocol::{Router, error_response, handle_payload};

/// Listen on localhost in the background. Fails when the port is taken (e.g. by another code-code).
pub fn serve(port: u16, router: Router) -> std::io::Result<()> {
    let listener = TcpListener::bind(("127.0.0.1", port))?;
    std::thread::Builder::new().name("mcp-server".into()).spawn(move || {
        for incoming in listener.incoming() {
            let stream = match incoming {
                Ok(stream) => stream,
                Err(error) => {
                    super::transport_failure("accept", &error);
                    std::thread::sleep(std::time::Duration::from_millis(100));
                    continue;
                }
            };
            let router = router.clone();
            if let Err(error) = std::thread::Builder::new().name("mcp-connection".into()).spawn(move || {
                if let Err(error) = handle_connection(stream, &router) {
                    super::transport_failure("serve connection", &error);
                }
            }) {
                super::transport_failure("spawn connection thread", &error);
            }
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
    /// The `Host` header, when the client sent one.
    host: Option<String>,
    /// Whether the client asked to close the connection after the answer.
    close: bool,
    /// As many bytes as `Content-Length` says.
    body: Vec<u8>,
}

fn handle_connection(stream: TcpStream, router: &Router) -> std::io::Result<()> {
    let mut reader = BufReader::new(stream);
    while let Some(request) = read_request(&mut reader)? {
        write_response(reader.get_mut(), &answer(&request, router))?;
        if request.close {
            return reader.get_mut().shutdown(Shutdown::Write);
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

    let mut request = Request { method, path, origin: None, host: None, close: false, body: Vec::new() };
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
                "host" => request.host = Some(value.to_string()),
                "connection" => request.close = value.eq_ignore_ascii_case("close"),
                _ => {}
            }
        }
    }
    request.body = vec![0; length];
    reader.read_exact(&mut request.body)?;
    Ok(Some(request))
}

/// What answers `request`: an artifact's page, or MCP.
fn answer(request: &Request, router: &Router) -> Response {
    if request.method == "GET" && (request.path.starts_with(pages::PAGES) || request.path.starts_with(pages::VERSIONS)) {
        // Only for this machine's own browser, not one a rebound name sends here.
        let Some(host) = request.host.as_deref().filter(|host| is_local_origin(host)) else {
            return Response::empty(403);
        };
        return pages::answer(&request.path, host, router).unwrap_or_else(|| Response::empty(404));
    }
    // Browsers send an Origin; only local pages may talk to us (DNS rebinding protection).
    if request.origin.as_deref().is_some_and(|o| !is_local_origin(o)) {
        Response::empty(403)
    } else if request.path != "/mcp" && request.path != "/" {
        Response::empty(404)
    } else if request.method != "POST" {
        Response::empty(405).header("Allow", "POST".into())
    } else {
        match serde_json::from_slice::<Value>(&request.body) {
            Ok(message) => match handle_payload(message, router) {
                Some(response) => Response::json(response),
                None => Response::empty(202),
            },
            Err(_) => Response::json(error_response(Value::Null, -32700, "Parse error")),
        }
    }
}

/// An HTTP response the server writes.
pub(crate) struct Response {
    status: u16,
    /// Its headers besides `Content-Length`.
    headers: Vec<(&'static str, String)>,
    body: String,
}

impl Response {
    /// `status`, with no body.
    pub(crate) fn empty(status: u16) -> Self {
        Self { status, headers: Vec::new(), body: String::new() }
    }

    /// `200` with `payload`.
    fn json(payload: Value) -> Self {
        Self { status: 200, headers: vec![("Content-Type", "application/json".into())], body: payload.to_string() }
    }

    /// `200` with the page `html`.
    pub(crate) fn html(html: String) -> Self {
        Self { status: 200, headers: vec![("Content-Type", "text/html; charset=utf-8".into())], body: html }
    }

    /// `status` with `text`.
    pub(crate) fn text(status: u16, text: String) -> Self {
        Self { status, headers: vec![("Content-Type", "text/plain; charset=utf-8".into())], body: text }
    }

    /// The response with header `name` too.
    pub(crate) fn header(mut self, name: &'static str, value: String) -> Self {
        self.headers.push((name, value));
        self
    }
}

fn is_local_origin(origin: &str) -> bool {
    let host = origin.split("://").nth(1).unwrap_or(origin);
    let host = host.split('/').next().unwrap_or_default();
    let host = host.rsplit_once(':').filter(|(_, port)| port.chars().all(|c| c.is_ascii_digit())).map_or(host, |(name, _)| name);
    matches!(host, "localhost" | "127.0.0.1" | "[::1]")
}

fn write_response(out: &mut TcpStream, response: &Response) -> std::io::Result<()> {
    let status = response.status;
    let reason = match status {
        200 => "OK",
        202 => "Accepted",
        403 => "Forbidden",
        404 => "Not Found",
        405 => "Method Not Allowed",
        503 => "Service Unavailable",
        _ => "Error",
    };
    let mut head = format!("HTTP/1.1 {status} {reason}\r\nContent-Length: {}\r\n", response.body.len());
    for (name, value) in &response.headers {
        head.push_str(&format!("{name}: {value}\r\n"));
    }
    head.push_str("\r\n");
    out.write_all(head.as_bytes())?;
    out.write_all(response.body.as_bytes())?;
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
