//! The messages as they go on the wire: JSON, framed by a `Content-Length` header.

use std::io::{self, BufRead, Write};

use code_code_core::framing;
use serde::Serialize;
use serde::de::DeserializeOwned;
use serde_json::Value;
use smol::channel::Receiver;

/// `message` as it goes on the wire; framing and writing it can happen on another thread.
/// Fails when the message holds what the wire has no way to say: a path that is not Unicode.
pub fn encode(message: &impl Serialize) -> serde_json::Result<Value> {
    serde_json::to_value(message)
}

/// `message` as it goes on the wire, for the messages that hold only text, numbers and
/// what was on the wire already: those always encode.
pub(crate) fn plain(message: &impl Serialize) -> Value {
    serde_json::json!(message)
}

/// The id of the request `message` makes, when it makes one, read without the rest
/// of it: a request this code-code cannot read still gets its answer.
pub fn request_id(message: &Value) -> Option<u64> {
    message.get("Request")?.get("id")?.as_u64()
}

/// The id of the request `message` answers, when it is an answer, read without the
/// rest of it: an answer this code-code cannot read still fails its request.
pub fn response_id(message: &Value) -> Option<u64> {
    message.get("Response")?.get("id")?.as_u64()
}

/// A message read off the wire, on the engine's thread.
pub fn decode<T: DeserializeOwned>(message: Value) -> io::Result<T> {
    Ok(serde_json::from_value(message)?)
}

pub fn write(out: &mut impl Write, message: &Value) -> io::Result<()> {
    framing::write_message(out, message)
}

/// The next message, or `None` once the stream has ended.
pub fn read(input: &mut impl BufRead) -> io::Result<Option<Value>> {
    framing::read_message(input)
}

/// Write each message that comes from `outgoing` to `out`, until every sender is gone
/// or `out` stops taking them.
pub fn write_all(out: &mut impl Write, outgoing: &Receiver<Value>) {
    while let Ok(message) = outgoing.recv_blocking() {
        if write(out, &message).is_err() {
            break;
        }
    }
}
