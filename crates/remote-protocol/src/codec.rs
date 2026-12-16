//! Messages on the wire as the Debug Adapter Protocol and the Language Server
//! Protocol send them, and code-codes to each other: a `Content-Length`
//! header, a blank line, then that many bytes of JSON. A [`Codec`] reads and
//! writes them on an async byte stream, refusing what is too large before it
//! takes the room for it.

use std::io;

use bytes::{Buf as _, BufMut as _, BytesMut};
use serde_json::Value;
use tokio_util::codec::{Decoder, Encoder};

/// The longest header block read, in bytes.
const MAX_HEADER: usize = 4 * 1024;

/// The largest message read or written, in bytes: room for the agent-chat
/// host's largest frame (256 MiB) as the text of a chat message.
pub const MAX_MESSAGE: usize = 512 * 1024 * 1024;

/// The end of a header block.
const BLANK_LINE: &[u8] = b"\r\n\r\n";

/// Reads and writes framed JSON messages.
#[derive(Debug, Default)]
pub struct Codec {
    /// The length of the message whose header was read, while its body is not in yet.
    body: Option<usize>,
}

impl Decoder for Codec {
    type Item = Value;
    type Error = io::Error;

    fn decode(&mut self, src: &mut BytesMut) -> io::Result<Option<Value>> {
        let length = match self.body {
            Some(length) => length,
            None => {
                let Some(end) = src.windows(BLANK_LINE.len()).position(|window| window == BLANK_LINE) else {
                    if src.len() > MAX_HEADER {
                        return Err(invalid("a message's header is too long"));
                    }
                    return Ok(None);
                };
                if end > MAX_HEADER {
                    return Err(invalid("a message's header is too long"));
                }
                let length = content_length(&src[..end])?;
                if length > MAX_MESSAGE {
                    return Err(invalid(format!("a message of {length} bytes is too large")));
                }
                src.advance(end + BLANK_LINE.len());
                self.body = Some(length);
                length
            }
        };
        if src.len() < length {
            src.reserve(length - src.len());
            return Ok(None);
        }
        self.body = None;
        let body = src.split_to(length);
        Ok(Some(serde_json::from_slice(&body)?))
    }
}

impl Encoder<Value> for Codec {
    type Error = io::Error;

    fn encode(&mut self, message: Value, dst: &mut BytesMut) -> io::Result<()> {
        let body = serde_json::to_vec(&message)?;
        if body.len() > MAX_MESSAGE {
            return Err(invalid(format!("a message of {} bytes is too large to send", body.len())));
        }
        let header = format!("Content-Length: {}\r\n\r\n", body.len());
        dst.reserve(header.len() + body.len());
        dst.put_slice(header.as_bytes());
        dst.put_slice(&body);
        Ok(())
    }
}

/// The `Content-Length` of a header block, other headers ignored.
fn content_length(header: &[u8]) -> io::Result<usize> {
    let header = std::str::from_utf8(header).map_err(|_| invalid("a message's header is not text"))?;
    header
        .split("\r\n")
        .filter_map(|line| line.split_once(':'))
        .find(|(name, _)| name.trim().eq_ignore_ascii_case("Content-Length"))
        .and_then(|(_, value)| value.trim().parse().ok())
        .ok_or_else(|| invalid("a message without Content-Length"))
}

fn invalid(message: impl Into<String>) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, message.into())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn encoded(message: Value) -> BytesMut {
        let mut bytes = BytesMut::new();
        Codec::default().encode(message, &mut bytes).unwrap();
        bytes
    }

    #[test]
    fn a_message_split_anywhere_reads_back_whole() {
        let message = json!({ "Projects": [{ "name": "api", "path": "C:\\work\\api.sln" }] });
        let wire = encoded(message.clone());
        for split in 0..wire.len() {
            let mut codec = Codec::default();
            let mut src = BytesMut::from(&wire[..split]);
            assert_eq!(codec.decode(&mut src).unwrap(), None, "read early at {split}");
            src.extend_from_slice(&wire[split..]);
            assert_eq!(codec.decode(&mut src).unwrap(), Some(message.clone()));
            assert!(src.is_empty());
        }
    }

    #[test]
    fn two_messages_in_one_read_come_one_after_the_other() {
        let mut src = encoded(json!(1));
        src.extend_from_slice(&encoded(json!("two")));
        let mut codec = Codec::default();
        assert_eq!(codec.decode(&mut src).unwrap(), Some(json!(1)));
        assert_eq!(codec.decode(&mut src).unwrap(), Some(json!("two")));
        assert_eq!(codec.decode(&mut src).unwrap(), None);
    }

    #[test]
    fn a_message_too_large_is_refused_before_it_comes() {
        let mut src = BytesMut::from(format!("Content-Length: {}\r\n\r\n{{", MAX_MESSAGE + 1).as_bytes());
        assert!(Codec::default().decode(&mut src).is_err());
    }

    #[test]
    fn a_header_that_never_ends_is_refused() {
        let mut src = BytesMut::from(vec![b'x'; MAX_HEADER + 1].as_slice());
        assert!(Codec::default().decode(&mut src).is_err());
    }

    #[test]
    fn a_header_without_a_length_is_refused() {
        let mut src = BytesMut::from(&b"Content-Type: json\r\n\r\n{}"[..]);
        assert!(Codec::default().decode(&mut src).is_err());
    }

    #[test]
    fn a_body_that_is_not_json_is_refused() {
        let mut src = BytesMut::from(&b"Content-Length: 3\r\n\r\nabc"[..]);
        assert!(Codec::default().decode(&mut src).is_err());
    }
}
