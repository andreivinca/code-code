//! What a client and a server say to each other.

use std::path::PathBuf;

use code_code_core::events::{DocumentId, FrontendId, WorkspaceId};
use code_code_core::ide::ProjectRef;
use code_code_core::plugin::icons::KindLook;
use code_code_core::plugin::remote::{Caller, CallerChange, Callers, Dismissal, MachineChange, MachineLoad, Opening, RemoteCloseReview, RemoteProjectInfo, ReviewedClose, SentTests, TestsHeard};
use code_code_core::plugin::view::{Form, FormValues};
use code_code_core::plugin::{PreparedThread, ThreadChoices};
use code_code_core::sent_files::FileList;
use code_code_core::workspace::{Command, Reply};
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::screen;
use crate::test_files::SentPiece;
use crate::text::TextDelta;
use crate::version::Peer;
#[cfg(doc)]
use crate::version::{MACHINE_LOAD, OWN_UIS, THREADS, TUNNEL_QUESTIONS};
use crate::wire::plain;
use crate::workspace::WorkspaceUpdate;

/// What a client says.
#[derive(Serialize, Deserialize)]
pub enum ClientMessage {
    /// Stop following this grid without closing its process.
    UnwatchTerminal { watch: u64 },
    UnwatchNavigation { watch: u64 },
    /// The first message: which code-code is asking, and from where.
    Hello(Hello),
    Request { id: u64, request: Request },
    /// A message for the code-code at the other end of tunnel `tunnel`.
    Tunnel { tunnel: u64, message: Value },
    /// The client is done with tunnel `tunnel`.
    CloseTunnel { tunnel: u64 },
    /// The user's answer to what tunnel `tunnel` asked last
    /// ([`ServerMessage::TunnelAsks`]); `None` declines it, and all it would ask after.
    AnswerTunnel { tunnel: u64, answer: Option<String> },
    /// A frame of the agent-chat host's protocol for the host at the other end of chat `chat`.
    Chat { chat: u64, frame: String },
    /// The client is done with chat `chat`.
    CloseChat { chat: u64 },
    /// What the client's window answers to call `call` ([`ServerMessage::WindowCall`]), or
    /// why it failed.
    WindowAnswer { call: u64, answer: Result<Value, String> },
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
    /// is unsaved in its workspaces there; since protocol [`THREADS`] whatever
    /// `discard` says, as unsaved changes are thrown away only once reviewed
    /// ([`Request::ReviewClose`]).
    CloseProject { path: PathBuf, discard: bool },
    /// Answers [`Response::CloseReview`]: what the project at `path` there has unsaved
    /// in all its workspaces, those of its threads that no client shows too, as the
    /// server keeps it for this connection to close the project by
    /// ([`Request::CloseReviewed`]). Since protocol [`THREADS`].
    ReviewClose { path: PathBuf },
    /// Answers [`Response::Reply`]: close the project the review `review` of this
    /// connection reviewed, as `how` says, unless it was closed since or anything is
    /// unsaved there that the review did not list. The review is used up either way.
    /// Since protocol [`THREADS`].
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
    /// edit form. It opens again with them: its workspace, and those of its threads
    /// working in a model of their own, attached, are [`ServerMessage::Closed`] before
    /// the answer.
    EditProject { path: PathBuf, values: FormValues },
    /// Answers [`Response::Directory`]: what is in the folder at `path`, else in the home folder.
    ListDirectory { path: Option<PathBuf> },
    /// Answers [`Response::Directory`]: make a folder named `name` in the folder `parent`;
    /// what is in the new one.
    CreateFolder { parent: PathBuf, name: String },
    /// Answers [`Response::Attached`]: show the workspace of the project at `path` from
    /// now on (adding and loading it if need be); [`ServerMessage::Update`]s follow its changes.
    Attach { path: PathBuf },
    /// Answers [`Response::Attached`]: show the workspace thread `thread_id` of the chat
    /// of the project at `project_path` works in from now on, as [`Request::Attach`]
    /// shows the project's: the project's own when the thread shares it, else the
    /// thread's, opened if need be. The chat's host there says which; nothing shown
    /// there changes. Refused unless the thread's workspace is still of
    /// `expected_revision`. Since protocol [`THREADS`].
    AttachThread { project_path: PathBuf, thread_id: String, expected_revision: u64 },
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
    ThreadTool { project_path: PathBuf, thread_id: String, name: String, args: Value, expected_revision: u64 },
    /// Answers [`Response::ThreadChoices`]: the workspaces a new thread of the chat of
    /// the project at `project_path` can work in, as its plugin there offers them now.
    /// Since protocol [`THREADS`].
    ThreadChoices { project_path: PathBuf },
    /// Answers [`Response::PreparedThread`]: the workspace of a person's new thread of
    /// the chat of the project at `project_path`, of the choice `choice`, checked and
    /// set up there with `values` of its form, which are not kept. Since protocol
    /// [`THREADS`].
    ConfigureThread { project_path: PathBuf, choice: String, values: FormValues },
    /// Answers [`Response::Machines`]: the names of the machines added there; a
    /// [`ServerMessage::Machines`] follows each change of them.
    WatchMachines,
    /// Answers [`Response::Tunnel`]: connect to the code-code of `machine`, added
    /// there, saying `hello` first. What it says comes as [`ServerMessage::Tunnelled`],
    /// and [`ClientMessage::Tunnel`] says something to it: the client talks to it
    /// through the server, as the server reaches it. What `ssh` asks there on the way
    /// comes as [`ServerMessage::TunnelAsks`], for a client of protocol
    /// [`TUNNEL_QUESTIONS`]; for an older one it goes unanswered.
    OpenTunnel { machine: String, hello: Value },
    /// Answers [`Response::Chat`]: connect to the agent-chat host there, which runs the
    /// agents of its projects, starting it when none runs. Its frames come as
    /// [`ServerMessage::ChatFrame`], and [`ClientMessage::Chat`] sends it one.
    OpenChat,
    /// Answers [`Response::Reply`]: end the code-code there, with every process of its
    /// projects; refused while anything is unsaved there, unless `discard` says to throw
    /// it away. Since protocol [`OWN_UIS`].
    Stop { discard: bool },
    /// Answers [`Response::Reply`]: the client is a UI of the same machine, whose window has
    /// the tools `tools`. While it is the one used last, the server asks of it what only a
    /// window can do ([`ServerMessage::WindowCall`]). Since protocol [`OWN_UIS`].
    AttachWindow { tools: Vec<String> },
    /// Answers [`Response::Reply`]: the client's window, attached, shows the project at
    /// `path` now, which calls that name no project act on; it is the window used last.
    /// Since protocol [`OWN_UIS`].
    ProjectShown { path: PathBuf },
    /// Answers [`Response::Reply`]: move the project at `path` to index `to` among those of
    /// the server's machine. Since protocol [`OWN_UIS`].
    MoveProject { path: PathBuf, to: usize },
    /// Answers [`Response::Reply`]: change the machines added there. Since protocol [`OWN_UIS`].
    ChangeMachines { change: MachineChange },
    /// Answers [`Response::Reply`]: say how busy the machine is, a [`ServerMessage::Load`]
    /// now and every half a minute from now on; asked again, it measures again at once. Since protocol [`MACHINE_LOAD`].
    WatchLoad,
    /// Answers [`Response::Reply`]: say who connects to the machine, a
    /// [`ServerMessage::Callers`] now and each time that changes. A code-code that does not
    /// know it refuses it.
    WatchCallers,
    /// Answers [`Response::Reply`]: do what `change` says about one that connects to the machine.
    ChangeCallers { change: CallerChange },
    /// Answers [`Response::Reply`]: say whether the machine is a test machine, a
    /// [`ServerMessage::TestMachine`] now and each time that changes. A code-code that does not
    /// know it refuses it.
    WatchTestMachine,
    /// Answers [`Response::Reply`]: make the machine a test machine, or no longer one.
    SetTestMachine { on: bool },
    /// Answers [`Response::MissingFiles`]: take the offer of the files `files` lists, for tests
    /// the client calls `tests` from now on. Refused unless the machine is a test machine.
    OfferTests { tests: u64, files: FileList },
    /// Answers [`Response::Reply`]: keep these parts of the files offered for `tests`, those of
    /// each file in their order.
    SendTestFiles { tests: u64, pieces: Vec<SentPiece> },
    /// Answers [`Response::Reply`]: run `sent` on the files offered for `tests`, all there by now;
    /// [`ServerMessage::TestsHeard`]s say how they go.
    RunTests { tests: u64, sent: SentTests },
    /// Answers [`Response::Reply`]: the client is done with `tests`, which stop if they run.
    EndTests { tests: u64 },
}

/// What a server says.
#[derive(Serialize, Deserialize)]
pub enum ServerMessage {
    /// The first delta starts from an empty screen. None ends the watch.
    TerminalFrame { watch: u64, frame: Option<(code_code_core::terminal::TerminalSize, screen::ScreenDelta)> },
    /// The answer to [`ClientMessage::Hello`]: who the client is to the server.
    Welcome(Welcome),
    Response { id: u64, result: Result<Response, String> },
    Navigate { watch: u64, path: PathBuf, line: usize, column: usize },
    /// What changed in an attached workspace.
    Update { workspace: WorkspaceId, update: Box<WorkspaceUpdate> },
    /// Files of an attached workspace's project changed on disk.
    DiskChanged { workspace: WorkspaceId, structure: bool },
    /// The project of an attached workspace was closed there.
    Closed {
        workspace: WorkspaceId,
        /// Whether it stays closed, as the workspace of a closed thread does, instead of
        /// opening again with its project changed ([`Request::EditProject`]).
        #[serde(default)]
        for_good: bool,
    },
    /// The server's list of projects changed, for a client that watches it.
    Projects(Vec<RemoteProjectInfo>),
    /// An app started there asks for this page to be opened.
    OpenUrl(String),
    /// A program in a terminal there put this text on the clipboard, for a window of the
    /// same machine ([`Request::AttachWindow`]): no other machine's clipboard takes it.
    CopyToClipboard(String),
    /// Something failed in an attached workspace, for the user to see.
    Error { workspace: WorkspaceId, title: String, message: String },
    /// The machines added there changed, for a client that watches them.
    Machines(Vec<String>),
    /// How busy the machine is now, for a client that watches it ([`Request::WatchLoad`]).
    Load(MachineLoad),
    /// Who connects to the machine, for a client that watches it ([`Request::WatchCallers`]).
    Callers(Callers),
    /// Whether the machine is a test machine, for a client that watches it
    /// ([`Request::WatchTestMachine`]).
    TestMachine(bool),
    /// What there is to hear of the client's `tests` ([`Request::RunTests`]), in its order.
    TestsHeard { tests: u64, heard: Vec<TestsHeard> },
    /// The server ends the connection for what this says. In place of a [`Self::Welcome`],
    /// it does not let the client in.
    Dismissed(Dismissal),
    /// What the code-code at the other end of tunnel `tunnel` said.
    Tunnelled { tunnel: u64, message: Value },
    /// Tunnel `tunnel` closed: its connection ended, for `reason`. `program_missing`
    /// says it ended because that machine has no code-code where it was looked for.
    TunnelEnded { tunnel: u64, reason: String, program_missing: bool },
    /// `ssh` asks `prompt` there to reach the machine at the other end of tunnel
    /// `tunnel`, for the client's user to answer ([`ClientMessage::AnswerTunnel`]):
    /// one question at a time. `secret` says the answer is typed hidden. Since protocol
    /// [`TUNNEL_QUESTIONS`].
    TunnelAsks { tunnel: u64, prompt: String, secret: bool },
    /// A frame the agent-chat host at the other end of chat `chat` said.
    ChatFrame { chat: u64, frame: String },
    /// Chat `chat` closed: the host's connection ended.
    ChatEnded { chat: u64 },
    /// The server asks something of the client's window ([`Request::AttachWindow`]),
    /// answered by [`ClientMessage::WindowAnswer`] with the same `call`.
    WindowCall { call: u64, asks: WindowCall },
    /// Something failed there in no workspace, for the user of an attached window to see.
    Notice { title: String, message: String },
    /// The server ends because it was asked to ([`Request::Stop`]), and the windows
    /// attached to it with it.
    Stopping,
}

/// What a code-code asks of a window attached to it.
#[derive(Debug, Serialize, Deserialize)]
pub enum WindowCall {
    /// Run the window's tool `name` with `args`; answers what the tool does.
    Tool { name: String, args: Value },
    /// Show `project`, in the workspace thread `thread` of its chat works in when one is
    /// given; answers null, once the window's editors are attached to the server.
    Show { project: ProjectRef, thread: Option<String> },
    /// Show `project`, of another machine, and run the tool `open_file` there with `args`
    /// for the window's own editors; answers what the tool does.
    OpenFile { project: ProjectRef, args: Value },
    /// Ask the user `prompt`, for `title`; `secret` says the answer is typed hidden.
    /// Answers the text typed, or null when the user declines.
    Ask { title: String, prompt: String, secret: bool },
}

/// What a client says of itself.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Hello {
    #[serde(flatten)]
    pub peer: Peer,
    #[serde(flatten)]
    pub caller: Caller,
    /// The computer whose code-code passes the connection on through a tunnel
    /// ([`Request::OpenTunnel`]), as that one says.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub through: Option<String>,
}

/// What a server says of itself, and who the client is to it.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Welcome {
    #[serde(flatten)]
    pub peer: Peer,
    pub frontend: FrontendId,
    /// The computer the server runs on (`me@workpc`).
    #[serde(default)]
    pub computer: String,
    /// The home folder there, where the Lead's agents work.
    #[serde(default)]
    pub home: Option<PathBuf>,
    /// What its plugins' menu entries that open a project file open.
    #[serde(default)]
    pub openings: Vec<Opening>,
    /// The forms its plugins make projects from (a SQL server's), by the kind of project.
    #[serde(default)]
    pub forms: Vec<(String, Form)>,
    /// How its plugins' projects are drawn, for a client without those plugins.
    #[serde(default)]
    pub looks: Vec<KindLook>,
    /// The port it serves MCP on, for the UIs of its own machine.
    #[serde(default)]
    pub mcp_port: Option<u16>,
    /// Whether it ends with the last UI attached to it.
    #[serde(default)]
    pub ends_with_uis: bool,
}

#[derive(Debug, Serialize, Deserialize)]
pub enum Response {
    Projects(Vec<RemoteProjectInfo>),
    Project(RemoteProjectInfo),
    /// What trying a form's values found.
    Tested(String),
    Form(Form),
    Directory(Listing),
    /// A workspace attached; for a thread's, since protocol [`THREADS`], the
    /// revision of where the thread works it was attached at.
    Attached {
        workspace: WorkspaceId,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        revision: Option<u64>,
    },
    Reply(Reply),
    Tool(Value),
    ThreadChoices(ThreadChoices),
    PreparedThread(PreparedThread),
    CloseReview(RemoteCloseReview),
    Machines(Vec<String>),
    /// The hashes of the files the machine lacks.
    MissingFiles(Vec<String>),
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

/// The first message a client says, as it goes on the wire: this code-code, as `caller` says
/// it is.
pub fn hello(caller: &Caller) -> Value {
    plain(&ClientMessage::Hello(Hello { peer: Peer::this(), caller: caller.clone(), through: None }))
}

/// `hello`, the first message of a client, as the code-code on `computer` passes it on.
pub fn passed_on(mut hello: Value, computer: &str) -> Value {
    if let Some(Value::Object(said)) = hello.get_mut("Hello") {
        said.insert("through".to_string(), computer.into());
    }
    hello
}

/// [`ClientMessage::Tunnel`], as it goes on the wire.
pub fn tunnel(tunnel: u64, message: Value) -> Value {
    plain(&ClientMessage::Tunnel { tunnel, message })
}

/// [`ClientMessage::CloseTunnel`], as it goes on the wire.
pub fn close_tunnel(tunnel: u64) -> Value {
    plain(&ClientMessage::CloseTunnel { tunnel })
}

/// [`ClientMessage::AnswerTunnel`], as it goes on the wire.
pub fn answer_tunnel(tunnel: u64, answer: Option<String>) -> Value {
    plain(&ClientMessage::AnswerTunnel { tunnel, answer })
}

/// [`ServerMessage::Tunnelled`], as it goes on the wire.
pub fn tunnelled(tunnel: u64, message: Value) -> Value {
    plain(&ServerMessage::Tunnelled { tunnel, message })
}

/// [`ServerMessage::TunnelEnded`], as it goes on the wire.
pub fn tunnel_ended(tunnel: u64, reason: String, program_missing: bool) -> Value {
    plain(&ServerMessage::TunnelEnded { tunnel, reason, program_missing })
}

/// [`ServerMessage::TunnelAsks`], as it goes on the wire.
pub fn tunnel_asks(tunnel: u64, prompt: String, secret: bool) -> Value {
    plain(&ServerMessage::TunnelAsks { tunnel, prompt, secret })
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
