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
    Update { workspace: WorkspaceId, update: WorkspaceUpdate },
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
pub(crate) fn encode(message: &impl Serialize) -> Value {
    serde_json::to_value(message).unwrap_or(Value::Null)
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

/// The version of this code-code, for people.
pub(crate) fn version() -> String {
    env!("CARGO_PKG_VERSION").to_string()
}

/// The version of these messages, and of what they carry ([`WorkspaceUpdate`], the
/// workspace's `Command` and `Reply`). Raise it whenever any of them changes shape:
/// two code-codes that speak different ones refuse to connect, rather than misread
/// each other. Versions of code-code that speak the same one connect.
pub(crate) const PROTOCOL: u32 = 2;
