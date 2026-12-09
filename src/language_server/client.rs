//! A running language server: requests to it and their answers, notifications
//! both ways, and the answers to what it asks of the IDE. Two threads move the
//! messages; the UI thread only awaits.

use std::cell::Cell;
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

/// Something the server reported without being asked (`window/logMessage`, ...).
pub struct Notification {
    pub method: String,
}

type Reply = Result<Value, String>;

/// The requests still waiting for their answer. Once the server is gone no
/// answer can come, so the list closes and later requests fail at once.
#[derive(Default)]
struct Pending {
    closed: bool,
    waiting: HashMap<i64, Sender<Reply>>,
}

pub struct LspClient {
    next_id: Cell<i64>,
    outgoing: Sender<Value>,
    pending: Arc<Mutex<Pending>>,
    /// The server's process id until it has exited.
    pid: Arc<Mutex<Option<u32>>>,
}

impl LspClient {
    /// Start `program` with `args`, speaking the protocol on its stdin and stdout.
    /// The receiver yields its notifications and closes when the server exits.
    pub fn start(program: &Path, args: &[&str]) -> anyhow::Result<(Self, Receiver<Notification>)> {
        let mut command = Command::new(program);
        command.args(args).stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::null());
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            command.creation_flags(crate::process::CREATE_NO_WINDOW);
        }
        let mut child = command.spawn().map_err(|e| anyhow!("Could not start {}: {e}", program.display()))?;
        let (Some(mut stdin), Some(stdout)) = (child.stdin.take(), child.stdout.take()) else {
            bail!("The language server's input and output are not available");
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
        let (notifications_tx, notifications) = channel::unbounded();
        let (reader_pending, reader_pid, answers) = (pending.clone(), pid.clone(), outgoing.clone());
        std::thread::spawn(move || {
            let mut input = BufReader::new(stdout);
            while let Ok(Some(message)) = read_message(&mut input) {
                dispatch(message, &reader_pending, &notifications_tx, &answers);
            }
            {
                let mut pending = reader_pending.lock().unwrap();
                pending.closed = true;
                pending.waiting.clear();
            }
            let _ = child.wait();
            *reader_pid.lock().unwrap() = None;
        });

        Ok((Self { next_id: Cell::new(1), outgoing, pending, pid }, notifications))
    }

    /// Send a request; the future resolves to its result, or to the server's
    /// message when it failed.
    pub fn request(&self, method: &str, params: Value) -> impl Future<Output = anyhow::Result<Value>> + use<> {
        let id = self.next_id.get();
        self.next_id.set(id + 1);
        let (reply_tx, reply) = channel::bounded(1);
        let accepted = {
            let mut pending = self.pending.lock().unwrap();
            if !pending.closed {
                pending.waiting.insert(id, reply_tx);
            }
            !pending.closed
        };
        if accepted {
            let message = json!({ "jsonrpc": "2.0", "id": id, "method": method, "params": params });
            let _ = self.outgoing.try_send(message);
        }
        let method = method.to_string();
        async move {
            if !accepted {
                bail!("The C# language server has exited");
            }
            match reply.recv().await {
                Ok(Ok(result)) => Ok(result),
                Ok(Err(message)) => Err(anyhow!("{message}")),
                Err(_) => Err(anyhow!("The C# language server exited before answering '{method}'")),
            }
        }
    }

    pub fn notify(&self, method: &str, params: Value) {
        let _ = self.outgoing.try_send(json!({ "jsonrpc": "2.0", "method": method, "params": params }));
    }

    /// End the server.
    pub fn kill(&self) {
        if let Some(pid) = self.pid.lock().unwrap().take() {
            crate::process::kill_tree(pid);
        }
    }
}

impl Drop for LspClient {
    fn drop(&mut self) {
        self.kill();
    }
}

/// Hand a response to the request waiting for it, a notification to the
/// receiver, and answer a request of the server's.
fn dispatch(message: Value, pending: &Mutex<Pending>, notifications: &Sender<Notification>, answers: &Sender<Value>) {
    let method = message.get("method").and_then(Value::as_str).map(str::to_string);
    match (message.get("id"), method) {
        (Some(id), Some(method)) => {
            let result = answer(&method, message.get("params").unwrap_or(&Value::Null));
            let _ = answers.try_send(json!({ "jsonrpc": "2.0", "id": id, "result": result }));
        }
        (None, Some(method)) => {
            let _ = notifications.send_blocking(Notification { method });
        }
        (Some(id), None) => {
            let Some(id) = id.as_i64() else { return };
            let Some(reply) = pending.lock().unwrap().waiting.remove(&id) else { return };
            let result = match message.get("error") {
                Some(error) => Err(error["message"].as_str().unwrap_or("The request failed").to_string()),
                None => Ok(message.get("result").cloned().unwrap_or(Value::Null)),
            };
            let _ = reply.try_send(result);
        }
        (None, None) => {}
    }
}

/// The IDE's answer to a request of the server's. It has no settings of its own
/// (the server then uses its defaults) and accepts what the server registers or
/// reports, without acting on it.
fn answer(method: &str, params: &Value) -> Value {
    match method {
        "workspace/configuration" => {
            let items = params["items"].as_array().map_or(0, Vec::len);
            Value::Array(vec![Value::Null; items])
        }
        _ => Value::Null,
    }
}

#[cfg(test)]
mod tests {
    use serde_json::{Value, json};

    use super::answer;

    #[test]
    fn every_setting_asked_for_gets_the_default() {
        let params = json!({ "items": [{ "section": "a" }, { "section": "b" }] });
        assert_eq!(answer("workspace/configuration", &params), json!([null, null]));
        assert_eq!(answer("client/registerCapability", &json!({})), Value::Null);
    }
}
