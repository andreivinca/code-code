//! A session with a debug adapter: requests to it, their answers, and what it
//! reports or asks on its own. Two threads move the messages; the UI thread only awaits.

use std::collections::HashMap;
use std::future::Future;
use std::io::{BufReader, Read, Write};
use std::net::{Shutdown, TcpStream};
use std::path::Path;
use std::process::{Command, Stdio};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use anyhow::{anyhow, bail};
use serde_json::{Value, json};
use smol::channel::{self, Receiver, Sender};

use crate::framing::{read_message, write_message};

/// Something the adapter sent without being asked.
pub enum DapMessage {
    /// What it reports (`stopped`, `output`, ...).
    Event { name: String, body: Value },
    /// What it asks of code-code (`startDebugging`); [`DapClient::respond`] answers it.
    Request { seq: i64, command: String, arguments: Value },
}

type Reply = Result<Value, String>;

/// The requests still waiting for their answer. Once the adapter is gone no
/// answer can come, so the list closes and later requests fail at once.
#[derive(Default)]
struct Pending {
    closed: bool,
    waiting: HashMap<i64, Sender<Reply>>,
}

/// What ends the session.
enum Link {
    /// The adapter's process, by its id until it has exited.
    Process(Arc<Mutex<Option<u32>>>),
    /// The connection to an adapter that serves several sessions.
    Connection(TcpStream),
}

pub struct DapClient {
    next_seq: std::cell::Cell<i64>,
    outgoing: Sender<Value>,
    pending: Arc<Mutex<Pending>>,
    link: Link,
}

impl DapClient {
    /// Start the adapter `program` with `args`, speaking the protocol on its stdin and
    /// stdout. The receiver yields what it sends unasked and closes when it exits.
    pub fn start(program: &Path, args: &[String]) -> anyhow::Result<(Self, Receiver<DapMessage>)> {
        let mut command = Command::new(program);
        command.args(args).stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::null());
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            command.creation_flags(crate::process::CREATE_NO_WINDOW);
        }
        let mut child = command.spawn().map_err(|e| anyhow!("Could not start {}: {e}", program.display()))?;
        let (Some(stdin), Some(stdout)) = (child.stdin.take(), child.stdout.take()) else {
            bail!("The debugger's input and output are not available");
        };
        let pid = Arc::new(Mutex::new(Some(child.id())));
        let exited = pid.clone();
        let (client, messages) = Self::over(stdout, stdin, Link::Process(pid), move || {
            let _ = child.wait();
            *exited.lock().unwrap() = None;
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
        mut output: impl Write + Send + 'static,
        link: Link,
        closed: impl FnOnce() + Send + 'static,
    ) -> (Self, Receiver<DapMessage>) {
        let (outgoing, to_write) = channel::unbounded::<Value>();
        std::thread::spawn(move || {
            while let Ok(message) = to_write.recv_blocking() {
                if write_message(&mut output, &message).is_err() {
                    break;
                }
            }
        });

        let pending = Arc::new(Mutex::new(Pending::default()));
        let (messages_tx, messages) = channel::unbounded();
        let reader_pending = pending.clone();
        std::thread::spawn(move || {
            let mut input = BufReader::new(input);
            while let Ok(Some(message)) = read_message(&mut input) {
                dispatch(message, &reader_pending, &messages_tx);
            }
            {
                let mut pending = reader_pending.lock().unwrap();
                pending.closed = true;
                pending.waiting.clear();
            }
            closed();
        });

        (Self { next_seq: std::cell::Cell::new(1), outgoing, pending, link }, messages)
    }

    /// Send a request; the future resolves to the response's body, or to the
    /// adapter's message when it failed.
    pub fn request(&self, command: &str, arguments: Value) -> impl Future<Output = anyhow::Result<Value>> + 'static {
        let seq = self.next_seq();
        let (reply_tx, reply) = channel::bounded(1);
        let accepted = {
            let mut pending = self.pending.lock().unwrap();
            if !pending.closed {
                pending.waiting.insert(seq, reply_tx);
            }
            !pending.closed
        };
        if accepted {
            let message = json!({ "seq": seq, "type": "request", "command": command, "arguments": arguments });
            let _ = self.outgoing.try_send(message);
        }
        let command = command.to_string();
        async move {
            if !accepted {
                bail!("The debugger has exited");
            }
            match reply.recv().await {
                Ok(Ok(body)) => Ok(body),
                Ok(Err(message)) => Err(anyhow!("{message}")),
                Err(_) => Err(anyhow!("The debugger exited before answering '{command}'")),
            }
        }
    }

    /// Answer the adapter's request `request_seq`: with a body, or with why not.
    pub fn respond(&self, request_seq: i64, command: &str, result: Result<Value, String>) {
        let seq = self.next_seq();
        let mut message = json!({ "seq": seq, "type": "response", "request_seq": request_seq, "command": command, "success": result.is_ok() });
        match result {
            Ok(body) => message["body"] = body,
            Err(error) => message["message"] = Value::String(error),
        }
        let _ = self.outgoing.try_send(message);
    }

    fn next_seq(&self) -> i64 {
        let seq = self.next_seq.get();
        self.next_seq.set(seq + 1);
        seq
    }

    /// End the session: the adapter and the program it debugs, or the connection to
    /// an adapter that serves several sessions.
    pub fn kill(&self) {
        match &self.link {
            Link::Process(pid) => {
                if let Some(pid) = pid.lock().unwrap().take() {
                    crate::process::kill_tree(pid);
                }
            }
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
fn dispatch(message: Value, pending: &Mutex<Pending>, messages: &Sender<DapMessage>) {
    match message["type"].as_str() {
        Some("response") => {
            let Some(seq) = message["request_seq"].as_i64() else { return };
            let Some(reply) = pending.lock().unwrap().waiting.remove(&seq) else { return };
            let result = if message["success"].as_bool() == Some(true) {
                Ok(message.get("body").cloned().unwrap_or(Value::Null))
            } else {
                let command = message["command"].as_str().unwrap_or("request");
                Err(message["message"].as_str().map(str::to_string).unwrap_or_else(|| format!("'{command}' failed")))
            };
            let _ = reply.try_send(result);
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
