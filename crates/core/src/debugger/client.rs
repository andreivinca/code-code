//! A running debug adapter: requests to it, their answers, and the events it
//! reports on its own. Two threads move the messages; the UI thread only awaits.

use std::collections::HashMap;
use std::future::Future;
use std::io::BufReader;
use std::path::Path;
use std::process::{Command, Stdio};
use std::sync::{Arc, Mutex};

use anyhow::{anyhow, bail};
use serde_json::{Value, json};
use smol::channel::{self, Receiver, Sender};

use crate::framing::{read_message, write_message};

/// Something the adapter reported without being asked (`stopped`, `output`, ...).
pub struct DapEvent {
    pub name: String,
    pub body: Value,
}

type Reply = Result<Value, String>;

/// The requests still waiting for their answer. Once the adapter is gone no
/// answer can come, so the list closes and later requests fail at once.
#[derive(Default)]
struct Pending {
    closed: bool,
    waiting: HashMap<i64, Sender<Reply>>,
}

pub struct DapClient {
    next_seq: std::cell::Cell<i64>,
    outgoing: Sender<Value>,
    pending: Arc<Mutex<Pending>>,
    /// The adapter's process id until it has exited.
    pid: Arc<Mutex<Option<u32>>>,
}

impl DapClient {
    /// Start the adapter `program` with `args`, speaking the protocol on its stdin and
    /// stdout. The receiver yields its events and closes when the adapter exits.
    pub fn start(program: &Path, args: &[String]) -> anyhow::Result<(Self, Receiver<DapEvent>)> {
        let mut command = Command::new(program);
        command.args(args).stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::null());
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            command.creation_flags(crate::process::CREATE_NO_WINDOW);
        }
        let mut child = command.spawn().map_err(|e| anyhow!("Could not start {}: {e}", program.display()))?;
        let (Some(mut stdin), Some(stdout)) = (child.stdin.take(), child.stdout.take()) else {
            bail!("The debugger's input and output are not available");
        };
        let pid = Arc::new(Mutex::new(Some(child.id())));

        let (outgoing, to_write) = channel::unbounded::<Value>();
        std::thread::spawn(move || {
            while let Ok(message) = to_write.recv_blocking() {
                if write_message(&mut stdin, &message).is_err() {
                    break;
                }
            }
        });

        let pending = Arc::new(Mutex::new(Pending::default()));
        let (events_tx, events) = channel::unbounded();
        let (reader_pending, reader_pid) = (pending.clone(), pid.clone());
        std::thread::spawn(move || {
            let mut input = BufReader::new(stdout);
            while let Ok(Some(message)) = read_message(&mut input) {
                dispatch(message, &reader_pending, &events_tx);
            }
            {
                let mut pending = reader_pending.lock().unwrap();
                pending.closed = true;
                pending.waiting.clear();
            }
            let _ = child.wait();
            *reader_pid.lock().unwrap() = None;
        });

        Ok((Self { next_seq: std::cell::Cell::new(1), outgoing, pending, pid }, events))
    }

    /// Send a request; the future resolves to the response's body, or to the
    /// adapter's message when it failed.
    pub fn request(&self, command: &str, arguments: Value) -> impl Future<Output = anyhow::Result<Value>> + 'static {
        let seq = self.next_seq.get();
        self.next_seq.set(seq + 1);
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

    /// End the adapter and the program it debugs.
    pub fn kill(&self) {
        if let Some(pid) = self.pid.lock().unwrap().take() {
            crate::process::kill_tree(pid);
        }
    }
}

impl Drop for DapClient {
    fn drop(&mut self) {
        self.kill();
    }
}

/// Hand a response to the request waiting for it, or an event to the receiver.
fn dispatch(message: Value, pending: &Mutex<Pending>, events: &Sender<DapEvent>) {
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
            let _ = events.send_blocking(DapEvent { name, body });
        }
        _ => {}
    }
}
