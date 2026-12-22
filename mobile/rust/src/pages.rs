//! The web pages the phone opens in its browser, which can't reach the
//! machine that keeps them: HTML files and published chat artifacts, read from the
//! machine and served from this device's loopback, each at an address of
//! its own no other app can guess.

use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use agent_chat_ui::windows::AppEnv;
use anyhow::{Context as _, Result};
use gpui_kit::{App, Global};
use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};
use tokio::net::{TcpListener, TcpStream};
use tokio::runtime::Handle;

/// The most of a request read, which asks for a page by its address only.
const MOST_REQUEST: usize = 8 * 1024;

/// The pages served, by the path each is at ("/3f…").
type Served = Arc<Mutex<HashMap<String, String>>>;

/// What serves the pages, on this device's loopback.
pub struct Pages {
    port: u16,
    served: Served,
    /// The path of each page's key, which a newer version of it keeps.
    paths: Mutex<HashMap<String, String>>,
}

impl Pages {
    /// Serve pages on a free port of the loopback, on `runtime`.
    pub fn start(runtime: &Handle) -> Result<Self> {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").context("No port to serve the page on")?;
        listener.set_nonblocking(true)?;
        let port = listener.local_addr()?.port();
        let served = Served::default();
        let listener = {
            let _entered = runtime.enter();
            TcpListener::from_std(listener)?
        };
        runtime.spawn(listen(listener, served.clone()));
        Ok(Self { port, served, paths: Mutex::default() })
    }

    /// Serve `html` at the address of `key`, in place of what was there;
    /// where the browser opens it.
    pub fn serve(&self, key: &str, html: String) -> String {
        let path = self.paths.lock().expect("the paths are held by no panicked thread").entry(key.to_owned()).or_insert_with(|| path_of(key)).clone();
        self.served.lock().expect("the pages are held by no panicked thread").insert(path.clone(), html);
        format!("http://127.0.0.1:{}{path}", self.port)
    }
}

impl Global for Pages {}

/// Serve `html` as the page of `key`, from the pages started the first time;
/// where the browser opens it.
pub fn serve(key: &str, html: String, cx: &mut App) -> Result<String> {
    if !cx.has_global::<Pages>() {
        let pages = Pages::start(&cx.global::<AppEnv>().runtime)?;
        cx.set_global(pages);
    }
    Ok(cx.global::<Pages>().serve(key, html))
}

/// A new address for a page: its key's, hard to guess.
fn path_of(key: &str) -> String {
    let mut bytes = [0u8; 16];
    getrandom::fill(&mut bytes).expect("the system gives no randomness");
    let secret: String = bytes.iter().map(|byte| format!("{byte:02x}")).collect();
    let named: String = key.chars().map(|c| if c.is_ascii_alphanumeric() {
        c
    } else {
        '-'
    }).collect();
    format!("/{secret}/{named}")
}

/// Answer each request `listener` takes with the page it asks for.
async fn listen(listener: TcpListener, served: Served) {
    while let Ok((stream, _)) = listener.accept().await {
        tokio::spawn(answer(stream, served.clone()));
    }
}

/// Answer the request on `stream` with the page at its path, or with Not Found.
async fn answer(mut stream: TcpStream, served: Served) {
    let mut request = Vec::new();
    let mut chunk = [0u8; 1024];
    while !request.windows(4).any(|end| end == b"\r\n\r\n") && request.len() < MOST_REQUEST {
        match stream.read(&mut chunk).await {
            Ok(0) | Err(_) => {
                break;
            }
            Ok(read) => request.extend_from_slice(&chunk[..read]),
        }
    }
    let page = requested(&request).and_then(|path| served.lock().ok()?.get(path).cloned());
    let response = match page {
        Some(html) => format!("HTTP/1.1 200 OK\r\nContent-Type: text/html; charset=utf-8\r\nContent-Length: {}\r\nCache-Control: no-store\r\nConnection: close\r\n\r\n{html}", html.len()),
        None => "HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n".to_owned(),
    };
    let _ = stream.write_all(response.as_bytes()).await;
    let _ = stream.shutdown().await;
}

/// The path a GET `request` asks for.
fn requested(request: &[u8]) -> Option<&str> {
    let line = std::str::from_utf8(request).ok()?.lines().next()?;
    let mut parts = line.split(' ');
    match (parts.next(), parts.next()) {
        (Some("GET"), Some(path)) => Some(path),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_page_is_served_at_its_address_and_nothing_else_is() {
        let runtime = tokio::runtime::Runtime::new().unwrap();
        let pages = Pages::start(runtime.handle()).unwrap();
        let url = pages.serve("thread/report", "<p>hi</p>".to_owned());
        let get = |path: &str| {
            let path = path.to_owned();
            runtime.block_on(async move {
                let mut stream = TcpStream::connect(("127.0.0.1", pages_port(&path))).await.unwrap();
                stream.write_all(format!("GET {} HTTP/1.1\r\nHost: x\r\n\r\n", address_path(&path)).as_bytes()).await.unwrap();
                let mut response = String::new();
                stream.read_to_string(&mut response).await.unwrap();
                response
            })
        };
        let served = get(&url);
        assert!(served.starts_with("HTTP/1.1 200"), "{served}");
        assert!(served.ends_with("<p>hi</p>"), "{served}");
        assert_eq!(pages.serve("thread/report", "<p>again</p>".to_owned()), url, "a newer version moved");
        assert!(get(&url).ends_with("<p>again</p>"));
        let port = pages_port(&url);
        assert!(get(&format!("http://127.0.0.1:{port}/guessed")).starts_with("HTTP/1.1 404"));
    }

    /// The port of `url`.
    fn pages_port(url: &str) -> u16 {
        url.trim_start_matches("http://127.0.0.1:").split('/').next().unwrap().parse().unwrap()
    }

    /// The path of `url`.
    fn address_path(url: &str) -> String {
        let rest = url.trim_start_matches("http://127.0.0.1:");
        rest[rest.find('/').unwrap()..].to_owned()
    }
}
