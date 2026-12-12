//! Messages on the wire as the Debug Adapter Protocol and the Language Server
//! Protocol send them: a `Content-Length` header, a blank line, then that many
//! bytes of JSON.
//!
//! [`Connection`] is what the clients of both protocols share: the two threads
//! that move the messages, and the requests that wait for their answer.

use std::cell::Cell;
use std::collections::HashMap;
use std::future::Future;
use std::io::{self, BufRead, BufReader, Read, Write};
use std::sync::{Arc, Mutex};

use anyhow::{anyhow, bail};
use serde_json::Value;
use smol::channel::{self, Receiver, Sender};

pub fn write_message(out: &mut impl Write, message: &Value) -> io::Result<()> {
    let body = serde_json::to_vec(message)?;
    write!(out, "Content-Length: {}\r\n\r\n", body.len())?;
    out.write_all(&body)?;
    out.flush()
}

/// The next message, or `None` once the stream has ended.
pub fn read_message(input: &mut impl BufRead) -> io::Result<Option<Value>> {
    let mut length = None;
    loop {
        let mut line = String::new();
        if input.read_line(&mut line)? == 0 {
            return Ok(None);
        }
        let line = line.trim_end();
        if line.is_empty() {
            if length.is_some() {
                break;
            }
            continue;
        }
        if let Some((name, value)) = line.split_once(':') && name.trim().eq_ignore_ascii_case("Content-Length") {
            length = value.trim().parse::<usize>().ok();
        }
    }
    let length = length.ok_or_else(|| io::Error::new(io::ErrorKind::InvalidData, "a message without Content-Length"))?;
    let mut body = vec![0; length];
    input.read_exact(&mut body)?;
    Ok(Some(serde_json::from_slice(&body)?))
}

/// The answer to a request: its result, or the other side's message when it failed.
pub type Reply = Result<Value, String>;

/// The requests still waiting for their answer. Once the other side is gone no
/// answer can come, so the list closes and later requests fail at once.
#[derive(Default)]
struct Pending {
    closed: bool,
    waiting: HashMap<i64, Sender<Reply>>,
}

/// The requests of a [`Connection`] that wait for their answer, as the thread
/// that reads the answers holds them.
#[derive(Clone, Default)]
pub struct Requests(Arc<Mutex<Pending>>);

impl Requests {
    /// Hand `reply` to request `id`, when it still waits for its answer.
    pub fn answer(&self, id: i64, reply: Reply) {
        let Some(waiting) = self.0.lock().unwrap().waiting.remove(&id) else {
            return;
        };
        let _ = waiting.try_send(reply);
    }

    /// Where the answer to request `id` will arrive; `None` once the list has closed.
    fn expect(&self, id: i64) -> Option<Receiver<Reply>> {
        let mut pending = self.0.lock().unwrap();
        if pending.closed {
            return None;
        }
        let (reply_tx, reply) = channel::bounded(1);
        pending.waiting.insert(id, reply_tx);
        Some(reply)
    }

    fn close(&self) {
        let mut pending = self.0.lock().unwrap();
        pending.closed = true;
        pending.waiting.clear();
    }
}

/// Start the thread that writes the messages queued for `output`; it ends once
/// every sender is gone, or when `output` stops taking them.
pub fn write_messages(mut output: impl Write + Send + 'static) -> Sender<Value> {
    let (outgoing, to_write) = channel::unbounded::<Value>();
    std::thread::spawn(move || {
        while let Ok(message) = to_write.recv_blocking() {
            if write_message(&mut output, &message).is_err() {
                break;
            }
        }
    });
    outgoing
}

/// Messages both ways with a program that answers requests: a debug adapter, a
/// language server. Two threads move the messages; the UI thread only awaits.
pub struct Connection {
    /// What is at the other end, as errors name it (`debugger`).
    peer: &'static str,
    next_id: Cell<i64>,
    outgoing: Sender<Value>,
    requests: Requests,
}

impl Connection {
    /// Read messages from `input` and send the ones queued in `outgoing` (see
    /// [`write_messages`]). `on_message` gets each message read, on the reading
    /// thread; `closed` runs there once `input` has ended.
    pub fn open(
        peer: &'static str,
        input: impl Read + Send + 'static,
        outgoing: Sender<Value>,
        mut on_message: impl FnMut(Value, &Requests) + Send + 'static,
        closed: impl FnOnce() + Send + 'static,
    ) -> Self {
        let requests = Requests::default();
        let reader_requests = requests.clone();
        std::thread::spawn(move || {
            let mut input = BufReader::new(input);
            while let Ok(Some(message)) = read_message(&mut input) {
                on_message(message, &reader_requests);
            }
            reader_requests.close();
            closed();
        });
        Self { peer, next_id: Cell::new(1), outgoing, requests }
    }

    /// The next number in the sequence that numbers what this side sends.
    pub fn next_id(&self) -> i64 {
        let id = self.next_id.get();
        self.next_id.set(id + 1);
        id
    }

    /// Queue `message` for the other side.
    pub fn send(&self, message: Value) {
        let _ = self.outgoing.try_send(message);
    }

    /// Send `message`, the request `id` that the other side knows as `name`; the
    /// future resolves to its answer, or to the other side's message when it failed.
    pub fn request(&self, id: i64, name: &str, message: Value) -> impl Future<Output = anyhow::Result<Value>> + use<> {
        let reply = self.requests.expect(id);
        if reply.is_some() {
            self.send(message);
        }
        let (peer, name) = (self.peer, name.to_string());
        async move {
            let Some(reply) = reply else {
                bail!("The {peer} has exited");
            };
            match reply.recv().await {
                Ok(Ok(result)) => Ok(result),
                Ok(Err(message)) => Err(anyhow!("{message}")),
                Err(_) => Err(anyhow!("The {peer} exited before answering '{name}'")),
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{read_message, write_message};
    use serde_json::json;

    #[test]
    fn messages_round_trip() {
        let mut wire = Vec::new();
        write_message(&mut wire, &json!({ "seq": 1, "command": "initialize" })).unwrap();
        write_message(&mut wire, &json!({ "seq": 2, "text": "ünïcode" })).unwrap();
        let mut input = wire.as_slice();
        assert_eq!(read_message(&mut input).unwrap(), Some(json!({ "seq": 1, "command": "initialize" })));
        assert_eq!(read_message(&mut input).unwrap(), Some(json!({ "seq": 2, "text": "ünïcode" })));
        assert_eq!(read_message(&mut input).unwrap(), None);
    }

    #[test]
    fn other_headers_are_skipped() {
        let wire = b"Content-Type: application/json\r\nContent-Length: 2\r\n\r\n{}";
        assert_eq!(read_message(&mut wire.as_slice()).unwrap(), Some(json!({})));
    }
}
