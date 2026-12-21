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
use code_code_core::plugin::remote::{Connection, LocalFuture, Opening, RemoteCloseReview, RemoteProjectInfo, ReviewedClose, ThreadTarget};
use code_code_core::plugin::view::{Form, FormValues};
use code_code_core::plugin::{PreparedThread, ThreadChoices};
use code_code_core::runtime::{self, Model, WeakModel};
use code_code_core::workspace::{Command as WorkspaceCommand, Pending, WorkspaceState as _};
use code_code_remote_protocol::{self as protocol, ClientMessage, Listing, Request, Response, ServerMessage};
use serde_json::Value;
use smol::channel::{Receiver, Sender, bounded, unbounded};

use crate::askpass::Askpass;
use crate::connect::{Ending, Ssh};
use crate::forward::{local_port, wait_for_port};
use crate::replica::{CopyOf, Replica, TextEdit};
use crate::transport::{Incoming, SshConnection, SshLink, Transport, TunnelLink, spawn_connection};

/// How long the machine gets to answer a request that it answers at once, once
/// connected; a machine that does not has stopped answering, and the connection ends.
const ANSWER_TIMEOUT: Duration = Duration::from_secs(30);

/// Avoid flashing a message during an ordinary round trip.
const OPEN_DELAY: Duration = Duration::from_secs(1);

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
    /// The copies of the attached workspaces, by the ids the other machine gave them:
    /// one each, unless copies of different places there were attached to what turned
    /// out to be one workspace, which then all take its changes. The machine sends a
    /// workspace's changes until each attach of it was detached.
    workspaces: RefCell<HashMap<WorkspaceId, Vec<WeakModel<Replica>>>>,
    /// Who this machine is to the other one, once it said so.
    frontend: Cell<Option<FrontendId>>,
    /// Closed once the machine said who it is, or the connection ended: what waits for
    /// that ([`Self::welcomed`]) waits on it.
    welcoming: Sender<()>,
    welcomed: Receiver<()>,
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
    /// A request that attaches a workspace: the copy to fill once answered, and what
    /// the copy was of when asked, which it is to be still.
    Attach(Attachment, CopyOf),
    /// A request that opens a tunnel: where what comes through it goes.
    OpenTunnel(Sender<Incoming>),
    /// A request that opens a chat: where the frames the host says go.
    OpenChat(ChatLink),
    /// An edit of a document's text: the copy that shows the document unsaved until
    /// the edit is answered.
    Edit(Attachment, DocumentId),
    Tab(Attachment, u64),
    /// Dropping the timer on a quick reply cancels the waiting message.
    Opening(Attachment, runtime::Task<()>),
}

/// A response belongs to the attachment that sent the request.
struct Attachment {
    copy: WeakModel<Replica>,
    generation: u64,
}

impl Attachment {
    fn of(copy: &Model<Replica>) -> Self {
        Self { copy: copy.downgrade(), generation: copy.read().generation() }
    }

    fn upgrade(&self) -> Option<Model<Replica>> {
        self.copy.upgrade().filter(|copy| copy.read().generation() == self.generation)
    }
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
        let (welcoming, welcomed) = bounded(1);
        let host = Rc::new(Self {
            machine: machine.to_string(),
            out,
            next_request: Cell::new(1),
            pending: RefCell::new(HashMap::new()),
            workspaces: RefCell::new(HashMap::new()),
            frontend: Cell::new(None),
            welcoming,
            welcomed,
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
            loop {
                let incoming = incoming.recv().await;
                let Some(host) = weak.upgrade() else {
                    break;
                };
                let Ok(incoming) = incoming else {
                    host.end(Ending::because("The remote transport closed"));
                    break;
                };
                if host.has_ended() {
                    break;
                }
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
                self.send_message(message);
            }
            Err(error) => {
                let _ = reply.try_send(Err(format!("The request could not be sent to {}: {error}", self.machine)));
            }
        }
        answer
    }

    /// Losing the writer can precede EOF on the reader. Wake all pending callers.
    fn send_message(&self, message: Value) {
        if self.out.try_send(message).is_err() {
            self.end(Ending::because("The remote transport closed"));
        }
    }

    /// Wait until the machine said who it is, and so which protocol it speaks; fails
    /// when the connection ended first.
    async fn welcomed(&self) -> anyhow::Result<()> {
        let _ = self.welcomed.recv().await;
        match self.ended_because() {
            Some(reason) => anyhow::bail!("{reason}"),
            None => Ok(()),
        }
    }

    /// Whether the machine's code-code speaks [`protocol::VALIDATED_THREADS`], once it said.
    async fn validates_threads(&self) -> anyhow::Result<bool> {
        self.welcomed().await?;
        Ok(protocol::validates_threads(self.protocol.get()))
    }

    /// Fail without asking anything when the machine's code-code is too old for
    /// `doing`, which needs [`protocol::VALIDATED_THREADS`].
    async fn ensure_validated(&self, doing: &str) -> anyhow::Result<()> {
        anyhow::ensure!(self.validates_threads().await?, "{} runs a code-code too old to {doing}: update code-code there", self.machine);
        Ok(())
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
        self.ask_with_timeout(answer, ANSWER_TIMEOUT).await
    }

    async fn ask_with_timeout(&self, answer: Answer, timeout: Duration) -> anyhow::Result<Response> {
        loop {
            let answered = async { Some(Self::ask(answer.clone()).await) };
            let late = async {
                runtime::sleep(timeout).await;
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
        let opened = Rc::downgrade(&opened);
        runtime::spawn(async move {
            let Ok(Response::Tunnel { tunnel }) = Self::ask(answer).await else {
                return;
            };
            let Some(link) = opened.upgrade() else {
                if let Some(through) = through.upgrade() {
                    through.close_tunnel(tunnel);
                }
                return;
            };
            link.set(Some(tunnel));
            while let Ok(message) = outgoing.recv().await {
                let Some(through) = through.upgrade() else {
                    break;
                };
                if !through.tunnels.borrow().contains_key(&tunnel) {
                    break;
                }
                through.send_message(protocol::tunnel(tunnel, message));
            }
        })
        .detach();
    }

    /// The client is done with tunnel `tunnel` through this machine: nothing comes
    /// through it from now on, and the machine closes it.
    pub(crate) fn close_tunnel(&self, tunnel: u64) {
        if self.tunnels.borrow_mut().remove(&tunnel).is_some() {
            self.send_message(protocol::close_tunnel(tunnel));
        }
    }

    /// A connection to the agent-chat host there, which starts it when none runs. It
    /// ends when the connection to the machine does, or when its sender is dropped.
    pub(crate) async fn open_chat(self: &Rc<Self>) -> anyhow::Result<ChatLink> {
        let (link, ours) = ChatLink::pair();
        // A reconnect can land on an SSH link that still looks online. Opening
        // the stream is acknowledged before the chat daemon handshake.
        let timeout = if self.connection() == Connection::Online {
            Duration::from_secs(5)
        } else {
            ANSWER_TIMEOUT
        };
        let answer = self.request_then(Request::OpenChat, Then::OpenChat(ours));
        let Response::Chat { .. } = self.ask_with_timeout(answer, timeout).await? else {
            anyhow::bail!("Unexpected answer to opening a chat");
        };
        Ok(link)
    }

    /// The response owns the route even if the opener was cancelled before
    /// receiving it. In that case the sender is already gone and we close at once.
    fn route_chat(self: &Rc<Self>, chat: u64, ours: ChatLink) {
        self.chats.borrow_mut().insert(chat, ours.send);
        let host = Rc::downgrade(self);
        runtime::spawn(async move {
            while let Ok(frame) = ours.receive.recv().await {
                let Some(host) = host.upgrade() else {
                    return;
                };
                if !host.chats.borrow().contains_key(&chat) {
                    return;
                }
                host.send_message(protocol::chat(chat, frame));
            }
            if let Some(host) = host.upgrade() && host.chats.borrow_mut().remove(&chat).is_some() {
                host.send_message(protocol::close_chat(chat));
            }
        })
        .detach();
    }

    /// Close the project at `path` there; one with unsaved changes only when `discard`
    /// says to throw them away, as a review there for this call finds them, when the
    /// machine reviews them.
    pub async fn close_project(&self, path: PathBuf, discard: bool) -> anyhow::Result<()> {
        if discard && let Some(review) = self.review_close(path.clone()).await? {
            return self.close_reviewed(review.review, ReviewedClose::Discard).await;
        }
        self.ask_in_time(self.request(Request::CloseProject { path, discard })).await.map(|_| ())
    }

    /// What the project at `path` there has unsaved in all its workspaces, reviewed
    /// there to close it by; `None` when the machine's code-code is too old to review.
    pub async fn review_close(&self, path: PathBuf) -> anyhow::Result<Option<RemoteCloseReview>> {
        if !self.validates_threads().await? {
            return Ok(None);
        }
        match self.ask_in_time(self.request(Request::ReviewClose { path })).await? {
            Response::CloseReview(review) => Ok(Some(review)),
            _ => anyhow::bail!("Unexpected answer to a review"),
        }
    }

    /// Close the project the review `review` reviewed there, as `how` says.
    pub async fn close_reviewed(&self, review: u64, how: ReviewedClose) -> anyhow::Result<()> {
        self.ensure_validated("close a project as reviewed").await?;
        Self::ask(self.request(Request::CloseReviewed { review, how })).await.map(drop)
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

    /// Show in `copy` the workspace it is the copy of there, kept up to date from now
    /// on; a thread's only from a machine that checks where the thread works.
    pub(crate) fn attach(self: &Rc<Self>, copy: &Model<Replica>) -> LocalFuture<anyhow::Result<()>> {
        copy.update(|copy| copy.reconnect(self.clone()));
        let (host, copy, generation) = (self.clone(), copy.clone(), copy.read().generation());
        Box::pin(async move {
            let result = host.start_attach(&copy, generation).await;
            if let Err(error) = &result && copy.read().generation() == generation {
                copy.update(|copy| copy.go_offline(format!("{error:#}")));
                host.events.emit(Event::WorkspaceChanged(copy.read().id()));
            }
            result
        })
    }

    async fn start_attach(&self, copy: &Model<Replica>, generation: u64) -> anyhow::Result<()> {
        if *copy.read().of() != CopyOf::Project {
            self.ensure_validated("show a chat thread's workspace").await?;
        }
        anyhow::ensure!(copy.read().generation() == generation, "The workspace was disconnected");
        let answer = self.request_attach(copy)?;
        self.ask_in_time(answer).await.map(|_| ())
    }

    /// Ask for the workspace `copy` is the copy of; the answer fills the copy as soon
    /// as it arrives. A thread's is asked as of the revision the copy was found at.
    fn request_attach(&self, copy: &Model<Replica>) -> anyhow::Result<Answer> {
        let (path, asked) = (copy.read().path().to_path_buf(), copy.read().of().clone());
        let request = match &asked {
            CopyOf::Project => Request::Attach { path },
            CopyOf::Thread(Some(target)) => Request::AttachThread { project_path: path, thread_id: target.thread.clone(), expected_revision: Some(target.revision) },
            CopyOf::Thread(None) => anyhow::bail!("No thread of the chat works in this workspace any more"),
        };
        Ok(self.request_then(request, Then::Attach(Attachment::of(copy), asked)))
    }

    /// Stop showing in `copy` the workspace it was attached to.
    pub(crate) fn detach(&self, copy: &Model<Replica>) {
        let workspace = copy.read().remote_id();
        copy.update(Replica::disconnect);
        if let Some(workspace) = workspace {
            self.release(workspace, Some(copy));
        }
    }

    /// Detach the workspace the other machine knows as `workspace` once, for `copy`, if
    /// it was attached for a copy still here: the machine goes on sending it while
    /// another attach of it holds.
    fn release(&self, workspace: WorkspaceId, copy: Option<&Model<Replica>>) {
        {
            let mut workspaces = self.workspaces.borrow_mut();
            if let (Some(copies), Some(copy)) = (workspaces.get_mut(&workspace), copy) {
                copies.retain(|kept| kept.upgrade().is_some_and(|kept| kept != *copy));
                if copies.is_empty() {
                    workspaces.remove(&workspace);
                }
            }
        }
        drop(self.request(Request::Detach { workspace }));
    }

    /// Run MCP tool `name` there.
    pub async fn call_tool(&self, name: String, args: Value) -> anyhow::Result<Value> {
        match Self::ask(self.request(Request::Tool { name, args })).await? {
            Response::Tool(value) => Ok(value),
            _ => anyhow::bail!("Unexpected answer to a tool call"),
        }
    }

    /// Run MCP tool `name` there, on the workspace the thread of `target` of the chat of
    /// the project at `path` works in, while it still works there at that revision.
    pub async fn call_thread_tool(&self, path: PathBuf, target: ThreadTarget, name: String, args: Value) -> anyhow::Result<Value> {
        self.ensure_validated("run a tool in a chat thread's workspace").await?;
        let ThreadTarget { thread, revision } = target;
        let answer = self.request(Request::ThreadTool { project_path: path, thread_id: thread, name, args, expected_revision: Some(revision) });
        match Self::ask(answer).await? {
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

    /// The workspaces a new thread of the chat of the project at `path` there can work
    /// in, as the project's plugin there offers them now; `None` when code-code there is
    /// too old to list them.
    pub async fn thread_choices(&self, path: PathBuf) -> anyhow::Result<Option<ThreadChoices>> {
        if !self.validates_threads().await? {
            return Ok(None);
        }
        let answer = self.request(Request::ThreadChoices { project_path: path });
        match Self::ask(answer).await? {
            Response::ThreadChoices(choices) => Ok(Some(choices)),
            _ => anyhow::bail!("Unexpected answer to a thread's choices"),
        }
    }

    /// The workspace of a person's new thread of the chat of the project at `path`
    /// there, of the choice `choice`, set up there with `values` of its form.
    pub async fn configure_thread(&self, path: PathBuf, choice: String, values: FormValues) -> anyhow::Result<PreparedThread> {
        self.ensure_validated("set up a thread's workspace").await?;
        let answer = self.request(Request::ConfigureThread { project_path: path, choice, values });
        match Self::ask(answer).await? {
            Response::PreparedThread(prepared) => Ok(prepared),
            _ => anyhow::bail!("Unexpected answer to a thread's workspace"),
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
    pub(crate) fn send(&self, copy: &Model<Replica>, mut command: WorkspaceCommand) -> Pending {
        let Some(workspace) = copy.read().remote_id() else {
            return Box::pin(std::future::ready(Err(anyhow::anyhow!("Not connected to {}", self.machine))));
        };
        let tab = self.protocol.get().filter(|v| *v >= protocol::PRIVATE_EDITORS)
            .and_then(|_| copy.update(|replica| replica.tab_gesture(&mut command)));
        let answer = match command {
            command if let Some(serial) = tab => {
                self.request_then(Request::Command { workspace, command }, Then::Tab(Attachment::of(copy), serial))
            }
            WorkspaceCommand::SetDocumentText { id, text } => {
                let TextEdit { base, delta } = copy.update(|copy| copy.edit(id, text));
                self.request_then(Request::EditDocument { workspace, id, base, delta }, Then::Edit(Attachment::of(copy), id))
            }
            WorkspaceCommand::OpenFile { .. } | WorkspaceCommand::OpenAt { .. } | WorkspaceCommand::OpenUri { .. }
            | WorkspaceCommand::OpenDiff { .. } | WorkspaceCommand::NewTerminalTab | WorkspaceCommand::ToggleTerminalPanel => {
                // A slow command may already have run on the server. Keep waiting
                // for its reply without retrying it or opening a second shell.
                let attachment = Attachment::of(copy);
                let events = self.events.clone();
                let timer = runtime::spawn(async move {
                    runtime::sleep(OPEN_DELAY).await;
                    if let Some(copy) = attachment.upgrade() {
                        copy.update(Replica::open_delayed);
                        events.emit(Event::WorkspaceChanged(copy.read().id()));
                    }
                });
                self.request_then(Request::Command { workspace, command }, Then::Opening(Attachment::of(copy), timer))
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

    fn on_message(self: &Rc<Self>, message: ServerMessage) {
        match message {
            ServerMessage::Welcome { version, frontend, computer, home, protocol, openings, forms, .. } => {
                *self.mismatch.borrow_mut() = protocol::mismatch(&version, protocol);
                self.protocol.set(protocol);
                self.frontend.set(Some(frontend));
                *self.computer.borrow_mut() = Some(computer).filter(|computer| !computer.is_empty());
                *self.home.borrow_mut() = home;
                *self.openings.borrow_mut() = openings;
                *self.forms.borrow_mut() = forms;
                self.welcoming.close();
                self.events.emit(Event::ProjectsChanged);
            }
            ServerMessage::Response { id, result } => self.on_response(id, result),
            ServerMessage::Update { workspace, update } => {
                let workspace_changed = update.changes_more_than_the_screens();
                let screened = update.screened_terminals();
                let copies = self.copies(workspace);
                let count = copies.len();
                for (copy, update) in copies.into_iter().zip(std::iter::repeat_n(*update, count)) {
                    let applied = copy.update(|copy| copy.apply(update));
                    let local = copy.read().id();
                    if applied.is_err() {
                        self.resync(&copy);
                    }
                    if workspace_changed || applied.is_err() {
                        self.events.emit(Event::WorkspaceChanged(local));
                    }
                    for terminal in &screened {
                        self.events.emit(Event::TerminalChanged { workspace: local, terminal: *terminal });
                    }
                }
            }
            ServerMessage::DiskChanged { workspace, structure } => {
                for copy in self.copies(workspace) {
                    self.events.emit(Event::DiskChanged { workspace: copy.read().id(), structure });
                }
            }
            ServerMessage::Closed { workspace } => {
                for copy in self.copies(workspace) {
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
            ServerMessage::TerminalFrame { .. } | ServerMessage::Navigate { .. } => {}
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
                if let Some(copy) = self.copies(workspace).first() {
                    self.events.emit(Event::Error { workspace: Some(copy.read().id()), title, message });
                }
            }
        }
    }

    /// The other machine answered request `id`: the answer does here what the request
    /// said it would, then goes to whoever waits for it.
    fn on_response(self: &Rc<Self>, id: u64, result: Result<Response, String>) {
        let Some(PendingRequest { reply, then }) = self.pending.borrow_mut().remove(&id) else {
            return;
        };
        match then {
            Some(Then::Attach(copy, asked)) => match copy.upgrade() {
                Some(copy) => self.on_attached(&copy, &asked, &result),
                None => {
                    if let Ok(Response::Attached { workspace, .. }) = &result {
                        self.release(*workspace, None);
                    }
                }
            },
            Some(Then::OpenTunnel(to)) => self.on_tunnel_opened(to, &result),
            Some(Then::OpenChat(to)) => {
                if let Ok(Response::Chat { chat }) = &result {
                    self.route_chat(*chat, to);
                }
            }
            Some(Then::Edit(copy, id)) => {
                if let Some(copy) = copy.upgrade() {
                    self.on_edit_answered(&copy, id, &result);
                }
            }
            Some(Then::Tab(copy, serial)) => {
                if let Some(copy) = copy.upgrade() {
                    copy.update(|copy| copy.tab_answered(serial, result.is_err()));
                    self.events.emit(Event::WorkspaceChanged(copy.read().id()));
                }
            }
            Some(Then::Opening(copy, timer)) => {
                if timer.is_finished() && let Some(copy) = copy.upgrade() {
                    copy.update(Replica::delayed_open_answered);
                    self.events.emit(Event::WorkspaceChanged(copy.read().id()));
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

    /// The other machine answered an attach of `copy` as `asked`: the copy shows that
    /// workspace from now on, unless it no longer attaches as it asked, or the answer is
    /// of another revision: then it lets go of it and attaches again as it is now.
    fn on_attached(&self, copy: &Model<Replica>, asked: &CopyOf, result: &Result<Response, String>) {
        match result {
            Ok(Response::Attached { workspace, revision }) => {
                let answered = match asked {
                    CopyOf::Project => true,
                    CopyOf::Thread(target) => target.as_ref().map(|target| target.revision) == *revision,
                };
                if !answered || copy.read().of() != asked {
                    self.release(*workspace, None);
                    self.attach_again(copy);
                    return;
                }
                let before = copy.read().remote_id().filter(|before| before != workspace);
                if let Some(before) = before {
                    self.release(before, Some(copy));
                }
                let mut workspaces = self.workspaces.borrow_mut();
                let copies = workspaces.entry(*workspace).or_default();
                if !copies.iter().any(|kept| kept.upgrade().is_some_and(|kept| kept == *copy)) {
                    copies.push(copy.downgrade());
                }
                drop(workspaces);
                let restore = copy.update(|copy| {
                    copy.attached(*workspace, self.frontend.get());
                    std::mem::take(&mut copy.restore)
                });
                if !restore.paths.is_empty() && self.protocol.get() >= Some(protocol::PRIVATE_EDITORS) {
                    let command = WorkspaceCommand::RestoreFiles { paths: restore.paths, active: restore.active };
                    drop(self.request(Request::Command { workspace: *workspace, command }));
                }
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

    /// The copy no longer matches: let go of what it shows and attach it again, which
    /// sends all of it.
    fn resync(&self, copy: &Model<Replica>) {
        let Some(host) = copy.read().host().cloned() else {
            return;
        };
        self.detach(copy);
        runtime::spawn(host.attach(copy)).detach();
    }

    /// Attach `copy` again as it is now; it goes offline, saying why, when it cannot.
    fn attach_again(&self, copy: &Model<Replica>) {
        if let Err(error) = self.request_attach(copy) {
            copy.update(|copy| copy.go_offline(format!("{error:#}")));
            self.events.emit(Event::WorkspaceChanged(copy.read().id()));
        }
    }

    /// The copies of the workspace the other machine knows as `workspace`.
    fn copies(&self, workspace: WorkspaceId) -> Vec<Model<Replica>> {
        self.workspaces.borrow().get(&workspace).map(|copies| copies.iter().filter_map(WeakModel::upgrade).collect()).unwrap_or_default()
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
                Some(Then::Attach(copy, _)) => attaching.extend(copy.upgrade()),
                Some(Then::OpenTunnel(to)) => opening.push(to),
                Some(Then::Edit(copy, id)) => {
                    if let Some(copy) = copy.upgrade() {
                        copy.update(|copy| copy.edit_answered(id));
                    }
                }
                Some(Then::Opening(..) | Then::Tab(..) | Then::OpenChat(_)) | None => {}
            }
        }
        self.chats.borrow_mut().clear();
        let through_it = format!("the connection to {} ended: {reason}", self.machine);
        let tunnels: Vec<_> = self.tunnels.borrow_mut().drain().map(|(_, to)| to).chain(opening).collect();
        for to in tunnels {
            let _ = to.try_send(Incoming::Ended(Ending::because(through_it.clone())));
        }
        self.welcoming.close();
        let copies: Vec<_> = self.workspaces.borrow_mut().drain().flat_map(|(_, copies)| copies).filter_map(|weak| weak.upgrade()).collect();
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

#[cfg(test)]
mod tests {
    use std::path::{Path, PathBuf};
    use std::rc::Rc;
    use std::time::Duration;

    use code_code_core::Ide;
    use code_code_core::events::{Events, FrontendId};
    use code_code_core::ide::{ThreadBinding, ThreadCheckout};
    use code_code_core::paths;
    use code_code_core::plugin::fixture::{self, NotebookPlugin};
    use code_code_core::plugin::remote::{AgentTools, Connection, ThreadTarget};
    use code_code_core::plugin::{Plugins, Provisioning};
    use code_code_core::runtime::{self, Model};
    use code_code_core::workspace::WorkspaceState as _;
    use code_code_remote_protocol::{self as protocol, ServerMessage};
    use serde_json::Value;
    use smol::channel::{Receiver, unbounded};

    use super::Host;
    use crate::replica::{CopyOf, Replica};
    use crate::server::{Threads, own_notebook, session_in_process};
    use crate::transport::{Incoming, Transport};

    /// A notebook project open on the machine there, whose threads `t1` and `t2` share
    /// its own workspace.
    struct There {
        dir: PathBuf,
        ide: Model<Ide>,
    }

    impl There {
        fn new(name: &str) -> Self {
            let dir = std::env::temp_dir().join(format!("code-code-host-{name}-{}", std::process::id()));
            let _ = std::fs::remove_dir_all(&dir);
            std::fs::create_dir_all(&dir).unwrap();
            let dir = paths::canonical(&dir).unwrap();
            std::fs::write(dir.join(fixture::MARKER), "").unwrap();
            let ide = Ide::in_memory(Plugins::new(vec![Box::new(NotebookPlugin)], Vec::new()));
            ide.update(|ide| ide.open_project(dir.clone())).unwrap();
            Self { dir, ide }
        }

        /// The threads of the project's chat, as the chat's host there keeps them.
        fn tools(&self) -> Rc<dyn AgentTools> {
            let shared = |thread: &str| ThreadBinding { provisioning: Provisioning::ReuseOriginal, ..own_notebook(thread, &self.dir) };
            Rc::new(Threads(vec![shared("t1"), shared("t2")]))
        }

        /// A connection to a session of the machine there, in this process.
        fn connected(&self) -> Rc<Host> {
            self.connected_with(self.tools())
        }

        fn connected_with(&self, tools: Rc<dyn AgentTools>) -> Rc<Host> {
            let (to_session, from_session) = session_in_process(&self.ide, tools);
            let _ = to_session.try_send(protocol::hello());
            let (out, outgoing) = unbounded::<Value>();
            let (to_host, incoming) = unbounded::<Incoming>();
            runtime::spawn(async move {
                while let Ok(message) = outgoing.recv().await {
                    if to_session.send(message).await.is_err() {
                        break;
                    }
                }
            })
            .detach();
            runtime::spawn(async move {
                while let Ok(message) = from_session.recv().await {
                    if to_host.send(Incoming::Message(message)).await.is_err() {
                        break;
                    }
                }
            })
            .detach();
            Host::start_with("box", out, incoming, Transport::InProcess, Events::default())
        }

        /// A copy here of the workspace thread `thread` works in there, at `revision`.
        fn copy_of(&self, thread: &str, revision: u64) -> Model<Replica> {
            Model::new(Replica::new("box", self.dir.clone(), CopyOf::Thread(Some(ThreadTarget { thread: thread.into(), revision }))))
        }

        /// Change a file of the project there, unsaved.
        fn edit(&self, name: &str) -> PathBuf {
            let file = self.dir.join(name);
            std::fs::write(&file, "saved").unwrap();
            let workspace = self.ide.update(|ide| ide.loaded_workspace(0)).unwrap();
            workspace.update(|w| w.write_file(&file, "unsaved".into(), false, FrontendId::next())).unwrap();
            file
        }
    }

    impl Drop for There {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.dir);
        }
    }

    /// Whether `copy` shows the document at `path`, once the machine sent it, waiting
    /// a while for it.
    fn shows(copy: &Model<Replica>, path: &Path) -> bool {
        runtime::block_on(async {
            for _ in 0..100 {
                if copy.read().docs().iter().any(|doc| doc.path == path) {
                    return true;
                }
                runtime::sleep(Duration::from_millis(10)).await;
            }
            false
        })
    }

    #[test]
    fn slow_file_and_terminal_opens_show_the_wait_until_the_last_answer() {
        use code_code_core::events::WorkspaceId;
        use code_code_core::workspace::{Command, Reply};
        use code_code_remote_protocol::{Response, WorkspaceData};

        let (out, outgoing) = unbounded();
        let (_to_host, incoming) = unbounded();
        let host = Host::start_with("box", out, incoming, Transport::InProcess, Events::default());
        let copy = Model::new(Replica::new("box", "app".into(), CopyOf::Project));
        copy.update(|copy| {
            copy.reconnect(host.clone());
            copy.attached(WorkspaceId::next(), Some(FrontendId::next()));
        });
        let status = |message: &str| {
            let data = WorkspaceData { status: message.into(), ..WorkspaceData::default() };
            copy.update(|copy| copy.apply(data.update_from(&WorkspaceData::default(), &Default::default()))).unwrap();
        };
        status("Stopped");
        let events = host.events.subscribe();
        let quick_id = host.next_request.get();
        let quick = host.send(&copy, Command::NewTerminalTab);
        host.on_response(quick_id, Ok(Response::Reply(Reply::Done)));
        runtime::block_on(quick).unwrap();
        outgoing.try_recv().unwrap();

        let file_id = host.next_request.get();
        let file = host.send(&copy, Command::OpenFile { path: "lib.rs".into(), focus: false });
        let terminal_id = host.next_request.get();
        let terminal = host.send(&copy, Command::NewTerminalTab);
        assert_eq!(copy.read().status(), "Stopped");
        runtime::block_on(async {
            let both_delayed = async {
                events.recv().await.unwrap();
                events.recv().await.unwrap();
            };
            let timeout = async {
                runtime::sleep(super::OPEN_DELAY * 3).await;
                panic!("no waiting message");
            };
            smol::future::or(both_delayed, timeout).await;
        });
        assert_eq!(copy.read().status(), "Waiting for the remote workspace...");
        assert_eq!(outgoing.len(), 2, "a delayed command was sent again");
        host.on_response(terminal_id, Ok(Response::Reply(Reply::Done)));
        runtime::block_on(terminal).unwrap();
        status("Ready");
        assert_eq!(copy.read().status(), "Waiting for the remote workspace...");
        host.on_response(file_id, Ok(Response::Reply(Reply::Done)));
        runtime::block_on(file).unwrap();
        assert_eq!(copy.read().status(), "Ready");
    }

    #[test]
    fn copies_attached_to_one_workspace_there_follow_it_until_the_last_lets_go() {
        let there = There::new("shared");
        let host = there.connected();
        let (one, two) = (there.copy_of("t1", 1), there.copy_of("t2", 1));
        runtime::block_on(host.attach(&one)).unwrap();
        runtime::block_on(host.attach(&two)).unwrap();
        assert_eq!(one.read().remote_id(), two.read().remote_id(), "the threads share the project's workspace there");

        let first = there.edit("first.txt");
        let open = |copy: &Model<Replica>, path: &Path| {
            runtime::block_on(host.send(copy, super::WorkspaceCommand::OpenFile { path: path.into(), focus: false })).unwrap();
        };
        open(&one, &first);
        assert!(shows(&one, &first) && shows(&two, &first), "a copy missed a change");
        assert_eq!(two.read().docs()[0].text(), Some("unsaved"));
        host.detach(&one);
        assert!(runtime::block_on(host.send(&one, super::WorkspaceCommand::SaveAll)).is_err());
        assert_eq!(std::fs::read_to_string(&first).unwrap(), "saved");
        let second = there.edit("second.txt");
        open(&two, &second);
        assert!(shows(&two, &second), "letting go of one copy stopped the other");
        assert!(!shows(&one, &second), "a copy let go of still followed");
    }

    #[test]
    fn tabs_are_private_and_closing_requires_no_server_turn() {
        use super::WorkspaceCommand as Command;
        use code_code_core::workspace::Unsaved;

        let there = There::new("private");
        let (a, b) = (there.connected(), there.connected());
        let (one, two) = (there.copy_of("t1", 1), there.copy_of("t2", 1));
        runtime::block_on(a.attach(&one)).unwrap();
        runtime::block_on(b.attach(&two)).unwrap();
        let host = there.ide.update(|ide| ide.loaded_workspace(0)).unwrap();
        let path = there.dir.join("buffer.txt");
        std::fs::write(&path, "original").unwrap();
        let open = Command::OpenFile { path: path.clone(), focus: true };
        runtime::block_on(a.send(&one, open.clone())).unwrap();
        runtime::block_on(b.send(&two, Command::SetStatus { status: "barrier".into() })).unwrap();
        assert!(host.read().docs().is_empty() && two.read().docs().is_empty());
        runtime::block_on(b.send(&two, open)).unwrap();
        let id = one.read().docs()[0].id();
        assert_eq!(two.read().docs()[0].id(), id);
        let closing = a.send(&one, Command::CloseDocument { id, unsaved: Unsaved::Keep });
        assert!(one.read().docs().is_empty(), "close waited for the server");
        assert!(two.read().document(id).is_some());
        runtime::block_on(closing).unwrap();
        runtime::block_on(b.send(&two, Command::SetDocumentText { id, text: "shared".into() })).unwrap();
        assert_eq!(host.read().file_text(&path).unwrap(), ("shared".into(), true));
        assert!(one.read().docs().is_empty());
        assert!(host.read().docs().is_empty());
    }

    #[test]
    fn a_concurrent_edit_restores_a_locally_closed_tab_without_losing_text() {
        use super::WorkspaceCommand as Command;
        use code_code_core::events::FrontendId;
        use code_code_core::workspace::Unsaved;

        let there = There::new("tab-conflict");
        let host = there.connected();
        let copy = there.copy_of("t1", 1);
        runtime::block_on(host.attach(&copy)).unwrap();
        let path = there.dir.join("file.txt");
        std::fs::write(&path, "original").unwrap();
        runtime::block_on(host.send(&copy, Command::OpenFile { path: path.clone(), focus: true })).unwrap();
        let id = copy.read().docs()[0].id();
        let server = there.ide.update(|ide| ide.loaded_workspace(0)).unwrap();
        server.update(|w| w.set_document_text(id, "changed elsewhere".into(), FrontendId::next()));
        let close = host.send(&copy, Command::CloseDocument { id, unsaved: Unsaved::Keep });
        assert!(copy.read().docs().is_empty());
        assert!(runtime::block_on(close).is_err());
        assert_eq!(copy.read().document(id).unwrap().text(), Some("changed elsewhere"));
        let version = copy.read().document(id).unwrap().changes().version();
        let close = host.send(&copy, Command::CloseDocument { id, unsaved: Unsaved::Discard { version } });
        assert!(copy.read().docs().is_empty());
        runtime::block_on(close).unwrap();
        assert_eq!(std::fs::read_to_string(path).unwrap(), "original");
    }

    #[test]
    fn rapid_tab_changes_keep_their_targets_and_restore_only_surviving_files() {
        use super::WorkspaceCommand as Command;
        use code_code_core::workspace::Unsaved;

        let there = There::new("rapid-tabs");
        let host = there.connected();
        let copy = there.copy_of("t1", 1);
        runtime::block_on(host.attach(&copy)).unwrap();
        let paths = ["a.txt", "b.txt", "c.txt"].map(|file| there.dir.join(file));
        for path in &paths {
            std::fs::write(path, "original").unwrap();
            runtime::block_on(host.send(&copy, Command::OpenFile { path: path.clone(), focus: true })).unwrap();
        }
        let [a, b, c] = std::array::from_fn(|ix| copy.read().docs()[ix].id());
        let moving = host.send(&copy, Command::MoveDocument { from: 2, to: 0 });
        let switching = host.send(&copy, Command::ActivateDocument { ix: 1, focus: true });
        assert_eq!(copy.read().docs().active().unwrap().id(), a);
        let first = host.send(&copy, Command::CloseDocument { id: a, unsaved: Unsaved::Keep });
        assert_eq!(copy.read().docs().active().unwrap().id(), b);
        let second = host.send(&copy, Command::CloseDocument { id: b, unsaved: Unsaved::Keep });
        assert_eq!(copy.read().docs().len(), 1);
        assert_eq!(copy.read().docs().active().unwrap().id(), c);
        for pending in [moving, switching, first, second] {
            runtime::block_on(pending).unwrap();
        }
        assert_eq!(copy.read().saved_tabs().paths, [paths[2].clone()]);
        host.detach(&copy);
        runtime::block_on(host.attach(&copy)).unwrap();
        runtime::block_on(host.send(&copy, Command::SetStatus { status: "barrier".into() })).unwrap();
        assert_eq!(copy.read().docs().len(), 1);
        assert_eq!(copy.read().docs().active().unwrap().path, paths[2]);
    }

    #[test]
    fn two_clients_edit_different_checkouts_of_one_project() {
        let there = There::new("checkouts");
        let git = |args: &[&str]| {
            let output = std::process::Command::new("git").current_dir(&there.dir)
                .args(["-c", "user.name=Test", "-c", "user.email=test@example.com"]).args(args).output().unwrap();
            assert!(output.status.success(), "git {args:?}: {}", String::from_utf8_lossy(&output.stderr));
        };
        git(&["init", "-q", "-b", "main"]);
        std::fs::write(there.dir.join("note.txt"), "original").unwrap();
        git(&["add", "-A"]);
        git(&["commit", "-q", "-m", "first"]);
        let checkout = |name: &str| {
            git(&["worktree", "add", "-q", "-b", name, name]);
            let worktree = there.dir.join(name);
            ThreadBinding {
                provisioning: Provisioning::MappedCheckout,
                choice: "worktree".into(),
                cwd: worktree.clone(),
                checkout: Some(ThreadCheckout { name: name.into(), worktree, branch: name.into(), base_branch: "main".into(), base_oid: String::new() }),
                ..own_notebook(name, &there.dir)
            }
        };
        let tools = Rc::new(Threads(vec![checkout("one"), checkout("two")]));
        let open = |name: &str| {
            let host = there.connected_with(tools.clone());
            let copy = there.copy_of(name, 1);
            runtime::block_on(host.attach(&copy)).unwrap();
            let path = there.dir.join(name).join("note.txt");
            runtime::block_on(host.send(&copy, super::WorkspaceCommand::OpenFile { path: path.clone(), focus: true })).unwrap();
            assert!(shows(&copy, &path));
            (host, copy)
        };
        let clients = [open("one"), open("two")];
        assert_ne!(clients[0].1.read().remote_id(), clients[1].1.read().remote_id());
        for ((host, copy), name) in clients.iter().zip(["one", "two"]) {
            let id = copy.read().docs()[0].id();
            runtime::block_on(host.send(copy, super::WorkspaceCommand::SetDocumentText { id, text: name.into() })).unwrap();
            runtime::block_on(host.send(copy, super::WorkspaceCommand::SaveAll)).unwrap();
        }
        for name in ["one", "two"] {
            assert_eq!(std::fs::read_to_string(there.dir.join(name).join("note.txt")).unwrap(), name);
        }
        assert_eq!(std::fs::read_to_string(there.dir.join("note.txt")).unwrap(), "original");
        assert_eq!(there.ide.read().selected_thread(), None);
    }

    #[test]
    fn a_thread_is_attached_only_where_it_works_as_the_copy_still_asks() {
        let there = There::new("moved");
        let host = there.connected();
        let moved = runtime::block_on(host.attach(&there.copy_of("t1", 2))).unwrap_err();
        assert!(format!("{moved:#}").contains("works elsewhere since"), "{moved:#}");

        let late = there.copy_of("t1", 1);
        let answer = host.request_attach(&late).unwrap();
        late.update(|copy| copy.retarget(None));
        runtime::block_on(Host::ask(answer)).unwrap();
        assert!(matches!(late.read().connection(), Connection::Offline(reason) if reason.contains("No thread")), "{:?}", late.read().connection());
        assert!(host.workspaces.borrow().is_empty(), "an answer for what the copy no longer asks was kept");
    }

    #[test]
    fn a_late_attachment_cannot_replace_the_new_connection() {
        let there = There::new("reconnect");
        let (old, new) = (there.connected(), there.connected());
        let copy = there.copy_of("t1", 1);
        let late = old.request_attach(&copy).unwrap();
        old.detach(&copy);
        let connecting = new.attach(&copy);
        assert!(runtime::block_on(new.send(&copy, super::WorkspaceCommand::SaveAll)).is_err());
        runtime::block_on(connecting).unwrap();
        runtime::block_on(Host::ask(late)).unwrap();
        assert!(old.workspaces.borrow().is_empty());
        assert!(Rc::ptr_eq(copy.read().host().unwrap(), &new));
        let path = there.edit("current.txt");
        runtime::block_on(new.send(&copy, super::WorkspaceCommand::OpenFile { path: path.clone(), focus: true })).unwrap();
        assert!(shows(&copy, &path));
        assert_eq!(copy.read().docs()[0].text(), Some("unsaved"));
    }

    #[test]
    fn losing_the_writer_fails_pending_calls_even_if_the_reader_stays_open() {
        let (out, outgoing) = unbounded();
        let (_to_host, incoming) = unbounded();
        let host = Host::start_with("box", out, incoming, Transport::InProcess, Events::default());
        let first = host.request(protocol::Request::WatchProjects);
        drop(outgoing);
        let second = host.request(protocol::Request::WatchMachines);
        assert!(first.try_recv().unwrap().is_err());
        assert!(second.try_recv().unwrap().is_err());
        assert!(host.pending.borrow().is_empty());
        assert!(host.has_ended());
    }

    #[test]
    fn cancelled_openers_release_late_chat_and_tunnel_routes() {
        let (out, outgoing) = unbounded();
        let (_to_host, incoming) = unbounded();
        let host = Host::start_with("box", out, incoming, Transport::InProcess, Events::default());
        runtime::block_on(async {
            let close = async {
                let mut opening = Box::pin(host.open_chat());
                assert!(smol::future::poll_once(&mut opening).await.is_none());
                let request = outgoing.recv().await.unwrap();
                drop(opening);
                host.on_response(protocol::request_id(&request).unwrap(), Ok(protocol::Response::Chat { chat: 7 }));
                assert_eq!(outgoing.recv().await.unwrap(), protocol::close_chat(7));
                assert!(host.chats.borrow().is_empty());

                let nested = Host::connect_through(&host, "box/child", "child", Events::default());
                let request = outgoing.recv().await.unwrap();
                drop(nested);
                host.on_response(protocol::request_id(&request).unwrap(), Ok(protocol::Response::Tunnel { tunnel: 8 }));
                assert_eq!(outgoing.recv().await.unwrap(), protocol::close_tunnel(8));
                assert!(host.tunnels.borrow().is_empty());
            };
            let timeout = async {
                runtime::sleep(Duration::from_secs(2)).await;
                panic!("the remote route was never released");
            };
            smol::future::or(close, timeout).await;
        });
    }

    #[test]
    fn a_silent_online_transport_is_retired_when_opening_a_chat_times_out() {
        let (out, _outgoing) = unbounded::<Value>();
        let (_to_host, incoming) = unbounded::<Incoming>();
        let host = Host::start_with("box", out, incoming, Transport::InProcess, Events::default());
        host.frontend.set(Some(FrontendId::next()));
        let answer = host.request(protocol::Request::OpenChat);
        let error = runtime::block_on(host.ask_with_timeout(answer, Duration::from_millis(5))).unwrap_err();
        assert!(error.to_string().contains("stopped answering"), "{error:#}");
        assert!(matches!(host.connection(), Connection::Offline(_)));
        assert!(host.pending.borrow().is_empty());
    }

    #[test]
    fn a_lost_transport_detaches_the_chat_even_without_an_end_message() {
        let (out, outgoing) = unbounded::<Value>();
        let (to_host, incoming) = unbounded::<Incoming>();
        let host = Host::start_with("box", out, incoming, Transport::InProcess, Events::default());
        runtime::block_on(async {
            let accept = async {
                let message = outgoing.recv().await.unwrap();
                let id = protocol::request_id(&message).unwrap();
                let reply = ServerMessage::Response { id, result: Ok(protocol::Response::Chat { chat: 7 }) };
                to_host.try_send(Incoming::Message(protocol::encode(&reply).unwrap())).unwrap();
            };
            let (link, ()) = smol::future::zip(host.open_chat(), accept).await;
            let link = link.unwrap();
            drop(to_host);
            let closed = async { link.receive.recv().await.is_err() };
            let late = async {
                runtime::sleep(Duration::from_secs(1)).await;
                false
            };
            assert!(smol::future::or(closed, late).await);
            assert!(matches!(host.connection(), Connection::Offline(_)));
            assert!(host.chats.borrow().is_empty());
        });
    }

    #[test]
    fn an_older_code_code_is_asked_nothing_of_a_threads_workspace() {
        let there = There::new("older");
        let (out, outgoing) = unbounded::<Value>();
        let (to_host, incoming) = unbounded::<Incoming>();
        let host = Host::start_with("box", out, incoming, Transport::InProcess, Events::default());
        let welcome = ServerMessage::Welcome {
            version: "0.0.25".into(),
            frontend: FrontendId::next(),
            computer: String::new(),
            home: None,
            protocol: Some(1),
            openings: Vec::new(),
            forms: Vec::new(),
            looks: Vec::new(),
        };
        to_host.try_send(Incoming::Message(serde_json::to_value(welcome).unwrap())).unwrap();

        let refused = runtime::block_on(host.attach(&there.copy_of("t1", 1))).unwrap_err();
        assert!(format!("{refused:#}").contains("too old"), "{refused:#}");
        assert!(nothing_sent(&outgoing), "the older code-code was asked");
    }

    /// Whether nothing was sent through `outgoing`.
    fn nothing_sent(outgoing: &Receiver<Value>) -> bool {
        outgoing.try_recv().is_err()
    }
}
