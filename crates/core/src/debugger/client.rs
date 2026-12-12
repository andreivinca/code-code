//! A session with a debug adapter: requests to it, their answers, and what it
//! reports or asks on its own. Two threads move the messages; the UI thread only awaits.

use std::future::Future;
use std::io::{Read, Write};
use std::net::{Shutdown, TcpStream};
use std::path::Path;
use std::process::Stdio;
use std::time::{Duration, Instant};

use anyhow::{anyhow, bail};
use serde_json::{Value, json};
use smol::channel::{self, Receiver, Sender};

use crate::framing::{self, Connection, Requests};
use crate::process::{self, ProcessTree};

/// Something the adapter sent without being asked.
pub enum DapMessage {
    /// What it reports (`stopped`, `output`, ...).
    Event { name: String, body: Value },
    /// What it asks of code-code (`startDebugging`); [`DapClient::respond`] answers it.
    Request { seq: i64, command: String, arguments: Value },
}

/// What ends the session.
enum Link {
    /// The adapter's process, by its id until it has exited.
    Process(ProcessTree),
    /// The connection to an adapter that serves several sessions.
    Connection(TcpStream),
}

pub struct DapClient {
    connection: Connection,
    link: Link,
}

impl DapClient {
    /// Start the adapter `program` with `args`, speaking the protocol on its stdin and
    /// stdout. The receiver yields what it sends unasked and closes when it exits.
    pub fn start(program: &Path, args: &[String]) -> anyhow::Result<(Self, Receiver<DapMessage>)> {
        let mut command = process::windowless(program);
        command.args(args).stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::null());
        let mut child = command.spawn().map_err(|e| anyhow!("Could not start {}: {e}", program.display()))?;
        let (Some(stdin), Some(stdout)) = (child.stdin.take(), child.stdout.take()) else {
            bail!("The debugger's input and output are not available");
        };
        let adapter = ProcessTree::of(&child);
        let exited = adapter.clone();
        let (client, messages) = Self::over(stdout, stdin, Link::Process(adapter), move || {
            let _ = child.wait();
            exited.exited();
        });
        Ok((client, messages))
    }

    /// A session with the adapter that listens on `port` of `127.0.0.1`, retrying for
    /// `patience` while it starts. The receiver closes when the connection does.
    pub fn connect(port: u16, patience: Duration) -> anyhow::Result<(Self, Receiver<DapMessage>)> {
        let deadline = Instant::now() + patience;
        let stream = loop {
            match TcpStream::connect(("127.0.0.1", port)) {
                Ok(stream) => break stream,
                Err(error) if Instant::now() >= deadline => bail!("Could not connect to the debugger on port {port}: {error}"),
                Err(_) => std::thread::sleep(Duration::from_millis(50)),
            }
        };
        let (input, output) = (stream.try_clone()?, stream.try_clone()?);
        Ok(Self::over(input, output, Link::Connection(stream), || {}))
    }

    /// Messages over `input` and `output`; `closed` runs once `input` has ended.
    fn over(
        input: impl Read + Send + 'static,
        output: impl Write + Send + 'static,
        link: Link,
        closed: impl FnOnce() + Send + 'static,
    ) -> (Self, Receiver<DapMessage>) {
        let outgoing = framing::write_messages(output);
        let (messages_tx, messages) = channel::unbounded();
        let connection = Connection::open("debugger", input, outgoing, move |message, requests| dispatch(message, requests, &messages_tx), closed);
        (Self { connection, link }, messages)
    }

    /// Send a request; the future resolves to the response's body, or to the
    /// adapter's message when it failed.
    pub fn request(&self, command: &str, arguments: Value) -> impl Future<Output = anyhow::Result<Value>> + 'static {
        let seq = self.connection.next_id();
        let message = json!({ "seq": seq, "type": "request", "command": command, "arguments": arguments });
        self.connection.request(seq, command, message)
    }

    /// Answer the adapter's request `request_seq`: with a body, or with why not.
    pub fn respond(&self, request_seq: i64, command: &str, result: Result<Value, String>) {
        let seq = self.connection.next_id();
        let mut message = json!({ "seq": seq, "type": "response", "request_seq": request_seq, "command": command, "success": result.is_ok() });
        match result {
            Ok(body) => message["body"] = body,
            Err(error) => message["message"] = Value::String(error),
        }
        self.connection.send(message);
    }

    /// End the session: the adapter and the program it debugs, or the connection to
    /// an adapter that serves several sessions.
    pub fn kill(&self) {
        match &self.link {
            Link::Process(adapter) => adapter.kill(),
            Link::Connection(stream) => {
                let _ = stream.shutdown(Shutdown::Both);
            }
        }
    }
}

impl Drop for DapClient {
    fn drop(&mut self) {
        self.kill();
    }
}

/// Hand a response to the request waiting for it, or an event or request to the receiver.
fn dispatch(message: Value, requests: &Requests, messages: &Sender<DapMessage>) {
    match message["type"].as_str() {
        Some("response") => {
            let Some(seq) = message["request_seq"].as_i64() else {
                return;
            };
            let result = if message["success"].as_bool() == Some(true) {
                Ok(message.get("body").cloned().unwrap_or(Value::Null))
            } else {
                let command = message["command"].as_str().unwrap_or("request");
                Err(message["message"].as_str().map(str::to_string).unwrap_or_else(|| format!("'{command}' failed")))
            };
            requests.answer(seq, result);
        }
        Some("event") => {
            let name = message["event"].as_str().unwrap_or_default().to_string();
            let body = message.get("body").cloned().unwrap_or(Value::Null);
            let _ = messages.send_blocking(DapMessage::Event { name, body });
        }
        Some("request") => {
            let seq = message["seq"].as_i64().unwrap_or_default();
            let command = message["command"].as_str().unwrap_or_default().to_string();
            let arguments = message.get("arguments").cloned().unwrap_or(Value::Null);
            let _ = messages.send_blocking(DapMessage::Request { seq, command, arguments });
        }
        _ => {}
    }
}
