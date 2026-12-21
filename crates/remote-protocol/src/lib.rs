//! What two code-codes say to each other: the machine whose window shows a project
//! (the client) and the machine the project runs on (the server); the phone is a
//! client too. Messages are JSON framed by a `Content-Length` header, as the debugger
//! and the language server send them: [`read`] and [`write()`] take them on blocking
//! streams, a [`codec::Codec`] on async ones. An attached workspace travels as
//! [`WorkspaceUpdate`]s, its texts and screens as their changes ([`text`], [`screen`]).
//! A code-code reaches another one over SSH by its port, read from its [`endpoint`]
//! file, or by running it as the relay ([`RELAY_ARG`]), in the words of that
//! machine's [`shell`].

pub mod codec;
pub mod endpoint;
pub mod files;
pub mod screen;
pub mod shell;
pub mod text;
mod workspace;

pub use workspace::{RowInfos, WorkspaceData, WorkspaceUpdate, shown_screens};

use std::io::{self, BufRead, Write};
use std::path::PathBuf;

use code_code_core::events::{DocumentId, FrontendId, WorkspaceId};
use code_code_core::framing;
use code_code_core::plugin::remote::{Opening, RemoteCloseReview, RemoteProjectInfo, ReviewedClose};
use code_code_core::plugin::icons::KindLook;
use code_code_core::plugin::view::{Form, FormValues};
use code_code_core::plugin::{PreparedThread, ThreadChoices};
use code_code_core::workspace::{Command, Reply};
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use smol::channel::Receiver;

use crate::text::TextDelta;

/// The revision a thread operation must check. Decode older clients' requests so
/// they get an update message without losing their other operations.
pub fn required_revision(expected: Option<u64>) -> anyhow::Result<u64> {
    expected.ok_or_else(|| anyhow::anyhow!("Update the code-code client to send the thread's workspace revision"))
}

/// What a client says.
#[derive(Serialize, Deserialize)]
pub enum ClientMessage {
    /// Stop following this grid without closing its process.
    UnwatchTerminal { watch: u64 },
    UnwatchNavigation { watch: u64 },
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
pub enum Request {
    /// Follow explicit MCP and debugger jumps without attaching an editor.
    WatchNavigation { watch: u64, path: PathBuf, thread: Option<(String, u64)> },
    /// Follow one tab independently of the desktop selection. A thread is
    /// addressed by its id and the revision of its workspace binding.
    WatchTerminal { watch: u64, path: PathBuf, thread: Option<(String, u64)>, tab: String },
    TerminalInput { watch: u64, action: code_code_core::workspace::TerminalAction },
    /// Answers [`Response::Projects`]: the projects of the server's list.
    ListProjects,
    /// Answers [`Response::Projects`]: the projects of the server's list; a
    /// [`ServerMessage::Projects`] follows each change of it.
    WatchProjects,
    /// Answers [`Response::Reply`]: close the project at `path` there, unless anything
    /// is unsaved in its workspaces there; since protocol [`VALIDATED_THREADS`] whatever
    /// `discard` says, as unsaved changes are thrown away only once reviewed
    /// ([`Request::ReviewClose`]).
    CloseProject { path: PathBuf, discard: bool },
    /// Answers [`Response::CloseReview`]: what the project at `path` there has unsaved
    /// in all its workspaces, those of its threads that no client shows too, as the
    /// server keeps it for this connection to close the project by
    /// ([`Request::CloseReviewed`]). Since protocol [`VALIDATED_THREADS`].
    ReviewClose { path: PathBuf },
    /// Answers [`Response::Reply`]: close the project the review `review` of this
    /// connection reviewed, as `how` says, unless it was closed since or anything is
    /// unsaved there that the review did not list. The review is used up either way.
    /// Since protocol [`VALIDATED_THREADS`].
    CloseReviewed { review: u64, how: ReviewedClose },
    /// Answers [`Response::Project`]: the project at `path`, added to the server's list if need be.
    OpenProject { path: PathBuf },
    /// Answers [`Response::Tested`]: try `values` of the creation form of the plugin of
    /// `kind` there (connect to a SQL server from there), saying what was found.
    TestForm { kind: String, values: FormValues },
    /// Answers [`Response::Project`]: make a project of `kind` there from `values` of its
    /// creation form, added to the server's list.
    CreateProject { kind: String, values: FormValues },
    /// Answers [`Response::Form`]: the form that changes the project at `path` there,
    /// made from a form, filled in with what it was made from.
    EditForm { path: PathBuf },
    /// Answers [`Response::Reply`]: change the project at `path` there to `values` of its
    /// edit form. It opens again with them: its workspace, attached, is
    /// [`ServerMessage::Closed`] before the answer.
    EditProject { path: PathBuf, values: FormValues },
    /// Answers [`Response::Directory`]: what is in the folder at `path`, else in the home folder.
    ListDirectory { path: Option<PathBuf> },
    /// Answers [`Response::Attached`]: show the workspace of the project at `path` from
    /// now on (adding and loading it if need be); [`ServerMessage::Update`]s follow its changes.
    Attach { path: PathBuf },
    /// Answers [`Response::Attached`]: show the workspace thread `thread_id` of the chat
    /// of the project at `project_path` works in from now on, as [`Request::Attach`]
    /// shows the project's: the project's own when the thread shares it, else the
    /// thread's, opened if need be. The chat's host there says which; nothing shown
    /// there changes. Since protocol [`THREADS`]; since [`VALIDATED_THREADS`] refused
    /// unless the client supplies `expected_revision` and it still matches.
    AttachThread {
        project_path: PathBuf,
        thread_id: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        expected_revision: Option<u64>,
    },
    /// Stop showing a workspace attached: once for each time it was, after which no
    /// more [`ServerMessage::Update`]s of it come.
    Detach { workspace: WorkspaceId },
    /// Answers [`Response::Reply`].
    Command { workspace: WorkspaceId, command: Command },
    /// The client's editor changed a document's text, which was at `base`; answers
    /// [`Response::Reply`], or fails when someone else changed the text since.
    EditDocument { workspace: WorkspaceId, id: DocumentId, base: u64, delta: TextDelta },
    /// Answers [`Response::Tool`]: an MCP tool of the server, run on its projects.
    Tool { name: String, args: Value },
    /// Answers [`Response::Tool`]: an MCP tool of the server, run on the workspace
    /// thread `thread_id` of the chat of the project at `project_path` works in, as
    /// [`Request::AttachThread`] finds it, as of `expected_revision` likewise. Since
    /// protocol [`THREADS`].
    ThreadTool {
        project_path: PathBuf,
        thread_id: String,
        name: String,
        args: Value,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        expected_revision: Option<u64>,
    },
    /// Answers [`Response::NewThread`]: what a person's new thread of the chat of the
    /// project at `project_path` is made with, as the project's plugin there proposes
    /// it. Since protocol [`THREADS`]; a client of protocol [`VALIDATED_THREADS`] asks
    /// [`Request::ThreadChoices`] instead.
    NewThread { project_path: PathBuf },
    /// Answers [`Response::ThreadChoices`]: the workspaces a new thread of the chat of
    /// the project at `project_path` can work in, as its plugin there offers them now.
    /// Since protocol [`VALIDATED_THREADS`].
    ThreadChoices { project_path: PathBuf },
    /// Answers [`Response::PreparedThread`]: the workspace of a person's new thread of
    /// the chat of the project at `project_path`, of the choice `choice`, checked and
    /// set up there with `values` of its form, which are not kept. Since protocol
    /// [`VALIDATED_THREADS`].
    ConfigureThread { project_path: PathBuf, choice: String, values: FormValues },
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

/// What a server says.
#[derive(Serialize, Deserialize)]
pub enum ServerMessage {
    /// The first delta starts from an empty screen. None ends the watch.
    TerminalFrame { watch: u64, frame: Option<(code_code_core::terminal::TerminalSize, screen::ScreenDelta)> },
    /// The answer to [`ClientMessage::Hello`]: who the client is to the server.
    Welcome {
        version: String,
        frontend: FrontendId,
        /// The computer the server runs on (`me@workpc`).
        #[serde(default)]
        computer: String,
        /// The home folder there, where the Lead's agents work.
        #[serde(default)]
        home: Option<PathBuf>,
        /// The [`PROTOCOL`] it speaks; `None` from code-codes older than the number.
        #[serde(default)]
        protocol: Option<u32>,
        /// What its plugins' menu entries that open a project file open.
        #[serde(default)]
        openings: Vec<Opening>,
        /// The forms its plugins make projects from (a SQL server's), by the kind of project.
        #[serde(default)]
        forms: Vec<(String, Form)>,
        /// How its plugins' projects are drawn, for a client without those plugins.
        #[serde(default)]
        looks: Vec<KindLook>,
    },
    Response { id: u64, result: Result<Response, String> },
    Navigate { watch: u64, path: PathBuf, line: usize, column: usize },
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

#[derive(Debug, Serialize, Deserialize)]
pub enum Response {
    Projects(Vec<RemoteProjectInfo>),
    Project(RemoteProjectInfo),
    /// What trying a form's values found.
    Tested(String),
    Form(Form),
    Directory(Listing),
    /// A workspace attached; for a thread's, since protocol [`VALIDATED_THREADS`], the
    /// revision of where the thread works it was attached at.
    Attached {
        workspace: WorkspaceId,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        revision: Option<u64>,
    },
    Reply(Reply),
    Tool(Value),
    /// The binding a person's new thread is made with and whether it may move to a
    /// worktree of its own, in the words of code-code's chat adapter.
    NewThread(Value),
    ThreadChoices(ThreadChoices),
    PreparedThread(PreparedThread),
    CloseReview(RemoteCloseReview),
    Machines(Vec<String>),
    Tunnel { tunnel: u64 },
    Chat { chat: u64 },
}

/// What is in a folder of the server's machine.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Listing {
    pub path: PathBuf,
    /// The folder holding it; `None` at the root.
    pub parent: Option<PathBuf>,
    /// Its folders, then the files that open as projects, each by name.
    pub entries: Vec<Entry>,
}

/// A folder, or a file that opens as a project.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Entry {
    pub name: String,
    pub path: PathBuf,
    pub folder: bool,
    /// The kind of project it opens as, when a project plugin claims it.
    pub kind: Option<String>,
}

/// `message` as it goes on the wire; framing and writing it can happen on another thread.
/// Fails when the message holds what the wire has no way to say: a path that is not Unicode.
pub fn encode(message: &impl Serialize) -> serde_json::Result<Value> {
    serde_json::to_value(message)
}

/// `message` as it goes on the wire, for the messages that hold only text, numbers and
/// what was on the wire already: those always encode.
fn plain(message: &impl Serialize) -> Value {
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

/// The first message a client says, as it goes on the wire: this code-code, and the
/// [`PROTOCOL`] it speaks.
pub fn hello() -> Value {
    plain(&ClientMessage::Hello { version: version(), protocol: Some(PROTOCOL) })
}

/// [`ClientMessage::Tunnel`], as it goes on the wire.
pub fn tunnel(tunnel: u64, message: Value) -> Value {
    plain(&ClientMessage::Tunnel { tunnel, message })
}

/// [`ClientMessage::CloseTunnel`], as it goes on the wire.
pub fn close_tunnel(tunnel: u64) -> Value {
    plain(&ClientMessage::CloseTunnel { tunnel })
}

/// [`ServerMessage::Tunnelled`], as it goes on the wire.
pub fn tunnelled(tunnel: u64, message: Value) -> Value {
    plain(&ServerMessage::Tunnelled { tunnel, message })
}

/// [`ServerMessage::TunnelEnded`], as it goes on the wire.
pub fn tunnel_ended(tunnel: u64, reason: String, program_missing: bool) -> Value {
    plain(&ServerMessage::TunnelEnded { tunnel, reason, program_missing })
}

/// [`ClientMessage::Chat`], as it goes on the wire.
pub fn chat(chat: u64, frame: String) -> Value {
    plain(&ClientMessage::Chat { chat, frame })
}

/// [`ClientMessage::CloseChat`], as it goes on the wire.
pub fn close_chat(chat: u64) -> Value {
    plain(&ClientMessage::CloseChat { chat })
}

/// [`ServerMessage::ChatFrame`], as it goes on the wire.
pub fn chat_frame(chat: u64, frame: String) -> Value {
    plain(&ServerMessage::ChatFrame { chat, frame })
}

/// [`ServerMessage::ChatEnded`], as it goes on the wire.
pub fn chat_ended(chat: u64) -> Value {
    plain(&ServerMessage::ChatEnded { chat })
}

/// The program SSH runs on another machine, unless told where code-code is there.
pub const DEFAULT_PROGRAM: &str = "code-code";

/// The argument that makes code-code the relay: what SSH runs on another machine
/// ([`DEFAULT_PROGRAM`] with it), which passes the connection on to the code-code
/// running there, starting one when none is.
pub const RELAY_ARG: &str = "--remote-stdio";

/// The version of this code-code, for people.
pub fn version() -> String {
    env!("CARGO_PKG_VERSION").to_string()
}

/// The version of these messages, and of what they carry ([`WorkspaceUpdate`], the
/// workspace's `Command` and `Reply`). Raise it whenever any of them changes shape:
/// two code-codes that speak different ones connect all the same, and the machine
/// shows a warning ([`mismatch`]); what one says that the other doesn't know fails.
/// Version 2 groups the pre-release thread and terminal changes together.
pub const PROTOCOL: u32 = 3;

/// Per-client editor subscriptions and stable document IDs for tab gestures.
pub const PRIVATE_EDITORS: u32 = 3;

/// The first protocol with independent terminal subscriptions.
pub const TERMINAL_WATCH: u32 = 2;

/// The first [`PROTOCOL`] that shows the workspaces of chat threads
/// ([`Request::AttachThread`], [`Request::ThreadTool`], [`Request::NewThread`]).
pub const THREADS: u32 = 2;

/// The first [`PROTOCOL`] whose chat threads' workspaces are found as of where the client
/// last heard the thread works ([`Request::AttachThread`] and [`Request::ThreadTool`]
/// check the revision), that lists the workspaces a new chat thread can work in and sets
/// one up as a person chooses ([`Request::ThreadChoices`], [`Request::ConfigureThread`]),
/// and that closes a project only as reviewed ([`Request::ReviewClose`]).
pub const VALIDATED_THREADS: u32 = 2;

/// Whether a code-code that speaks protocol `theirs` (`None` from code-codes older than
/// the number) shows the workspaces of chat threads.
pub fn shows_threads(theirs: Option<u32>) -> bool {
    theirs.is_some_and(|theirs| theirs >= THREADS)
}

/// Whether a code-code that speaks protocol `theirs` (`None` from code-codes older than
/// the number) speaks [`VALIDATED_THREADS`].
pub fn validates_threads(theirs: Option<u32>) -> bool {
    theirs.is_some_and(|theirs| theirs >= VALIDATED_THREADS)
}

/// The warning to show of a machine whose code-code `version` speaks protocol `theirs`
/// (`None` from code-codes older than the number), unless it speaks this one's.
pub fn mismatch(version: &str, theirs: Option<u32>) -> Option<String> {
    if theirs == Some(PROTOCOL) {
        return None;
    }
    let theirs = theirs.map_or_else(|| "an older protocol".to_owned(), |theirs| format!("protocol {theirs}"));
    Some(format!("code-code {version} there speaks {theirs}, this one speaks {PROTOCOL}: what one says that the other doesn't know fails"))
}

#[cfg(test)]
mod tests {
    use bytes::BytesMut;
    use serde_json::json;
    use tokio_util::codec::{Decoder as _, Encoder as _};

    use super::codec::Codec;
    use super::{ClientMessage, Request, Response, ServerMessage, chat, chat_frame, decode, encode, hello, read, request_id, shows_threads, write};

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

    #[test]
    fn only_a_peer_of_this_protocol_shows_threads_workspaces() {
        assert!(shows_threads(Some(super::PROTOCOL)));
        assert!(super::validates_threads(Some(super::PROTOCOL)));
        assert!(!super::validates_threads(Some(1)));
        assert!(!shows_threads(Some(1)) && !shows_threads(None));
        let attach = encode(&ClientMessage::Request { id: 4, request: Request::AttachThread { project_path: "/src/shop".into(), thread_id: "t1".into(), expected_revision: None } }).unwrap();
        let Ok(ClientMessage::Request { request: Request::AttachThread { project_path, thread_id, .. }, .. }) = decode(attach) else {
            panic!("an attach of a thread's workspace did not read back");
        };
        assert_eq!((project_path.to_str(), thread_id.as_str()), (Some("/src/shop"), "t1"));
    }

    #[test]
    fn an_attach_without_a_revision_decodes_but_needs_an_update_to_run() {
        let asked = json!({ "Request": { "id": 4, "request": { "AttachThread": { "project_path": "/src/shop", "thread_id": "t1" } } } });
        let Ok(ClientMessage::Request { request: Request::AttachThread { expected_revision, .. }, .. }) = decode(asked.clone()) else {
            panic!("an attach without a revision did not read");
        };
        assert!(super::required_revision(expected_revision).unwrap_err().to_string().contains("Update"));
        let unchecked = Request::AttachThread { project_path: "/src/shop".into(), thread_id: "t1".into(), expected_revision: None };
        assert_eq!(encode(&ClientMessage::Request { id: 4, request: unchecked }).unwrap(), asked, "the missing revision stays omitted");

        let answered = json!({ "Response": { "id": 4, "result": { "Ok": { "Attached": { "workspace": 12 } } } } });
        let Ok(ServerMessage::Response { result: Ok(Response::Attached { revision, .. }), .. }) = decode(answered) else {
            panic!("an attached response without a revision did not read");
        };
        assert_eq!(revision, None);
    }

    #[test]
    fn async_frames_are_the_blocking_ones() {
        let message = json!({ "Projects": [{ "name": "naïve", "path": "/a b" }] });
        let mut written = Vec::new();
        write(&mut written, &message).unwrap();
        let mut bytes = BytesMut::from(written.as_slice());
        assert_eq!(Codec::default().decode(&mut bytes).unwrap(), Some(message.clone()));

        let mut bytes = BytesMut::new();
        Codec::default().encode(message.clone(), &mut bytes).unwrap();
        assert_eq!(read(&mut bytes.as_ref()).unwrap(), Some(message));
    }

    #[cfg(unix)]
    #[test]
    fn a_path_that_is_not_unicode_cannot_be_sent() {
        use std::ffi::OsStr;
        use std::os::unix::ffi::OsStrExt;
        use std::path::PathBuf;

        let path = PathBuf::from(OsStr::from_bytes(b"/tmp/\xff"));
        assert!(encode(&ClientMessage::Request { id: 1, request: Request::CloseProject { path, discard: false } }).is_err());
    }
}
