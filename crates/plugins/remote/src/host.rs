//! A connection to code-code on another machine, over ssh ([`connect`](crate::connect)),
//! with the protocol's messages on its stdin and stdout; or, to a machine another
//! machine added, through a tunnel of that machine's code-code, which reaches it; or, for a
//! UI, straight to this machine's own code-code, which it serves its window.
//! It attaches the remote workspaces this engine shows, keeps their copies up to
//! date, passes on the commands its frontends send them, and follows the machine's
//! lists of projects and of machines, and how busy it is, for a machine added here or
//! there. It also carries this engine's chats with the agent-chat host there.

mod attachments;
mod routes;
mod sent_tests;
#[cfg(test)]
mod tests;
mod window;

use std::cell::{Cell, OnceCell, RefCell};
use std::collections::HashMap;
use std::path::PathBuf;
use std::rc::Rc;
use std::time::Duration;

use code_code_core::chat::ChatLink;
use code_code_core::events::{DocumentId, Event, Events, WorkspaceId};
use code_code_core::machine_name::{HERE, label};
use code_code_core::plugin::remote::{Caller, Callers, Connection, Dismissal, LoadRefresh, MachineLoad, RemoteCloseReview, RemoteProjectInfo, ReviewedClose, TestsHeard, Window};
use code_code_core::runtime::{self, WeakModel};
use code_code_remote_protocol::calls::{self, Call, Wait};
use code_code_remote_protocol::{self as protocol, ClientMessage, Peer, Request, Response, ServerMessage, THREADS, Welcome};
use serde_json::Value;
use smol::channel::{Receiver, Sender, bounded, unbounded};

use crate::askpass::{Askpass, KnownPasswords};
use crate::connect::{Ending, Ssh};
use crate::forward::{local_port, wait_for_port};
use crate::replica::{CopyOf, Replica};
use crate::transport::{Incoming, SshConnection, SshLink, Transport, TunnelLink, spawn_connection, spawn_local};
use attachments::Attachment;
pub(crate) use attachments::{keep_attached, retry_after};
use routes::Followed;

/// Where the answer to a request comes, or why none will.
type Answer = Receiver<Result<Response, String>>;

/// A connection to code-code on another machine.
pub struct Host {
    /// The machine's name here ([`RemoteMachine::name`](code_code_core::plugin::remote::RemoteMachine::name)):
    /// as `ssh` names it (`user@machine`, or an alias of `~/.ssh/config`), after the
    /// machines it is reached through.
    machine: String,
    /// This code-code, as it says it is there and to the machines reached through it.
    own: Caller,
    out: Sender<Value>,
    next_request: Cell<u64>,
    /// The requests the machine has not answered yet, by request id.
    pending: RefCell<HashMap<u64, PendingRequest>>,
    /// The copies of the attached workspaces, by the ids the other machine gave them:
    /// one each, unless copies of different places there were attached to what turned
    /// out to be one workspace, which then all take its changes. The machine sends a
    /// workspace's changes until each attach of it was detached.
    workspaces: RefCell<HashMap<WorkspaceId, Vec<WeakModel<Replica>>>>,
    /// What the machine said of itself, and who this one is to it, once it did.
    welcome: OnceCell<Welcome>,
    /// Closed once the machine said who it is, or the connection ended: what waits for
    /// that ([`Self::peer`]) waits on it.
    welcoming: Sender<()>,
    welcomed: Receiver<()>,
    /// Why the connection ended, once it has.
    ended: RefCell<Option<Ending>>,
    /// Whether the user ended it ([`Self::disconnect`]).
    disconnected: Cell<bool>,
    /// Why the machine ended it, when it did.
    dismissed: Cell<Option<Dismissal>>,
    /// Closed once the connection ended: what waits for that ([`Self::end_of_connection`])
    /// waits on it.
    ending: Sender<()>,
    over: Receiver<()>,
    /// Where the machine's list of projects goes each time it changes, while this
    /// connection follows it.
    projects: Followed<Vec<RemoteProjectInfo>>,
    /// Where the names of the machines it added go each time they change, while this
    /// connection follows them.
    machines: Followed<Vec<String>>,
    /// Where it goes that the machine removed this one, while this connection follows that.
    removals: Followed<()>,
    /// Whether the machine was asked to say who connects to it.
    watches_callers: Cell<bool>,
    /// Who connects to the machine, as it last said.
    callers: RefCell<Option<Callers>>,
    /// Whether the machine was asked to say whether it is a test machine.
    watches_test_machine: Cell<bool>,
    /// Whether the machine is a test machine, as it last said.
    test_machine: Cell<Option<bool>>,
    /// Whether the machine was asked to say how busy it is.
    watches_load: Cell<bool>,
    /// How busy the machine is, as it last said.
    load: Cell<Option<MachineLoad>>,
    /// The last time the user asked it to measure itself again.
    load_refresh: Cell<Option<LoadRefresh>>,
    /// The tunnels through this machine that are open, by their id there: where what
    /// comes through each goes.
    tunnels: RefCell<HashMap<u64, TunnelRoute>>,
    /// The chats with the agent-chat host there that are open, by their id there:
    /// where the frames the host says go.
    chats: RefCell<HashMap<u64, Sender<String>>>,
    /// What the next tests sent there are called.
    next_tests: Cell<u64>,
    /// The tests that run there for this engine: where what the machine says of each goes.
    tests: RefCell<HashMap<u64, Sender<TestsHeard>>>,
    /// This engine's window, for the code-code of this machine to ask things of.
    window: RefCell<Option<Rc<dyn Window>>>,
    /// Where this engine tells its frontends what changed.
    events: Events,
    transport: Transport,
}

/// Where what comes through a tunnel goes.
struct TunnelRoute {
    /// What the machine at its other end says, then why the tunnel ended.
    to: Sender<Incoming>,
    /// That machine's name here.
    machine: String,
    /// Whether the user declined a question `ssh` asked there to reach it.
    declined: Rc<Cell<bool>>,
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
    OpenTunnel(TunnelRoute),
    /// A request that opens a chat: where the frames the host says go.
    OpenChat(ChatLink),
    /// An edit of a document's text: the copy that shows the document unsaved until
    /// the edit is answered.
    Edit(Attachment, DocumentId),
    Tab(Attachment, u64),
    /// Dropping the timer on a quick reply cancels the waiting message.
    Waiting(Attachment, runtime::Task<()>),
}

impl Host {
    /// Connect to code-code on `machine` as `own`, running `program` there; `known` answers ssh
    /// before the user is asked. The connection may still fail: requests then fail, and
    /// attached workspaces go offline.
    pub(crate) fn connect(own: &Caller, machine: &str, program: &str, known: KnownPasswords, events: Events) -> Rc<Self> {
        let asking = events.clone();
        let askpass = Askpass::start(machine, known, move |question| asking.emit(Event::Ask(question))).inspect_err(|error| eprintln!("ssh to {machine} cannot ask for passwords: {error}")).ok();
        let ssh_to = Ssh::new(machine, askpass.as_ref().map(Askpass::env).unwrap_or_default());
        let passwords = askpass.as_ref().map(Askpass::passwords);
        let SshConnection { out, incoming, process } = spawn_connection(ssh_to.clone(), program.to_string(), protocol::hello(own), passwords);
        let transport = Transport::Ssh(SshLink::new(ssh_to, process, askpass));
        Self::start_with(own, machine, out, incoming, transport, events)
    }

    /// Connect to the code-code of `added`, added on the machine `through` reaches,
    /// through that machine's code-code; `machine` is its name here.
    pub(crate) fn connect_through(through: &Rc<Host>, machine: &str, added: &str, events: Events) -> Rc<Self> {
        let (out, outgoing) = unbounded::<Value>();
        let (to_engine, incoming) = unbounded::<Incoming>();
        let (tunnel, declined) = (Rc::new(Cell::new(None)), Rc::new(Cell::new(false)));
        let route = TunnelRoute { to: to_engine, machine: machine.to_string(), declined: declined.clone() };
        through.open_tunnel(added, route, outgoing, tunnel.clone());
        let transport = Transport::Tunnel(TunnelLink::new(through.clone(), tunnel, declined));
        Self::start_with(&through.own, machine, out, incoming, transport, events)
    }

    /// Connect to the code-code of this machine as `own`, starting it when none runs or comes back
    /// within `patience`.
    pub(crate) fn connect_local(own: &Caller, patience: Duration, events: Events) -> Rc<Self> {
        let (out, incoming) = spawn_local(protocol::hello(own), patience);
        Self::start_with(own, HERE, out, incoming, Transport::Local, events)
    }

    /// The connection of `own` to `machine` that sends what goes to `out`, `transport` carrying it,
    /// and takes what comes from `incoming`.
    fn start_with(own: &Caller, machine: &str, out: Sender<Value>, incoming: Receiver<Incoming>, transport: Transport, events: Events) -> Rc<Self> {
        let (welcoming, welcomed) = bounded(1);
        let (ending, over) = bounded(1);
        let host = Rc::new(Self {
            machine: machine.to_string(),
            own: own.clone(),
            out,
            next_request: Cell::new(1),
            pending: RefCell::new(HashMap::new()),
            workspaces: RefCell::new(HashMap::new()),
            welcome: OnceCell::new(),
            welcoming,
            welcomed,
            ended: RefCell::new(None),
            disconnected: Cell::new(false),
            dismissed: Cell::new(None),
            ending,
            over,
            projects: Followed::new(),
            machines: Followed::new(),
            removals: Followed::new(),
            watches_callers: Cell::new(false),
            callers: RefCell::new(None),
            watches_test_machine: Cell::new(false),
            test_machine: Cell::new(None),
            watches_load: Cell::new(false),
            load: Cell::new(None),
            load_refresh: Cell::new(None),
            tunnels: RefCell::new(HashMap::new()),
            chats: RefCell::new(HashMap::new()),
            next_tests: Cell::new(1),
            tests: RefCell::new(HashMap::new()),
            window: RefCell::new(None),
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
                    host.transport.close();
                    break;
                }
                match incoming {
                    Incoming::Message(message) => {
                        let answering = protocol::response_id(&message);
                        match (protocol::decode::<ServerMessage>(message), answering) {
                            (Ok(message), _) => host.on_message(message),
                            (Err(error), Some(id)) => host.on_response(id, Err(format!("An unreadable answer: {error}"))),
                            (Err(error), None) => {
                                host.end(Ending::because(format!("An unreadable message: {error}")));
                                break;
                            }
                        }
                    }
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

    /// Wait until the connection ended.
    pub(crate) async fn end_of_connection(&self) {
        let _ = self.over.recv().await;
    }

    /// End the connection because the user disconnects from the machine, and what carries it.
    pub(crate) fn disconnect(&self) {
        self.disconnected.set(true);
        self.end(Ending::because(format!("Disconnected from {}", label(&self.machine))));
        self.transport.close();
    }

    /// Whether the connection ended by a user's choice, for only this one to make another: they
    /// disconnected, or declined to give ssh a password, or the machine's ended it there.
    pub(crate) fn stays_ended(&self) -> bool {
        self.disconnected.get() || self.dismissed.get().is_some() || self.was_declined()
    }

    /// Whether the connection ended because the user declined to give ssh a password.
    fn was_declined(&self) -> bool {
        let declined = match &self.transport {
            Transport::Ssh(link) => link.declined(),
            Transport::Tunnel(link) => link.declined(),
            Transport::Local => false,
            #[cfg(test)]
            Transport::InProcess => false,
        };
        self.has_ended() && declined
    }

    /// Why the connection ended, once it has.
    fn ended_because(&self) -> Option<String> {
        self.ended.borrow().as_ref().map(|ending| ending.reason.clone())
    }

    /// Whether the machine can be reached through this connection.
    pub(crate) fn connection(&self) -> Connection {
        if self.disconnected.get() {
            return Connection::Idle;
        }
        match (self.ended_because(), self.welcome()) {
            (Some(reason), _) => Connection::Offline(reason),
            (None, Some(_)) => Connection::Online,
            (None, None) => Connection::Connecting,
        }
    }

    /// What its code-code said of itself, once it did.
    pub(crate) fn welcome(&self) -> Option<&Welcome> {
        self.welcome.get()
    }

    /// Who connects to the machine, as it last said, while connected.
    pub(crate) fn callers(&self) -> Option<Callers> {
        self.callers.borrow().clone().filter(|_| !self.has_ended())
    }

    /// Whether the machine is a test machine, as it last said, while connected.
    pub(crate) fn is_test_machine(&self) -> Option<bool> {
        self.test_machine.get().filter(|_| !self.has_ended())
    }

    /// How busy the machine is, as it last said, while connected.
    pub(crate) fn load(&self) -> Option<MachineLoad> {
        self.load.get().filter(|_| !self.has_ended())
    }

    /// Whether the user is to see that the machine measures itself again.
    pub(crate) fn is_refreshing_load(&self) -> bool {
        self.load_refresh.get().is_some_and(|refresh| refresh.is_shown())
    }

    /// Whether its code-code speaks protocol `since`, as far as it said.
    fn speaks(&self, since: u32) -> bool {
        self.welcome().is_some_and(|welcome| welcome.peer.speaks(since))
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
                let _ = reply.try_send(Err(format!("The request could not be sent to {}: {error}", label(&self.machine))));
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

    /// What `call` asks of the machine, unless its code-code is too old to answer.
    pub(crate) async fn call<T>(&self, call: Call<T>) -> anyhow::Result<T> {
        if call.is_versioned() {
            call.ensure_spoken(self.peer().await?)?;
        }
        let wait = call.wait;
        let (request, read) = call.split();
        let answer = self.request(request);
        let response = match wait {
            Wait::Quick | Wait::Slow => self.ask_within(answer, wait.patience()).await?,
            Wait::Unbounded => Self::ask(answer).await?,
        };
        read(response)
    }

    /// Close the project at `path` there; one with unsaved changes only when `discard`
    /// says to throw them away, as a review there for this call finds them, when the
    /// machine reviews them.
    pub(crate) async fn close_project(&self, path: PathBuf, discard: bool) -> anyhow::Result<()> {
        if discard && let Some(review) = self.review_close(path.clone()).await? {
            return self.call(calls::close_reviewed(review.review, ReviewedClose::Discard)).await;
        }
        self.call(calls::close_project(path, discard)).await
    }

    /// What the project at `path` there has unsaved in all its workspaces, reviewed
    /// there to close it by; `None` when the machine's code-code is too old to review.
    pub(crate) async fn review_close(&self, path: PathBuf) -> anyhow::Result<Option<RemoteCloseReview>> {
        if !self.peer().await?.speaks(THREADS) {
            return Ok(None);
        }
        self.call(calls::review_close(path)).await.map(Some)
    }

    /// The machine's code-code, once it said which it is; fails when the connection
    /// ended first.
    async fn peer(&self) -> anyhow::Result<&Peer> {
        let _ = self.welcomed.recv().await;
        if let Some(reason) = self.ended_because() {
            anyhow::bail!("{reason}");
        }
        let welcome = self.welcome().ok_or_else(|| anyhow::anyhow!("Not connected to {}", label(&self.machine)))?;
        Ok(&welcome.peer)
    }

    async fn ask(answer: Answer) -> anyhow::Result<Response> {
        match answer.recv().await {
            Ok(result) => result.map_err(anyhow::Error::msg),
            Err(_) => anyhow::bail!("The connection ended"),
        }
    }

    /// The answer to a request the machine answers within `timeout`. When none comes
    /// in that time of the machine being connected, the connection ends, so that the
    /// next request connects again.
    async fn ask_within(&self, answer: Answer, timeout: Duration) -> anyhow::Result<Response> {
        let answered = async { Some(Self::ask(answer.clone()).await) };
        let late = async {
            let _ = self.welcomed.recv().await;
            runtime::sleep(timeout).await;
            None
        };
        if let Some(result) = smol::future::or(answered, late).await {
            return result;
        }
        self.end(Ending::because(format!("{} stopped answering", label(&self.machine))));
        Self::ask(answer).await
    }

    fn on_message(self: &Rc<Self>, message: ServerMessage) {
        match message {
            ServerMessage::Welcome(welcome) if matches!(self.transport, Transport::Local) && welcome.peer.mismatch().is_some() => {
                let theirs = welcome.peer.version;
                self.end(Ending::because(format!("Another build of code-code ({theirs}) still runs in the background. End it with `code-code stop`, and this one connects by itself.")));
            }
            ServerMessage::Welcome(welcome) => {
                let _ = self.welcome.set(welcome);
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
            ServerMessage::Closed { workspace, for_good } => {
                for copy in self.copies(workspace) {
                    copy.update(|copy| {
                        copy.go_offline("the project was closed there".into());
                        if for_good {
                            copy.end();
                        }
                    });
                    self.events.emit(Event::WorkspaceChanged(copy.read().id()));
                }
                self.workspaces.borrow_mut().remove(&workspace);
            }
            ServerMessage::Projects(projects) => self.projects.heard(projects),
            ServerMessage::Machines(machines) => self.machines.heard(machines),
            ServerMessage::Load(load) => {
                self.load.set(Some(load));
                self.end_load_refresh();
                self.events.emit(Event::MachineLoadChanged);
            }
            ServerMessage::Callers(callers) => {
                self.callers.borrow_mut().replace(callers);
                self.events.emit(Event::CallersChanged);
            }
            ServerMessage::TestMachine(is_one) => {
                self.test_machine.set(Some(is_one));
                self.events.emit(Event::TestMachinesChanged);
            }
            ServerMessage::TestsHeard { tests, heard } => self.on_tests_heard(tests, heard),
            ServerMessage::Dismissed(dismissal) => self.on_dismissed(dismissal),
            ServerMessage::Tunnelled { tunnel, message } => {
                if let Some(route) = self.tunnels.borrow().get(&tunnel) {
                    let _ = route.to.try_send(Incoming::Message(message));
                }
            }
            ServerMessage::TerminalFrame { .. } | ServerMessage::Navigate { .. } => {}
            ServerMessage::TunnelEnded { tunnel, reason, program_missing } => {
                if let Some(route) = self.tunnels.borrow_mut().remove(&tunnel) {
                    let _ = route.to.try_send(Incoming::Ended(Ending { reason, program_missing }));
                }
            }
            ServerMessage::TunnelAsks { tunnel, prompt, secret } => self.on_tunnel_asks(tunnel, prompt, secret),
            ServerMessage::ChatFrame { chat, frame } => {
                if let Some(to) = self.chats.borrow().get(&chat) {
                    let _ = to.try_send(frame);
                }
            }
            ServerMessage::ChatEnded { chat } => {
                self.chats.borrow_mut().remove(&chat);
            }
            ServerMessage::OpenUrl(url) => self.open_url(url),
            ServerMessage::CopyToClipboard(text) => {
                if matches!(self.transport, Transport::Local) {
                    self.events.emit(Event::CopyToClipboard(text));
                }
            }
            ServerMessage::Error { workspace, title, message } => {
                if let Some(copy) = self.copies(workspace).first() {
                    self.events.emit(Event::Error { workspace: Some(copy.read().id()), title, message });
                }
            }
            ServerMessage::Notice { title, message } => self.events.emit(Event::Error { workspace: None, title, message }),
            ServerMessage::WindowCall { call, asks } => self.on_window_call(call, asks),
            ServerMessage::Stopping => self.events.emit(Event::StopRequested),
        }
    }

    /// The machine ended the connection for what `dismissal` says.
    fn on_dismissed(&self, dismissal: Dismissal) {
        self.dismissed.set(Some(dismissal));
        self.end(Ending::because(dismissal.reason(label(&self.machine))));
        self.transport.close();
        if dismissal == Dismissal::Removed {
            self.removals.heard(());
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
            Some(Then::OpenTunnel(route)) => self.on_tunnel_opened(route, &result),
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
            Some(Then::Waiting(copy, timer)) => {
                if timer.is_finished() && let Some(copy) = copy.upgrade() {
                    copy.update(Replica::delayed_request_answered);
                    self.events.emit(Event::WorkspaceChanged(copy.read().id()));
                }
            }
            None => {}
        }
        let _ = reply.try_send(result);
    }

    /// The connection ended: requests fail and the attached workspaces go offline, until
    /// they attach again ([`keep_attached`](attachments::keep_attached)).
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
                Some(Then::OpenTunnel(route)) => opening.push(route),
                Some(Then::Edit(copy, id)) => {
                    if let Some(copy) = copy.upgrade() {
                        copy.update(|copy| copy.edit_answered(id));
                    }
                }
                Some(Then::Waiting(..) | Then::Tab(..) | Then::OpenChat(_)) | None => {}
            }
        }
        self.chats.borrow_mut().clear();
        self.tests.borrow_mut().clear();
        let through_it = format!("the connection to {} ended: {reason}", label(&self.machine));
        let tunnels: Vec<_> = self.tunnels.borrow_mut().drain().map(|(_, route)| route).chain(opening).collect();
        for route in tunnels {
            let _ = route.to.try_send(Incoming::Ended(Ending::because(through_it.clone())));
        }
        self.welcoming.close();
        self.ending.close();
        let copies: Vec<_> = self.workspaces.borrow_mut().drain().flat_map(|(_, copies)| copies).filter_map(|weak| weak.upgrade()).collect();
        for copy in copies.into_iter().chain(attaching) {
            copy.update(|copy| copy.lose_connection(reason.clone()));
            self.events.emit(Event::WorkspaceChanged(copy.read().id()));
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
