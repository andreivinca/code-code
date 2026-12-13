//! What two code-codes say to each other: the machine whose window shows a project
//! (the client) and the machine the project runs on (the server). Messages are JSON
//! framed by a `Content-Length` header, as the debugger and the language server send them.

use std::io::{self, BufRead, Write};
use std::path::PathBuf;

use code_code_core::events::{DocumentId, FrontendId, WorkspaceId};
use code_code_core::framing;
use code_code_core::plugin::remote::{Opening, RemoteProjectInfo};
use code_code_core::workspace::{Command, Reply};
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use smol::channel::Receiver;

use crate::replica::WorkspaceUpdate;
use crate::text::TextDelta;

/// What a client says.
#[derive(Serialize, Deserialize)]
pub(crate) enum ClientMessage {
    /// The first message: which code-code is asking, and the [`PROTOCOL`] it speaks
    /// (`None` from code-codes older than the number).
    Hello {
        version: String,
        #[serde(default)]
        protocol: Option<u32>,
    },
    Request { id: u64, request: Request },
    /// A message for the code-code at the other end of tunnel `tunnel`.
    Tunnel { tunnel: u64, message: Value },
    /// The client is done with tunnel `tunnel`.
    CloseTunnel { tunnel: u64 },
    /// A frame of the agent-chat host's protocol for the host at the other end of chat `chat`.
    Chat { chat: u64, frame: String },
    /// The client is done with chat `chat`.
    CloseChat { chat: u64 },
}

/// What a client asks; each is answered by a [`ServerMessage::Response`] with its id.
#[derive(Serialize, Deserialize)]
pub(crate) enum Request {
    /// Answers [`Response::Projects`]: the projects of the server's list.
    ListProjects,
    /// Answers [`Response::Projects`]: the projects of the server's list; a
    /// [`ServerMessage::Projects`] follows each change of it.
    WatchProjects,
    /// Answers [`Response::Reply`]: close the project at `path` there.
    CloseProject { path: PathBuf },
    /// Answers [`Response::Project`]: the project at `path`, added to the server's list if need be.
    OpenProject { path: PathBuf },
    /// Answers [`Response::Directory`]: what is in the folder at `path`, else in the home folder.
    ListDirectory { path: Option<PathBuf> },
    /// Answers [`Response::Attached`]: show the workspace of `target` from now on
    /// (loading it if need be); [`ServerMessage::Update`]s follow its changes.
    Attach { target: Target },
    Detach { workspace: WorkspaceId },
    /// Answers [`Response::Reply`].
    Command { workspace: WorkspaceId, command: Command },
    /// The client's editor changed a document's text, which was at `base`; answers
    /// [`Response::Reply`], or fails when someone else changed the text since.
    EditDocument { workspace: WorkspaceId, id: DocumentId, base: u64, delta: TextDelta },
    /// Answers [`Response::Tool`]: an MCP tool of the server, run on its projects.
    Tool { name: String, args: Value },
    /// Answers [`Response::Machines`]: the names of the machines added there; a
    /// [`ServerMessage::Machines`] follows each change of them.
    WatchMachines,
    /// Answers [`Response::Tunnel`]: connect to the code-code of `machine`, added
    /// there, saying `hello` first. What it says comes as [`ServerMessage::Tunnelled`],
    /// and [`ClientMessage::Tunnel`] says something to it: the client talks to it
    /// through the server, as the server reaches it.
    OpenTunnel { machine: String, hello: Value },
    /// Answers [`Response::Chat`]: connect to the agent-chat host there, which runs the
    /// agents of its projects, starting it when none runs. Its frames come as
    /// [`ServerMessage::ChatFrame`], and [`ClientMessage::Chat`] sends it one.
    OpenChat,
}

/// A workspace of the server a client shows.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub(crate) enum Target {
    /// The project at this path there.
    Project(PathBuf),
    /// Its Lead: the terminal where the agent leading the work there runs.
    Lead,
}

impl Target {
    /// What it is, for people: the project's path, or the Lead.
    pub(crate) fn describe(&self) -> String {
        match self {
            Target::Project(path) => path.display().to_string(),
            Target::Lead => "the Lead".to_string(),
        }
    }
}

/// What a server says.
#[derive(Serialize, Deserialize)]
pub(crate) enum ServerMessage {
    /// The answer to [`ClientMessage::Hello`]: who the client is to the server.
    Welcome {
        version: String,
        frontend: FrontendId,
        /// The computer the server runs on (`me@workpc`).
        #[serde(default)]
        computer: String,
        /// The [`PROTOCOL`] it speaks; `None` from code-codes older than the number.
        #[serde(default)]
        protocol: Option<u32>,
        /// What its plugins' menu entries that open a project file open.
        #[serde(default)]
        openings: Vec<Opening>,
    },
    Response { id: u64, result: Result<Response, String> },
    /// What changed in an attached workspace.
    Update { workspace: WorkspaceId, update: Box<WorkspaceUpdate> },
    /// Files of an attached workspace's project changed on disk.
    DiskChanged { workspace: WorkspaceId, structure: bool },
    /// The project of an attached workspace was closed there.
    Closed { workspace: WorkspaceId },
    /// The server's list of projects changed, for a client that watches it.
    Projects(Vec<RemoteProjectInfo>),
    /// An app started there asks for this page to be opened.
    OpenUrl(String),
    /// A program in a terminal there put this text on the clipboard.
    CopyToClipboard(String),
    /// Something failed in an attached workspace, for the user to see.
    Error { workspace: WorkspaceId, title: String, message: String },
    /// The machines added there changed, for a client that watches them.
    Machines(Vec<String>),
    /// What the code-code at the other end of tunnel `tunnel` said.
    Tunnelled { tunnel: u64, message: Value },
    /// Tunnel `tunnel` closed: its connection ended, for `reason`. `program_missing`
    /// says it ended because that machine has no code-code where it was looked for.
    TunnelEnded { tunnel: u64, reason: String, program_missing: bool },
    /// A frame the agent-chat host at the other end of chat `chat` said.
    ChatFrame { chat: u64, frame: String },
    /// Chat `chat` closed: the host's connection ended.
    ChatEnded { chat: u64 },
}

#[derive(Serialize, Deserialize)]
pub(crate) enum Response {
    Projects(Vec<RemoteProjectInfo>),
    Project(RemoteProjectInfo),
    Directory(Listing),
    Attached { workspace: WorkspaceId },
    Reply(Reply),
    Tool(Value),
    Machines(Vec<String>),
    Tunnel { tunnel: u64 },
    Chat { chat: u64 },
}

/// What is in a folder of the server's machine.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub(crate) struct Listing {
    pub path: PathBuf,
    /// The folder holding it; `None` at the root.
    pub parent: Option<PathBuf>,
    /// Its folders, then the files that open as projects, each by name.
    pub entries: Vec<Entry>,
}

/// A folder, or a file that opens as a project.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub(crate) struct Entry {
    pub name: String,
    pub path: PathBuf,
    pub folder: bool,
    /// The kind of project it opens as, when a project plugin claims it.
    pub kind: Option<String>,
}

/// `message` as it goes on the wire; framing and writing it can happen on another thread.
/// Fails when the message holds what the wire has no way to say: a path that is not Unicode.
pub(crate) fn encode(message: &impl Serialize) -> serde_json::Result<Value> {
    serde_json::to_value(message)
}

/// `message` as it goes on the wire, for the messages that hold only text, numbers and
/// what was on the wire already: those always encode.
fn plain(message: &impl Serialize) -> Value {
    serde_json::json!(message)
}

/// The id of the request `message` makes, when it makes one, read without the rest
/// of it: a request this code-code cannot read still gets its answer.
pub(crate) fn request_id(message: &Value) -> Option<u64> {
    message.get("Request")?.get("id")?.as_u64()
}

/// A message read off the wire, on the engine's thread.
pub(crate) fn decode<T: DeserializeOwned>(message: Value) -> io::Result<T> {
    Ok(serde_json::from_value(message)?)
}

pub(crate) fn write(out: &mut impl Write, message: &Value) -> io::Result<()> {
    framing::write_message(out, message)
}

/// The next message, or `None` once the stream has ended.
pub(crate) fn read(input: &mut impl BufRead) -> io::Result<Option<Value>> {
    framing::read_message(input)
}

/// Write each message that comes from `outgoing` to `out`, until every sender is gone
/// or `out` stops taking them.
pub(crate) fn write_all(out: &mut impl Write, outgoing: &Receiver<Value>) {
    while let Ok(message) = outgoing.recv_blocking() {
        if write(out, &message).is_err() {
            break;
        }
    }
}

/// The first message a client says, as it goes on the wire: this code-code, and the
/// [`PROTOCOL`] it speaks.
pub(crate) fn hello() -> Value {
    plain(&ClientMessage::Hello { version: version(), protocol: Some(PROTOCOL) })
}

/// [`ClientMessage::Tunnel`], as it goes on the wire.
pub(crate) fn tunnel(tunnel: u64, message: Value) -> Value {
    plain(&ClientMessage::Tunnel { tunnel, message })
}

/// [`ClientMessage::CloseTunnel`], as it goes on the wire.
pub(crate) fn close_tunnel(tunnel: u64) -> Value {
    plain(&ClientMessage::CloseTunnel { tunnel })
}

/// [`ServerMessage::Tunnelled`], as it goes on the wire.
pub(crate) fn tunnelled(tunnel: u64, message: Value) -> Value {
    plain(&ServerMessage::Tunnelled { tunnel, message })
}

/// [`ServerMessage::TunnelEnded`], as it goes on the wire.
pub(crate) fn tunnel_ended(tunnel: u64, reason: String, program_missing: bool) -> Value {
    plain(&ServerMessage::TunnelEnded { tunnel, reason, program_missing })
}

/// [`ClientMessage::Chat`], as it goes on the wire.
pub(crate) fn chat(chat: u64, frame: String) -> Value {
    plain(&ClientMessage::Chat { chat, frame })
}

/// [`ClientMessage::CloseChat`], as it goes on the wire.
pub(crate) fn close_chat(chat: u64) -> Value {
    plain(&ClientMessage::CloseChat { chat })
}

/// [`ServerMessage::ChatFrame`], as it goes on the wire.
pub(crate) fn chat_frame(chat: u64, frame: String) -> Value {
    plain(&ServerMessage::ChatFrame { chat, frame })
}

/// [`ServerMessage::ChatEnded`], as it goes on the wire.
pub(crate) fn chat_ended(chat: u64) -> Value {
    plain(&ServerMessage::ChatEnded { chat })
}

/// The version of this code-code, for people.
pub(crate) fn version() -> String {
    env!("CARGO_PKG_VERSION").to_string()
}

/// The version of these messages, and of what they carry ([`WorkspaceUpdate`], the
/// workspace's `Command` and `Reply`). Raise it whenever any of them changes shape:
/// two code-codes that speak different ones refuse to connect, rather than misread
/// each other. Versions of code-code that speak the same one connect.
pub(crate) const PROTOCOL: u32 = 4;

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::{ClientMessage, Request, ServerMessage, chat, chat_frame, decode, encode, hello, request_id};

    #[test]
    fn a_request_keeps_its_id_when_the_rest_cannot_be_read() {
        let known = encode(&ClientMessage::Request { id: 7, request: Request::ListProjects }).unwrap();
        assert_eq!(request_id(&known), Some(7));
        let newer = json!({ "Request": { "id": 8, "request": { "NotKnownYet": { "path": "/" } } } });
        assert!(decode::<ClientMessage>(newer.clone()).is_err());
        assert_eq!(request_id(&newer), Some(8));
        assert_eq!(request_id(&hello()), None);
    }

    #[test]
    fn a_chats_frames_travel_as_they_were_said() {
        let frame = r#"{"type":"hello","text":"two\nlines"}"#.to_string();
        let Ok(ClientMessage::Chat { chat: 3, frame: said }) = decode(chat(3, frame.clone())) else {
            panic!("a client's chat frame did not read back");
        };
        assert_eq!(said, frame);
        let Ok(ServerMessage::ChatFrame { chat: 3, frame: heard }) = decode(chat_frame(3, frame.clone())) else {
            panic!("a host's chat frame did not read back");
        };
        assert_eq!(heard, frame);
        assert_eq!(request_id(&encode(&ClientMessage::Request { id: 9, request: Request::OpenChat }).unwrap()), Some(9));
    }

    #[cfg(unix)]
    #[test]
    fn a_path_that_is_not_unicode_cannot_be_sent() {
        use std::ffi::OsStr;
        use std::os::unix::ffi::OsStrExt;
        use std::path::PathBuf;

        let path = PathBuf::from(OsStr::from_bytes(b"/tmp/\xff"));
        assert!(encode(&ClientMessage::Request { id: 1, request: Request::CloseProject { path } }).is_err());
    }
}
