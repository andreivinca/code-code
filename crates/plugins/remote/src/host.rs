//! A connection to code-code on another machine, over ssh ([`connect`](crate::connect)),
//! with the protocol's messages on its stdin and stdout; or, to a machine another
//! machine added, through a tunnel of that machine's code-code, which reaches it.
//! It attaches the remote workspaces this engine shows, keeps their copies up to
//! date, passes on the commands its frontends send them, and follows the machine's
//! lists of projects and of machines for a machine added here or there. It also
//! carries this engine's chats with the agent-chat host there.

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::path::PathBuf;
use std::rc::Rc;
use std::time::Duration;

use code_code_core::chat::ChatLink;
use code_code_core::events::{DocumentId, Event, Events, FrontendId, WorkspaceId};
use code_code_core::plugin::remote::{Connection, Opening, RemoteProjectInfo};
use code_code_core::plugin::view::{Form, FormValues};
use code_code_core::runtime::{self, Model, WeakModel};
use code_code_core::workspace::{Command as WorkspaceCommand, Pending, WorkspaceState as _};
use code_code_remote_protocol::{self as protocol, ClientMessage, Listing, Request, Response, ServerMessage};
use serde_json::Value;
use smol::channel::{Receiver, Sender, bounded, unbounded};

use crate::askpass::Askpass;
use crate::connect::{Ending, Ssh};
use crate::forward::{local_port, wait_for_port};
use crate::replica::{Replica, TextEdit};
use crate::transport::{Incoming, SshConnection, SshLink, Transport, TunnelLink, spawn_connection};

/// How long the machine gets to answer a request that it answers at once, once
/// connected; a machine that does not has stopped answering, and the connection ends.
const ANSWER_TIMEOUT: Duration = Duration::from_secs(30);

/// Where the answer to a request comes, or why none will.
type Answer = Receiver<Result<Response, String>>;

/// A connection to code-code on another machine.
pub struct Host {
    /// The machine's name here ([`RemoteMachine::name`](code_code_core::plugin::remote::RemoteMachine::name)):
    /// as `ssh` names it (`user@machine`, or an alias of `~/.ssh/config`), after the
    /// machines it is reached through.
    machine: String,
    out: Sender<Value>,
    next_request: Cell<u64>,
    /// The requests the machine has not answered yet, by request id.
    pending: RefCell<HashMap<u64, PendingRequest>>,
    /// The copies of the attached workspaces, by the ids the other machine gave them.
    workspaces: RefCell<HashMap<WorkspaceId, WeakModel<Replica>>>,
    /// Who this machine is to the other one, once it said so.
    frontend: Cell<Option<FrontendId>>,
    /// Why the connection ended, once it has.
    ended: RefCell<Option<Ending>>,
    /// The computer the machine is, once it said (`me@workpc`).
    computer: RefCell<Option<String>>,
    /// The home folder there, once it said.
    home: RefCell<Option<PathBuf>>,
    /// What its plugins open, once it said.
    openings: RefCell<Vec<Opening>>,
    /// The forms its plugins make projects from, by the kind of project, once it said.
    forms: RefCell<Vec<(String, Form)>>,
    /// The warning to show when its code-code speaks another protocol, once it said.
    mismatch: RefCell<Option<String>>,
    /// The protocol its code-code speaks, once it said; `None` too from code-codes
    /// older than the number.
    protocol: Cell<Option<u32>>,
    /// Where the machine's list of projects goes each time it changes, while this
    /// connection follows it.
    projects: Followed<Vec<RemoteProjectInfo>>,
    /// Where the names of the machines it added go each time they change, while this
    /// connection follows them.
    machines: Followed<Vec<String>>,
    /// The tunnels through this machine that are open, by their id there: where what
    /// comes through each goes.
    tunnels: RefCell<HashMap<u64, Sender<Incoming>>>,
    /// The chats with the agent-chat host there that are open, by their id there:
    /// where the frames the host says go.
    chats: RefCell<HashMap<u64, Sender<String>>>,
    /// Where this engine tells its frontends what changed.
    events: Events,
    transport: Transport,
}

/// A request the machine has not answered yet.
struct PendingRequest {
    /// Where its answer goes.
    reply: Sender<Result<Response, String>>,
    /// What its answer does here first, for a request whose answer does something.
    then: Option<Then>,
}

/// What the answer to a request does here as soon as it arrives, before whatever
/// the machine says next is read.
enum Then {
    /// A request that attaches a workspace: the copy to fill once answered.
    Attach(WeakModel<Replica>),
    /// A request that opens a tunnel: where what comes through it goes.
    OpenTunnel(Sender<Incoming>),
    /// A request that opens a chat: where the frames the host says go.
    OpenChat(Sender<String>),
    /// An edit of a document's text: the copy that shows the document unsaved until
    /// the edit is answered.
    Edit(WeakModel<Replica>, DocumentId),
}

/// Where a list the machine sends each time it changes goes, while the connection
/// follows it.
struct Followed<T>(RefCell<Option<Sender<T>>>);

impl<T> Followed<T> {
    fn new() -> Self {
        Self(RefCell::new(None))
    }

    /// Send the list to `to` from now on; `false` when the connection follows it already.
    fn start(&self, to: &Sender<T>) -> bool {
        if self.0.borrow().is_some() {
            return false;
        }
        *self.0.borrow_mut() = Some(to.clone());
        true
    }

    fn stop(&self) {
        self.0.borrow_mut().take();
    }

    /// The machine sent `list`: it goes where the list is followed, if it is.
    fn heard(&self, list: T) {
        if let Some(to) = self.0.borrow().as_ref() {
            let _ = to.try_send(list);
        }
    }
}

impl Host {
    /// Connect to code-code on `machine`, running `program` there. The connection may
    /// still fail: requests then fail, and attached workspaces go offline.
    pub(crate) fn connect(machine: &str, program: &str, events: Events) -> Rc<Self> {
        let askpass = Askpass::start(machine, &events).inspect_err(|error| eprintln!("ssh to {machine} cannot ask for passwords: {error}")).ok();
        let ssh_to = Ssh::new(machine, askpass.as_ref().map(Askpass::env).unwrap_or_default());
        let passwords = askpass.as_ref().map(Askpass::passwords);
        let SshConnection { out, incoming, process } = spawn_connection(ssh_to.clone(), program.to_string(), protocol::hello(), passwords);
        let transport = Transport::Ssh(SshLink::new(ssh_to, process, askpass));
        Self::start_with(machine, out, incoming, transport, events)
    }

    /// Connect to the code-code of `added`, added on the machine `through` reaches,
    /// through that machine's code-code; `machine` is its name here.
    pub(crate) fn connect_through(through: &Rc<Host>, machine: &str, added: &str, events: Events) -> Rc<Self> {
        let (out, outgoing) = unbounded::<Value>();
        let (to_engine, incoming) = unbounded::<Incoming>();
        let tunnel = Rc::new(Cell::new(None));
        through.open_tunnel(added, to_engine, outgoing, tunnel.clone());
        let transport = Transport::Tunnel { _link: TunnelLink::new(through.clone(), tunnel) };
        Self::start_with(machine, out, incoming, transport, events)
    }

    /// The connection to `machine` that sends what goes to `out`, `transport` carrying it,
    /// and takes what comes from `incoming`.
    fn start_with(machine: &str, out: Sender<Value>, incoming: Receiver<Incoming>, transport: Transport, events: Events) -> Rc<Self> {
        let host = Rc::new(Self {
            machine: machine.to_string(),
            out,
            next_request: Cell::new(1),
            pending: RefCell::new(HashMap::new()),
            workspaces: RefCell::new(HashMap::new()),
            frontend: Cell::new(None),
            ended: RefCell::new(None),
            computer: RefCell::new(None),
            home: RefCell::new(None),
            openings: RefCell::new(Vec::new()),
            forms: RefCell::new(Vec::new()),
            mismatch: RefCell::new(None),
            protocol: Cell::new(None),
            projects: Followed::new(),
            machines: Followed::new(),
            tunnels: RefCell::new(HashMap::new()),
            chats: RefCell::new(HashMap::new()),
            events,
            transport,
        });
        let weak = Rc::downgrade(&host);
        runtime::spawn(async move {
            while let Ok(incoming) = incoming.recv().await {
                let Some(host) = weak.upgrade() else {
                    break;
                };
                match incoming {
                    Incoming::Message(message) => match protocol::decode::<ServerMessage>(message) {
                        Ok(message) => host.on_message(message),
                        Err(error) => {
                            host.end(Ending::because(format!("An unreadable message: {error}")));
                            break;
                        }
                    },
                    Incoming::Ended(ending) => {
                        host.end(ending);
                        break;
                    }
                }
            }
        })
        .detach();
        host
    }

    pub fn machine(&self) -> &str {
        &self.machine
    }

    /// Whether the connection ended (or never started).
    pub fn has_ended(&self) -> bool {
        self.ended.borrow().is_some()
    }

    /// Whether the connection ended because the user declined to give ssh a password.
    pub(crate) fn was_declined(&self) -> bool {
        let declined = matches!(&self.transport, Transport::Ssh(link) if link.declined());
        self.has_ended() && declined
    }

    /// Why the connection ended, once it has.
    fn ended_because(&self) -> Option<String> {
        self.ended.borrow().as_ref().map(|ending| ending.reason.clone())
    }

    /// Whether the machine can be reached through this connection.
    pub(crate) fn connection(&self) -> Connection {
        match (self.ended_because(), self.frontend.get()) {
            (Some(reason), _) => Connection::Offline(reason),
            (None, Some(_)) => Connection::Online,
            (None, None) => Connection::Connecting,
        }
    }

    /// The computer the machine is, once it said (`me@workpc`).
    pub(crate) fn computer(&self) -> Option<String> {
        self.computer.borrow().clone()
    }

    /// The warning to show when its code-code speaks another protocol, once it said.
    pub(crate) fn mismatch(&self) -> Option<String> {
        self.mismatch.borrow().clone()
    }

    /// The home folder there, once it said.
    pub(crate) fn home(&self) -> Option<PathBuf> {
        self.home.borrow().clone()
    }

    /// What its plugins open, once it said.
    pub(crate) fn openings(&self) -> Vec<Opening> {
        self.openings.borrow().clone()
    }

    /// The forms its plugins make projects from, by the kind of project, once it said.
    pub(crate) fn creation_forms(&self) -> Vec<(String, Form)> {
        self.forms.borrow().clone()
    }

    /// Whether the connection ended because the other machine has no code-code where
    /// ssh looked for it.
    pub(crate) fn program_missing(&self) -> bool {
        self.ended.borrow().as_ref().is_some_and(|ending| ending.program_missing)
    }

    /// Send `request` now; the answer comes later.
    fn request(&self, request: Request) -> Answer {
        self.send_request(request, None)
    }

    /// Send `request` now; its answer does `then` here as soon as it arrives, and
    /// comes later like any other.
    fn request_then(&self, request: Request, then: Then) -> Answer {
        self.send_request(request, Some(then))
    }

    fn send_request(&self, request: Request, then: Option<Then>) -> Answer {
        let (reply, answer) = bounded(1);
        let id = self.next_request.get();
        self.next_request.set(id + 1);
        if let Some(reason) = self.ended_because() {
            let _ = reply.try_send(Err(reason));
            return answer;
        }
        match protocol::encode(&ClientMessage::Request { id, request }) {
            Ok(message) => {
                self.pending.borrow_mut().insert(id, PendingRequest { reply, then });
                let _ = self.out.try_send(message);
            }
            Err(error) => {
                let _ = reply.try_send(Err(format!("The request could not be sent to {}: {error}", self.machine)));
            }
        }
        answer
    }

    async fn ask(answer: Answer) -> anyhow::Result<Response> {
        match answer.recv().await {
            Ok(result) => result.map_err(anyhow::Error::msg),
            Err(_) => anyhow::bail!("The connection ended"),
        }
    }

    /// The answer to a request the machine answers at once. When none comes within
    /// [`ANSWER_TIMEOUT`] of the machine being connected, the connection ends, so
    /// that the next request connects again.
    async fn ask_in_time(&self, answer: Answer) -> anyhow::Result<Response> {
        loop {
            let answered = async { Some(Self::ask(answer.clone()).await) };
            let late = async {
                runtime::sleep(ANSWER_TIMEOUT).await;
                None
            };
            match smol::future::or(answered, late).await {
                Some(result) => return result,
                None => {
                    if self.connection() == Connection::Online {
                        self.end(Ending::because(format!("{} stopped answering", self.machine)));
                    }
                }
            }
        }
    }

    /// The projects of the other machine's list.
    pub async fn list_projects(&self) -> anyhow::Result<Vec<RemoteProjectInfo>> {
        match self.ask_in_time(self.request(Request::ListProjects)).await? {
            Response::Projects(projects) => Ok(projects),
            _ => anyhow::bail!("Unexpected answer to a project list"),
        }
    }

    /// Send the machine's list of projects to `to` now and each time it changes,
    /// unless this connection follows it already.
    pub(crate) fn follow_projects(&self, to: &Sender<Vec<RemoteProjectInfo>>) {
        self.follow(&self.projects, to, Request::WatchProjects, |response| match response {
            Response::Projects(projects) => Some(projects),
            _ => None,
        });
    }

    /// Stop following the machine's list of projects.
    pub(crate) fn unfollow_projects(&self) {
        self.projects.stop();
    }

    /// Send the names of the machines added there to `to` now and each time they
    /// change, unless this connection follows them already.
    pub(crate) fn follow_machines(&self, to: &Sender<Vec<String>>) {
        self.follow(&self.machines, to, Request::WatchMachines, |response| match response {
            Response::Machines(machines) => Some(machines),
            _ => None,
        });
    }

    /// Stop following the machines added there.
    pub(crate) fn unfollow_machines(&self) {
        self.machines.stop();
    }

    /// Send the list `followed` holds to `to` now, as the answer to `watch` that
    /// `listed` finds it in, and each time it changes; unless this connection
    /// follows it already.
    fn follow<T: 'static>(&self, followed: &Followed<T>, to: &Sender<T>, watch: Request, listed: fn(Response) -> Option<T>) {
        if !followed.start(to) {
            return;
        }
        let answer = self.request(watch);
        let to = to.clone();
        runtime::spawn(async move {
            if let Some(list) = Self::ask(answer).await.ok().and_then(listed) {
                let _ = to.try_send(list);
            }
        })
        .detach();
    }

    /// Open a tunnel to the code-code of `machine`, added there: what it says goes to
    /// `to`, what comes from `outgoing` goes to it, and `opened` takes the tunnel's id.
    fn open_tunnel(self: &Rc<Self>, machine: &str, to: Sender<Incoming>, outgoing: Receiver<Value>, opened: Rc<Cell<Option<u64>>>) {
        if let Some(reason) = self.ended_because() {
            let _ = to.try_send(Incoming::Ended(Ending::because(reason)));
            return;
        }
        let answer = self.request_then(Request::OpenTunnel { machine: machine.to_string(), hello: protocol::hello() }, Then::OpenTunnel(to));
        let through = Rc::downgrade(self);
        runtime::spawn(async move {
            let Ok(Response::Tunnel { tunnel }) = Self::ask(answer).await else {
                return;
            };
            opened.set(Some(tunnel));
            while let Ok(message) = outgoing.recv().await {
                let Some(through) = through.upgrade() else {
                    break;
                };
                let _ = through.out.try_send(protocol::tunnel(tunnel, message));
            }
        })
        .detach();
    }

    /// The client is done with tunnel `tunnel` through this machine: nothing comes
    /// through it from now on, and the machine closes it.
    pub(crate) fn close_tunnel(&self, tunnel: u64) {
        self.tunnels.borrow_mut().remove(&tunnel);
        let _ = self.out.try_send(protocol::close_tunnel(tunnel));
    }

    /// A connection to the agent-chat host there, which starts it when none runs. It
    /// ends when the connection to the machine does, or when its sender is dropped.
    pub(crate) async fn open_chat(self: &Rc<Self>) -> anyhow::Result<ChatLink> {
        let (link, ours) = ChatLink::pair();
        let answer = self.request_then(Request::OpenChat, Then::OpenChat(ours.send));
        let Response::Chat { chat } = self.ask_in_time(answer).await? else {
            anyhow::bail!("Unexpected answer to opening a chat");
        };
        let host = Rc::downgrade(self);
        runtime::spawn(async move {
            while let Ok(frame) = ours.receive.recv().await {
                let Some(host) = host.upgrade() else {
                    return;
                };
                let _ = host.out.try_send(protocol::chat(chat, frame));
            }
            if let Some(host) = host.upgrade() {
                host.chats.borrow_mut().remove(&chat);
                let _ = host.out.try_send(protocol::close_chat(chat));
            }
        })
        .detach();
        Ok(link)
    }

    /// Close the project at `path` there; one with unsaved changes only when `discard`
    /// says to throw them away.
    pub async fn close_project(&self, path: PathBuf, discard: bool) -> anyhow::Result<()> {
        self.ask_in_time(self.request(Request::CloseProject { path, discard })).await.map(|_| ())
    }

    /// The project at `path` there, added to that machine's list if need be.
    pub async fn open_project(&self, path: PathBuf) -> anyhow::Result<RemoteProjectInfo> {
        match self.ask_in_time(self.request(Request::OpenProject { path })).await? {
            Response::Project(project) => Ok(project),
            _ => anyhow::bail!("Unexpected answer to opening a project"),
        }
    }

    /// Try `values` of the creation form of `kind` there, saying what was found. Trying
    /// may take as long as reaching what the form names, so it waits for no deadline.
    pub async fn test_form(&self, kind: String, values: FormValues) -> anyhow::Result<String> {
        match Self::ask(self.request(Request::TestForm { kind, values })).await? {
            Response::Tested(found) => Ok(found),
            _ => anyhow::bail!("Unexpected answer to trying a form"),
        }
    }

    /// Make a project of `kind` there from `values` of its creation form, added to that
    /// machine's list.
    pub async fn create_project(&self, kind: String, values: FormValues) -> anyhow::Result<RemoteProjectInfo> {
        match self.ask_in_time(self.request(Request::CreateProject { kind, values })).await? {
            Response::Project(project) => Ok(project),
            _ => anyhow::bail!("Unexpected answer to making a project"),
        }
    }

    /// The form that changes the project at `path` there, filled in with what it was made from.
    pub async fn edit_form(&self, path: PathBuf) -> anyhow::Result<Form> {
        match self.ask_in_time(self.request(Request::EditForm { path })).await? {
            Response::Form(form) => Ok(form),
            _ => anyhow::bail!("Unexpected answer to asking for a project's form"),
        }
    }

    /// Change the project at `path` there to `values` of its edit form; it opens again there.
    pub async fn edit_project(&self, path: PathBuf, values: FormValues) -> anyhow::Result<()> {
        self.ask_in_time(self.request(Request::EditProject { path, values })).await.map(|_| ())
    }

    /// What is in the folder at `path` there, else in the home folder.
    pub async fn list_directory(&self, path: Option<PathBuf>) -> anyhow::Result<Listing> {
        match self.ask_in_time(self.request(Request::ListDirectory { path })).await? {
            Response::Directory(listing) => Ok(listing),
            _ => anyhow::bail!("Unexpected answer to a folder listing"),
        }
    }

    /// Show in `copy` the workspace it is the copy of there, kept up to date from now on.
    pub(crate) async fn attach(self: &Rc<Self>, copy: &Model<Replica>) -> anyhow::Result<()> {
        copy.update(|copy| copy.set_host(self.clone()));
        let answer = self.request_attach(copy);
        self.ask_in_time(answer).await.map(|_| ())
    }

    /// Ask for the workspace `copy` is the copy of; the answer fills the copy as soon
    /// as it arrives.
    fn request_attach(&self, copy: &Model<Replica>) -> Answer {
        let path = copy.read().path().to_path_buf();
        let request = match copy.read().thread() {
            Some(thread) => Request::AttachThread { project_path: path, thread_id: thread.to_string() },
            None => Request::Attach { path },
        };
        self.request_then(request, Then::Attach(copy.downgrade()))
    }

    /// Stop showing the workspace the other machine knows as `workspace`.
    pub(crate) fn detach(&self, workspace: WorkspaceId) {
        self.workspaces.borrow_mut().remove(&workspace);
        drop(self.request(Request::Detach { workspace }));
    }

    /// Run MCP tool `name` there.
    pub async fn call_tool(&self, name: String, args: Value) -> anyhow::Result<Value> {
        match Self::ask(self.request(Request::Tool { name, args })).await? {
            Response::Tool(value) => Ok(value),
            _ => anyhow::bail!("Unexpected answer to a tool call"),
        }
    }

    /// Run MCP tool `name` there, on the workspace thread `thread` of the chat of the
    /// project at `path` works in.
    pub async fn call_thread_tool(&self, path: PathBuf, thread: String, name: String, args: Value) -> anyhow::Result<Value> {
        let answer = self.request(Request::ThreadTool { project_path: path, thread_id: thread, name, args });
        match Self::ask(answer).await.map_err(|error| self.explained(error, true))? {
            Response::Tool(value) => Ok(value),
            _ => anyhow::bail!("Unexpected answer to a tool call"),
        }
    }

    /// What a person's new thread of the chat of the project at `path` there is made
    /// with, as the project's plugin there proposes it.
    pub async fn new_thread(&self, path: PathBuf) -> anyhow::Result<Value> {
        let answer = self.request(Request::NewThread { project_path: path });
        match Self::ask(answer).await.map_err(|error| self.explained(error, true))? {
            Response::NewThread(value) => Ok(value),
            _ => anyhow::bail!("Unexpected answer to a new thread"),
        }
    }

    /// Why a request failed, `error` as the machine said it: for a request about a
    /// chat thread's workspace (`of_thread`) to a code-code too old to show one, that.
    fn explained(&self, error: anyhow::Error, of_thread: bool) -> anyhow::Error {
        if !of_thread || protocol::shows_threads(self.protocol.get()) {
            return error;
        }
        anyhow::anyhow!("{} runs a code-code too old to show a chat thread's workspace: update code-code there ({error:#})", self.machine)
    }

    /// Send a frontend's command to the workspace `copy` shows. An editor's new text
    /// travels as the change it made, and the copy takes it at once.
    pub(crate) fn send(&self, copy: &Model<Replica>, command: WorkspaceCommand) -> Pending {
        let Some(workspace) = copy.read().remote_id() else {
            return Box::pin(std::future::ready(Err(anyhow::anyhow!("Not connected to {}", self.machine))));
        };
        let answer = match command {
            WorkspaceCommand::SetDocumentText { id, text } => {
                let TextEdit { base, delta } = copy.update(|copy| copy.edit(id, text));
                self.request_then(Request::EditDocument { workspace, id, base, delta }, Then::Edit(copy.downgrade(), id))
            }
            command => self.request(Request::Command { workspace, command }),
        };
        Box::pin(async move {
            match Self::ask(answer).await? {
                Response::Reply(reply) => Ok(reply),
                _ => anyhow::bail!("Unexpected answer to a command"),
            }
        })
    }

    fn on_message(&self, message: ServerMessage) {
        match message {
            ServerMessage::Welcome { version, frontend, computer, home, protocol, openings, forms, .. } => {
                *self.mismatch.borrow_mut() = protocol::mismatch(&version, protocol);
                self.protocol.set(protocol);
                self.frontend.set(Some(frontend));
                *self.computer.borrow_mut() = Some(computer).filter(|computer| !computer.is_empty());
                *self.home.borrow_mut() = home;
                *self.openings.borrow_mut() = openings;
                *self.forms.borrow_mut() = forms;
                self.events.emit(Event::ProjectsChanged);
            }
            ServerMessage::Response { id, result } => self.on_response(id, result),
            ServerMessage::Update { workspace, update } => {
                let Some(copy) = self.copy(workspace) else {
                    return;
                };
                let workspace_changed = update.changes_more_than_the_screens();
                let screened = update.screened_terminals();
                let applied = copy.update(|copy| copy.apply(*update));
                let local = copy.read().id();
                if applied.is_err() {
                    self.resync(&copy);
                }
                if workspace_changed || applied.is_err() {
                    self.events.emit(Event::WorkspaceChanged(local));
                }
                for terminal in screened {
                    self.events.emit(Event::TerminalChanged { workspace: local, terminal });
                }
            }
            ServerMessage::DiskChanged { workspace, structure } => {
                if let Some(copy) = self.copy(workspace) {
                    self.events.emit(Event::DiskChanged { workspace: copy.read().id(), structure });
                }
            }
            ServerMessage::Closed { workspace } => {
                if let Some(copy) = self.copy(workspace) {
                    copy.update(|copy| copy.go_offline("the project was closed there".into()));
                    self.events.emit(Event::WorkspaceChanged(copy.read().id()));
                }
                self.workspaces.borrow_mut().remove(&workspace);
            }
            ServerMessage::Projects(projects) => self.projects.heard(projects),
            ServerMessage::Machines(machines) => self.machines.heard(machines),
            ServerMessage::Tunnelled { tunnel, message } => {
                if let Some(to) = self.tunnels.borrow().get(&tunnel) {
                    let _ = to.try_send(Incoming::Message(message));
                }
            }
            ServerMessage::TunnelEnded { tunnel, reason, program_missing } => {
                if let Some(to) = self.tunnels.borrow_mut().remove(&tunnel) {
                    let _ = to.try_send(Incoming::Ended(Ending { reason, program_missing }));
                }
            }
            ServerMessage::ChatFrame { chat, frame } => {
                if let Some(to) = self.chats.borrow().get(&chat) {
                    let _ = to.try_send(frame);
                }
            }
            ServerMessage::ChatEnded { chat } => {
                self.chats.borrow_mut().remove(&chat);
            }
            ServerMessage::OpenUrl(url) => self.open_url(url),
            ServerMessage::CopyToClipboard(text) => self.events.emit(Event::CopyToClipboard(text)),
            ServerMessage::Error { workspace, title, message } => {
                if let Some(copy) = self.copy(workspace) {
                    self.events.emit(Event::Error { workspace: Some(copy.read().id()), title, message });
                }
            }
        }
    }

    /// The other machine answered request `id`: the answer does here what the request
    /// said it would, then goes to whoever waits for it.
    fn on_response(&self, id: u64, mut result: Result<Response, String>) {
        let Some(PendingRequest { reply, then }) = self.pending.borrow_mut().remove(&id) else {
            return;
        };
        match then {
            Some(Then::Attach(copy)) => {
                if let Some(copy) = copy.upgrade() {
                    let of_thread = copy.read().thread().is_some();
                    result = result.map_err(|error| format!("{:#}", self.explained(anyhow::Error::msg(error), of_thread)));
                    self.on_attached(&copy, &result);
                }
            }
            Some(Then::OpenTunnel(to)) => self.on_tunnel_opened(to, &result),
            Some(Then::OpenChat(to)) => {
                if let Ok(Response::Chat { chat }) = &result {
                    self.chats.borrow_mut().insert(*chat, to);
                }
            }
            Some(Then::Edit(copy, id)) => {
                if let Some(copy) = copy.upgrade() {
                    self.on_edit_answered(&copy, id, &result);
                }
            }
            None => {}
        }
        let _ = reply.try_send(result);
    }

    /// The other machine answered an edit of document `id` that `copy` shows. When it
    /// refused it, the user is told: what they typed gives way to the text there.
    fn on_edit_answered(&self, copy: &Model<Replica>, id: DocumentId, result: &Result<Response, String>) {
        copy.update(|copy| copy.edit_answered(id));
        if let Err(error) = result {
            let copy = copy.read();
            let title = copy.document(id).map_or_else(|| "A document".to_string(), |doc| doc.title.clone());
            let message = format!("{error}. What was typed last in it on this machine was not kept.");
            self.events.emit(Event::Error { workspace: Some(copy.id()), title: format!("{title} was not changed on {}", self.machine), message });
        }
    }

    /// The other machine answered an attach: the copy shows that workspace from now on.
    fn on_attached(&self, copy: &Model<Replica>, result: &Result<Response, String>) {
        match result {
            Ok(Response::Attached { workspace }) => {
                self.workspaces.borrow_mut().insert(*workspace, copy.downgrade());
                copy.update(|copy| copy.attached(*workspace, self.frontend.get()));
            }
            Ok(_) => copy.update(|copy| copy.go_offline("unexpected answer".into())),
            Err(error) => {
                copy.update(|copy| copy.go_offline(error.clone()));
                let title = format!("Could not open {} on {}", copy.read().path().display(), self.machine);
                self.events.emit(Event::Error { workspace: Some(copy.read().id()), title, message: error.clone() });
            }
        }
        self.events.emit(Event::WorkspaceChanged(copy.read().id()));
    }

    /// The other machine answered the opening of a tunnel whose messages go `to`.
    fn on_tunnel_opened(&self, to: Sender<Incoming>, result: &Result<Response, String>) {
        match result {
            Ok(Response::Tunnel { tunnel }) => {
                self.tunnels.borrow_mut().insert(*tunnel, to);
            }
            Ok(_) => {
                let _ = to.try_send(Incoming::Ended(Ending::because("unexpected answer")));
            }
            Err(error) => {
                let _ = to.try_send(Incoming::Ended(Ending::because(error.clone())));
            }
        }
    }

    /// The copy no longer matches: attach again, which sends all of it.
    fn resync(&self, copy: &Model<Replica>) {
        drop(self.request_attach(copy));
    }

    fn copy(&self, workspace: WorkspaceId) -> Option<Model<Replica>> {
        self.workspaces.borrow().get(&workspace).and_then(WeakModel::upgrade)
    }

    /// The connection ended: requests fail and the attached workspaces go offline.
    fn end(&self, ending: Ending) {
        if self.ended.borrow().is_some() {
            return;
        }
        let reason = ending.reason.clone();
        *self.ended.borrow_mut() = Some(ending);
        let pending: Vec<PendingRequest> = self.pending.borrow_mut().drain().map(|(_, pending)| pending).collect();
        let mut opening = Vec::new();
        let mut attaching = Vec::new();
        for PendingRequest { reply, then } in pending {
            let _ = reply.try_send(Err(reason.clone()));
            match then {
                Some(Then::Attach(copy)) => attaching.extend(copy.upgrade()),
                Some(Then::OpenTunnel(to)) => opening.push(to),
                Some(Then::Edit(copy, id)) => {
                    if let Some(copy) = copy.upgrade() {
                        copy.update(|copy| copy.edit_answered(id));
                    }
                }
                Some(Then::OpenChat(_)) | None => {}
            }
        }
        self.chats.borrow_mut().clear();
        let through_it = format!("the connection to {} ended: {reason}", self.machine);
        let tunnels: Vec<_> = self.tunnels.borrow_mut().drain().map(|(_, to)| to).chain(opening).collect();
        for to in tunnels {
            let _ = to.try_send(Incoming::Ended(Ending::because(through_it.clone())));
        }
        let copies: Vec<_> = self.workspaces.borrow_mut().drain().filter_map(|(_, weak)| weak.upgrade()).collect();
        let shown = !copies.is_empty() || !attaching.is_empty();
        for copy in copies.into_iter().chain(attaching) {
            copy.update(|copy| copy.go_offline(reason.clone()));
            self.events.emit(Event::WorkspaceChanged(copy.read().id()));
        }
        if shown {
            self.events.emit(Event::Error { workspace: None, title: format!("Connection to {} ended", self.machine), message: reason });
        }
        self.events.emit(Event::ProjectsChanged);
    }

    /// An app there asks for a page: when it is one of that machine's own ports, bring
    /// the port here first, so the page opens here as it would there.
    fn open_url(&self, url: String) {
        let (Some(port), Transport::Ssh(link)) = (local_port(&url), &self.transport) else {
            self.events.emit(Event::OpenUrl(url));
            return;
        };
        if let Err(error) = link.forward(port) {
            self.events.emit(Event::OpenUrl(url));
            eprintln!("Could not forward port {port} from {}: {error}", self.machine);
            return;
        }
        let events = self.events.clone();
        runtime::spawn(async move {
            runtime::background(move || wait_for_port(port)).await;
            events.emit(Event::OpenUrl(url));
        })
        .detach();
    }
}
