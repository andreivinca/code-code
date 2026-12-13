//! A running language server: requests to it and their answers, notifications
//! both ways, and the answers to what it asks of the IDE. Two threads move the
//! messages; the UI thread only awaits.

use std::future::Future;
use std::path::Path;
use std::process::Stdio;

use anyhow::{anyhow, bail};
use serde_json::{Value, json};
use smol::channel::{self, Receiver, Sender};

use crate::framing::{self, Connection, Requests};
use crate::process::{self, ProcessTree};

/// Something the server reported without being asked (`window/logMessage`, ...).
pub struct Notification {
    pub method: String,
    pub params: Value,
}

pub struct LspClient {
    connection: Connection,
    /// The server's process id until it has exited.
    server: ProcessTree,
}

impl LspClient {
    /// Start `program` with `args`, speaking the protocol on its stdin and stdout.
    /// The receiver yields its notifications and closes when the server exits.
    pub fn start(program: &Path, args: &[&str]) -> anyhow::Result<(Self, Receiver<Notification>)> {
        let mut command = process::windowless(program);
        command.args(args).stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::null());
        let mut child = command.spawn().map_err(|e| anyhow!("Could not start {}: {e}", program.display()))?;
        let (Some(stdin), Some(stdout)) = (child.stdin.take(), child.stdout.take()) else {
            bail!("The language server's input and output are not available");
        };
        let server = ProcessTree::of(&child);

        let outgoing = framing::write_messages(stdin);
        let (notifications_tx, notifications) = channel::unbounded();
        let (exited, answers) = (server.clone(), outgoing.clone());
        let connection = Connection::open(
            "language server",
            stdout,
            outgoing,
            move |message, requests| dispatch(message, requests, &notifications_tx, &answers),
            move || {
                let _ = child.wait();
                exited.exited();
            },
        );

        Ok((Self { connection, server }, notifications))
    }

    /// Send a request; the future resolves to its result, or to the server's
    /// message when it failed.
    pub fn request(&self, method: &str, params: Value) -> impl Future<Output = anyhow::Result<Value>> + use<> {
        let id = self.connection.next_id();
        let message = json!({ "jsonrpc": "2.0", "id": id, "method": method, "params": params });
        self.connection.request(id, method, message)
    }

    pub fn notify(&self, method: &str, params: Value) {
        self.connection.send(json!({ "jsonrpc": "2.0", "method": method, "params": params }));
    }

    /// End the server.
    pub fn kill(&self) {
        self.server.kill();
    }
}

impl Drop for LspClient {
    fn drop(&mut self) {
        self.kill();
    }
}

/// Hand a response to the request waiting for it, a notification to the
/// receiver, and answer a request of the server's.
fn dispatch(message: Value, requests: &Requests, notifications: &Sender<Notification>, answers: &Sender<Value>) {
    let method = message.get("method").and_then(Value::as_str).map(str::to_string);
    match (message.get("id"), method) {
        (Some(id), Some(method)) => {
            let result = answer(&method, message.get("params").unwrap_or(&Value::Null));
            let _ = answers.try_send(json!({ "jsonrpc": "2.0", "id": id, "result": result }));
        }
        (None, Some(method)) => {
            let params = message.get("params").cloned().unwrap_or(Value::Null);
            let _ = notifications.send_blocking(Notification { method, params });
        }
        (Some(id), None) => {
            let Some(id) = id.as_i64() else {
                return;
            };
            let result = match message.get("error") {
                Some(error) => Err(error["message"].as_str().unwrap_or("The request failed").to_string()),
                None => Ok(message.get("result").cloned().unwrap_or(Value::Null)),
            };
            requests.answer(id, result);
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
