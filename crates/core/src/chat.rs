//! The chat with coding agents: `agent-chat-host` (from agent-chat, taken from
//! Agentloft) runs the agents on the machine a project is on, and a frontend shows
//! their threads as its client. What the two say travels as the host's frames, each
//! one JSON text, on a [`ChatLink`]: to this machine's host through its bridge
//! ([`open_here`]), to another machine's through the remote plugin's connection
//! ([`RemoteMachine::open_chat`](crate::plugin::remote::RemoteMachine::open_chat)).

use std::io::{self, BufReader, BufWriter, Read, Write};
use std::path::PathBuf;
use std::process::{Child, ChildStdin, ChildStdout, Stdio};

use anyhow::Context as _;
use smol::channel::{Receiver, Sender, unbounded};

use crate::paths::{find_program, program_name};
use crate::process::windowless;

/// The program that runs the agents, shipped beside code-code.
pub const HOST_PROGRAM: &str = "agent-chat-host";

/// The largest frame read off the host's bridge, as the host's own clients take them.
const MAX_FRAME: usize = 256 * 1024 * 1024;

/// A connection to the agent-chat host of a machine: its frames both ways, each one
/// JSON text. It ends when every sender of `send` is gone, or when the host's side
/// ends, which closes `receive`.
pub struct ChatLink {
    /// Where what goes to the host goes.
    pub send: Sender<String>,
    /// What the host says, until the connection ends.
    pub receive: Receiver<String>,
}

impl ChatLink {
    /// Both ends of a link: the link, and the other end, which says what the link
    /// receives and hears what it sends.
    pub fn pair() -> (ChatLink, ChatLink) {
        let (to_host, from_client) = unbounded();
        let (to_client, from_host) = unbounded();
        (ChatLink { send: to_host, receive: from_host }, ChatLink { send: to_client, receive: from_client })
    }
}

/// A connection to this machine's host through `agent-chat-host bridge`, which starts
/// the host when none runs.
pub fn open_here() -> anyhow::Result<ChatLink> {
    let program = host_program().with_context(|| format!("{HOST_PROGRAM} is neither beside code-code nor on the PATH"))?;
    let mut child = windowless(&program)
        .arg("bridge")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .with_context(|| format!("Could not start {}", program.display()))?;
    let (Some(stdin), Some(stdout)) = (child.stdin.take(), child.stdout.take()) else {
        anyhow::bail!("Could not talk to {HOST_PROGRAM}");
    };
    let (link, bridge) = ChatLink::pair();
    let ChatLink { send: to_client, receive: from_client } = bridge;
    std::thread::spawn(move || read_frames(stdout, &to_client));
    std::thread::spawn(move || write_frames(stdin, &from_client, child));
    Ok(link)
}

/// Where `agent-chat-host` is: beside the running code-code, else on the `PATH`.
fn host_program() -> Option<PathBuf> {
    let beside = std::env::current_exe().ok().and_then(|exe| Some(exe.parent()?.join(program_name(HOST_PROGRAM))));
    beside.filter(|path| path.is_file()).or_else(|| find_program(HOST_PROGRAM))
}

/// Hand each frame the bridge says to `to`, until it ends or nobody listens.
fn read_frames(stdout: ChildStdout, to: &Sender<String>) {
    let mut input = BufReader::new(stdout);
    while let Ok(Some(frame)) = read_frame(&mut input) {
        if to.send_blocking(frame).is_err() {
            break;
        }
    }
}

/// Write each frame from `from` to the bridge until every sender is gone or the
/// bridge stops taking them; then close its input, which ends it, and wait for it.
fn write_frames(stdin: ChildStdin, from: &Receiver<String>, mut child: Child) {
    let mut out = BufWriter::new(stdin);
    while let Ok(frame) = from.recv_blocking() {
        if write_frame(&mut out, &frame).is_err() {
            break;
        }
    }
    drop(out);
    let _ = child.wait();
}

/// The next frame: its length as four bytes, big-endian, then its text. `None` once
/// the stream has ended.
pub fn read_frame(input: &mut impl Read) -> io::Result<Option<String>> {
    let mut length = [0; 4];
    match input.read_exact(&mut length) {
        Ok(()) => {}
        Err(error) if error.kind() == io::ErrorKind::UnexpectedEof => return Ok(None),
        Err(error) => return Err(error),
    }
    let length = u32::from_be_bytes(length) as usize;
    if length > MAX_FRAME {
        return Err(io::Error::new(io::ErrorKind::InvalidData, format!("a frame of {length} bytes")));
    }
    let mut frame = vec![0; length];
    input.read_exact(&mut frame)?;
    String::from_utf8(frame).map(Some).map_err(|error| io::Error::new(io::ErrorKind::InvalidData, error))
}

/// Write `frame` as [`read_frame`] reads it.
pub fn write_frame(out: &mut impl Write, frame: &str) -> io::Result<()> {
    let length = u32::try_from(frame.len()).map_err(|_| io::Error::new(io::ErrorKind::InvalidInput, "a frame too large to send"))?;
    out.write_all(&length.to_be_bytes())?;
    out.write_all(frame.as_bytes())?;
    out.flush()
}

#[cfg(test)]
mod tests {
    use super::{read_frame, write_frame};

    #[test]
    fn a_frame_is_read_as_it_was_written() {
        let mut wire = Vec::new();
        write_frame(&mut wire, r#"{"Hello":1}"#).unwrap();
        write_frame(&mut wire, "").unwrap();
        assert_eq!(&wire[..4], &[0, 0, 0, 11]);
        let mut input = wire.as_slice();
        assert_eq!(read_frame(&mut input).unwrap().as_deref(), Some(r#"{"Hello":1}"#));
        assert_eq!(read_frame(&mut input).unwrap().as_deref(), Some(""));
        assert_eq!(read_frame(&mut input).unwrap(), None);
    }
}
