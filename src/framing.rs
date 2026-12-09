//! Messages on the wire as the Debug Adapter Protocol and the Language Server
//! Protocol send them: a `Content-Length` header, a blank line, then that many
//! bytes of JSON.

use std::io::{self, BufRead, Write};

use serde_json::Value;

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
        if let Some((name, value)) = line.split_once(':') {
            if name.trim().eq_ignore_ascii_case("Content-Length") {
                length = value.trim().parse::<usize>().ok();
            }
        }
    }
    let length = length.ok_or_else(|| io::Error::new(io::ErrorKind::InvalidData, "a message without Content-Length"))?;
    let mut body = vec![0; length];
    input.read_exact(&mut body)?;
    Ok(Some(serde_json::from_slice(&body)?))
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
