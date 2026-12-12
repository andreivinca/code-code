//! A connection to code-code on another machine, over ssh ([`connect`](crate::connect)),
//! with the protocol's messages on its stdin and stdout. It attaches the remote
//! workspaces this engine shows, keeps their copies up to date, passes on the
//! commands its frontends send them, and follows the machine's list of projects
//! for a machine added here.

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::io::{BufWriter, Read};
use std::net::TcpStream;
use std::path::PathBuf;
use std::process::{Child, Stdio};
use std::rc::{Rc, Weak};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use code_code_core::events::{Event, Events, FrontendId, WorkspaceId};
use code_code_core::plugin::remote::{Connection, RemoteMachine as _, RemoteProjectInfo};
use code_code_core::runtime::{self, Model, WeakModel};
use code_code_core::workspace::{Command as WorkspaceCommand, Pending, Reply, WorkspaceState as _};
use serde_json::Value;
use smol::channel::{Receiver, Sender, bounded, unbounded};

use crate::askpass::{Askpass, Passwords};
use crate::connect::{self, Ending, Link, Ssh, last_line};
use crate::machine::CodeCodeMachine;
use crate::protocol::{self, ClientMessage, Listing, Request, Response, ServerMessage, Target};
use crate::replica::Replica;
use crate::text::TextDelta;

/// How long a forwarded port gets to open before the page opens anyway.
const FORWARD_TIMEOUT: Duration = Duration::from_secs(10);

/// The program ssh runs on the other machine, unless told where code-code is there.
const DEFAULT_PROGRAM: &str = "code-code";

/// What the reader of the connection hands the engine's thread.
enum Incoming {
    Message(Value),
    /// The connection ended; why.
    Ended(Ending),
}

/// A connection to code-code on another machine.
pub struct Host {
    /// The machine, as `ssh` names it (`user@machine`, or an alias of `~/.ssh/config`).
    name: String,
    out: Sender<Value>,
    next_request: Cell<u64>,
    pending: RefCell<HashMap<u64, Sender<Result<Response, String>>>>,
    /// Requests that attach a workspace, by request id: the copy to fill once answered.
    attaching: RefCell<HashMap<u64, WeakModel<Replica>>>,
    /// The copies of the attached workspaces, by the ids the other machine gave them.
    workspaces: RefCell<HashMap<WorkspaceId, WeakModel<Replica>>>,
    /// Who this machine is to the other one, once it said so.
    frontend: Cell<Option<FrontendId>>,
    /// Why the connection ended, once it has.
    ended: RefCell<Option<String>>,
    /// Where the machine's list of projects goes each time it changes, while this
    /// connection follows it.
    projects: RefCell<Option<Sender<Vec<RemoteProjectInfo>>>>,
    /// Whether it ended because the other machine has no code-code where ssh looked.
    program_missing: Cell<bool>,
    /// Where this engine tells its frontends what changed.
    events: Events,
    /// How to run `ssh` to the machine.
    ssh_to: Ssh,
    /// The `ssh` process carrying the connection, once it is made.
    ssh: Arc<Mutex<Option<Child>>>,
    /// Where the `ssh` processes to the machine ask for passwords, for as long as the
    /// host lives; without it they cannot.
    _askpass: Option<Askpass>,
    /// The `ssh` processes that bring ports of the other machine here, by port.
    forwards: RefCell<HashMap<u16, Child>>,
}

impl Host {
    /// Connect to code-code on `name`, running `program` there. The connection may
    /// still fail: requests then fail, and attached workspaces go offline.
    pub(crate) fn connect(name: &str, program: &str, events: Events) -> Rc<Self> {
        let (out, outgoing) = unbounded::<Value>();
        let (to_engine, incoming) = unbounded::<Incoming>();
        let askpass = Askpass::start(name, &events).inspect_err(|error| eprintln!("ssh to {name} cannot ask for passwords: {error}")).ok();
        let ssh_to = Ssh::new(name, askpass.as_ref().map(Askpass::env).unwrap_or_default());
        let passwords = askpass.as_ref().map(Askpass::passwords);
        let hello = protocol::encode(&ClientMessage::Hello { version: protocol::version() });
        let ssh = Arc::new(Mutex::new(None));
        spawn_connection(ssh_to.clone(), program.to_string(), hello, passwords, ssh.clone(), outgoing, to_engine);
        let host = Rc::new(Self {
            name: name.to_string(),
            out,
            next_request: Cell::new(1),
            pending: RefCell::new(HashMap::new()),
            attaching: RefCell::new(HashMap::new()),
            workspaces: RefCell::new(HashMap::new()),
            frontend: Cell::new(None),
            ended: RefCell::new(None),
            projects: RefCell::new(None),
            program_missing: Cell::new(false),
            events,
            ssh_to,
            ssh,
            _askpass: askpass,
            forwards: RefCell::new(HashMap::new()),
        });
        let weak = Rc::downgrade(&host);
        runtime::spawn(async move {
            while let Ok(incoming) = incoming.recv().await {
                let Some(host) = weak.upgrade() else { break };
                match incoming {
                    Incoming::Message(message) => match protocol::decode::<ServerMessage>(message) {
                        Ok(message) => host.on_message(message),
                        Err(error) => {
                            host.end(format!("An unreadable message: {error}"));
                            break;
                        }
                    },
                    Incoming::Ended(Ending { reason, program_missing }) => {
                        host.program_missing.set(program_missing);
                        host.end(reason);
                        break;
                    }
                }
            }
        })
        .detach();
        host
    }

    pub fn name(&self) -> &str {
        &self.name
    }

    fn post(&self, message: &ClientMessage) {
        let _ = self.out.try_send(protocol::encode(message));
    }

    /// Whether the connection ended (or never started).
    pub fn has_ended(&self) -> bool {
        self.ended.borrow().is_some()
    }

    /// Whether the machine can be reached through this connection.
    pub(crate) fn connection(&self) -> Connection {
        match (self.ended.borrow().clone(), self.frontend.get()) {
            (Some(reason), _) => Connection::Offline(reason),
            (None, Some(_)) => Connection::Online,
            (None, None) => Connection::Connecting,
        }
    }

    /// Whether the connection ended because the other machine has no code-code where
    /// ssh looked for it.
    pub(crate) fn program_missing(&self) -> bool {
        self.program_missing.get()
    }

    /// Send `request` now; the answer comes later. Returns the request's id too.
    fn start(&self, request: Request) -> (u64, Receiver<Result<Response, String>>) {
        let (reply, answer) = bounded(1);
        let id = self.next_request.get();
        self.next_request.set(id + 1);
        if let Some(reason) = self.ended.borrow().clone() {
            let _ = reply.try_send(Err(reason));
            return (id, answer);
        }
        self.pending.borrow_mut().insert(id, reply);
        self.post(&ClientMessage::Request { id, request });
        (id, answer)
    }

    async fn ask(answer: Receiver<Result<Response, String>>) -> anyhow::Result<Response> {
        match answer.recv().await {
            Ok(result) => result.map_err(anyhow::Error::msg),
            Err(_) => anyhow::bail!("The connection ended"),
        }
    }

    /// The projects of the other machine's list.
    pub async fn list_projects(&self) -> anyhow::Result<Vec<RemoteProjectInfo>> {
        match Self::ask(self.start(Request::ListProjects).1).await? {
            Response::Projects(projects) => Ok(projects),
            _ => anyhow::bail!("Unexpected answer to a project list"),
        }
    }

    /// Send the machine's list of projects to `to` now and each time it changes,
    /// unless this connection follows it already.
    pub(crate) fn follow_projects(self: &Rc<Self>, to: &Sender<Vec<RemoteProjectInfo>>) {
        if self.projects.borrow().is_some() {
            return;
        }
        *self.projects.borrow_mut() = Some(to.clone());
        let answer = self.start(Request::WatchProjects).1;
        let to = to.clone();
        runtime::spawn(async move {
            if let Ok(Response::Projects(projects)) = Self::ask(answer).await {
                let _ = to.try_send(projects);
            }
        })
        .detach();
    }

    /// Stop following the machine's list of projects.
    pub(crate) fn unfollow_projects(&self) {
        self.projects.borrow_mut().take();
    }

    /// Close the project at `path` there.
    pub async fn close_project(&self, path: PathBuf) -> anyhow::Result<()> {
        Self::ask(self.start(Request::CloseProject { path }).1).await.map(|_| ())
    }

    /// The project at `path` there, added to that machine's list if need be.
    pub async fn open_project(&self, path: PathBuf) -> anyhow::Result<RemoteProjectInfo> {
        match Self::ask(self.start(Request::OpenProject { path }).1).await? {
            Response::Project(project) => Ok(project),
            _ => anyhow::bail!("Unexpected answer to opening a project"),
        }
    }

    /// What is in the folder at `path` there, else in the home folder.
    pub async fn list_directory(&self, path: Option<PathBuf>) -> anyhow::Result<Listing> {
        match Self::ask(self.start(Request::ListDirectory { path }).1).await? {
            Response::Directory(listing) => Ok(listing),
            _ => anyhow::bail!("Unexpected answer to a folder listing"),
        }
    }

    /// Show the workspace of `target` there in `copy`, kept up to date from now on.
    pub(crate) async fn attach(self: &Rc<Self>, copy: &Model<Replica>, target: Target) -> anyhow::Result<()> {
        copy.update(|copy| copy.link = Some(self.clone()));
        let (id, answer) = self.start(Request::Attach { target });
        self.attaching.borrow_mut().insert(id, copy.downgrade());
        Self::ask(answer).await.map(|_| ())
    }

    /// Stop showing the workspace the other machine knows as `workspace`.
    pub(crate) fn detach(&self, workspace: WorkspaceId) {
        self.workspaces.borrow_mut().remove(&workspace);
        drop(self.start(Request::Detach { workspace }));
    }

    /// Run MCP tool `name` there.
    pub async fn call_tool(&self, name: String, args: Value) -> anyhow::Result<Value> {
        match Self::ask(self.start(Request::Tool { name, args }).1).await? {
            Response::Tool(value) => Ok(value),
            _ => anyhow::bail!("Unexpected answer to a tool call"),
        }
    }

    /// Send a frontend's command to the workspace `copy` shows. An editor's new text
    /// travels as the change it made, and the copy takes it at once.
    pub(crate) fn send(&self, copy: &Model<Replica>, command: WorkspaceCommand) -> Pending {
        let Some(workspace) = copy.read().remote_id else {
            return Box::pin(std::future::ready(Err(anyhow::anyhow!("Not connected to {}", self.name))));
        };
        let request = match command {
            WorkspaceCommand::SetDocumentText { id, text } => copy.update(|copy| {
                let base = copy.document(id).map_or(0, |doc| doc.changes().version());
                let delta = TextDelta::between(copy.data.text(id).unwrap_or_default(), &text);
                copy.data.set_text(id, text);
                Request::EditDocument { workspace, id, base, delta }
            }),
            command => Request::Command { workspace, command },
        };
        let (_, answer) = self.start(request);
        Box::pin(async move {
            match Self::ask(answer).await? {
                Response::Reply(reply) => Ok(reply),
                _ => Ok(Reply::Done),
            }
        })
    }

    fn on_message(&self, message: ServerMessage) {
        match message {
            ServerMessage::Welcome { version, frontend } => {
                if version != protocol::version() {
                    self.end(format!("{} has code-code {version}, this machine {}; update both to the same version", self.name, protocol::version()));
                    return;
                }
                self.frontend.set(Some(frontend));
            }
            ServerMessage::Response { id, result } => {
                if let Some(copy) = self.attaching.borrow_mut().remove(&id).and_then(|weak| weak.upgrade()) {
                    self.on_attached(&copy, &result);
                }
                if let Some(reply) = self.pending.borrow_mut().remove(&id) {
                    let _ = reply.try_send(result);
                }
            }
            ServerMessage::Update { workspace, update } => {
                let Some(copy) = self.copy(workspace) else { return };
                let screen_before = copy.read().data.screen.as_ref().map(|(id, _)| *id);
                let applied = copy.update(|copy| copy.apply(update));
                let local = copy.read().id();
                if applied.is_err() {
                    self.resync(&copy);
                }
                self.events.emit(Event::WorkspaceChanged(local));
                let screen = copy.read().data.screen.as_ref().map(|(id, _)| *id).or(screen_before);
                if let Some(terminal) = screen {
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
            ServerMessage::Projects(projects) => {
                if let Some(to) = self.projects.borrow().as_ref() {
                    let _ = to.try_send(projects);
                }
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

    /// The other machine answered an attach: the copy shows that workspace from now on.
    fn on_attached(&self, copy: &Model<Replica>, result: &Result<Response, String>) {
        match result {
            Ok(Response::Attached { workspace }) => {
                self.workspaces.borrow_mut().insert(*workspace, copy.downgrade());
                copy.update(|copy| {
                    copy.remote_id = Some(*workspace);
                    copy.frontend = self.frontend.get();
                    copy.connection = Connection::Online;
                });
            }
            Ok(_) => copy.update(|copy| copy.go_offline("unexpected answer".into())),
            Err(error) => {
                copy.update(|copy| copy.go_offline(error.clone()));
                let title = format!("Could not open {} on {}", copy.read().target().describe(), self.name);
                self.events.emit(Event::Error { workspace: Some(copy.read().id()), title, message: error.clone() });
            }
        }
        self.events.emit(Event::WorkspaceChanged(copy.read().id()));
    }

    /// The copy no longer matches: attach again, which sends all of it.
    fn resync(&self, copy: &Model<Replica>) {
        let target = copy.read().target().clone();
        let (id, _) = self.start(Request::Attach { target });
        self.attaching.borrow_mut().insert(id, copy.downgrade());
    }

    fn copy(&self, workspace: WorkspaceId) -> Option<Model<Replica>> {
        self.workspaces.borrow().get(&workspace).and_then(WeakModel::upgrade)
    }

    /// The connection ended: requests fail and the attached workspaces go offline.
    fn end(&self, reason: String) {
        if self.ended.borrow().is_some() {
            return;
        }
        *self.ended.borrow_mut() = Some(reason.clone());
        for (_, reply) in self.pending.borrow_mut().drain() {
            let _ = reply.try_send(Err(reason.clone()));
        }
        let copies: Vec<_> = self.workspaces.borrow_mut().drain().filter_map(|(_, weak)| weak.upgrade()).collect();
        let attaching: Vec<_> = self.attaching.borrow_mut().drain().filter_map(|(_, weak)| weak.upgrade()).collect();
        let shown = !copies.is_empty() || !attaching.is_empty();
        for copy in copies.into_iter().chain(attaching) {
            copy.update(|copy| copy.go_offline(reason.clone()));
            self.events.emit(Event::WorkspaceChanged(copy.read().id()));
        }
        if shown {
            self.events.emit(Event::Error { workspace: None, title: format!("Connection to {} ended", self.name), message: reason });
        }
        self.events.emit(Event::ProjectsChanged);
    }

    /// An app there asks for a page: when it is one of that machine's own ports, bring
    /// the port here first, so the page opens here as it would there.
    fn open_url(&self, url: String) {
        let Some(port) = local_port(&url) else {
            self.events.emit(Event::OpenUrl(url));
            return;
        };
        if !self.forwards.borrow().contains_key(&port) {
            match forward_port(&self.ssh_to, port) {
                Ok(child) => {
                    self.forwards.borrow_mut().insert(port, child);
                }
                Err(error) => {
                    self.events.emit(Event::OpenUrl(url));
                    eprintln!("Could not forward port {port} from {}: {error}", self.name);
                    return;
                }
            }
        }
        let events = self.events.clone();
        runtime::spawn(async move {
            runtime::background(move || wait_for_port(port)).await;
            events.emit(Event::OpenUrl(url));
        })
        .detach();
    }
}

impl Drop for Host {
    fn drop(&mut self) {
        let mut ssh = self.ssh.lock().unwrap_or_else(PoisonError::into_inner);
        for child in ssh.iter_mut().chain(self.forwards.get_mut().values_mut()) {
            let _ = child.kill();
            let _ = child.wait();
        }
    }
}

/// The connections to other machines, by name, shared by the plugin's machines and projects.
#[derive(Clone, Default)]
pub(crate) struct Hosts {
    connections: Rc<RefCell<HashMap<String, Rc<Host>>>>,
    /// Where code-code is on the machines where it is not on the `PATH`.
    programs: Rc<RefCell<HashMap<String, String>>>,
    /// The machines added here, by name: each connection to one follows its list of projects.
    machines: Rc<RefCell<HashMap<String, Weak<CodeCodeMachine>>>>,
}

impl Hosts {
    /// The machines connected to, live or not.
    pub(crate) fn names(&self) -> Vec<String> {
        let mut names: Vec<String> = self.connections.borrow().keys().cloned().collect();
        names.sort();
        names
    }

    /// The connection to `name`, made when there is none (or it ended). It follows
    /// the machine's list of projects when the machine is added here.
    pub(crate) fn get(&self, name: &str, events: &Events) -> Rc<Host> {
        let host = {
            let mut connections = self.connections.borrow_mut();
            match connections.get(name) {
                Some(host) if !host.has_ended() => host.clone(),
                _ => {
                    let program = self.program(name).unwrap_or_else(|| DEFAULT_PROGRAM.to_string());
                    let host = Host::connect(name, &program, events.clone());
                    connections.insert(name.to_string(), host.clone());
                    host
                }
            }
        };
        if let Some(machine) = self.machine(name) {
            host.follow_projects(machine.heard());
        }
        host
    }

    /// Whether `name` can be reached: not until something connects to it.
    pub(crate) fn connection(&self, name: &str) -> Connection {
        self.connections.borrow().get(name).map_or(Connection::Idle, |host| host.connection())
    }

    /// Where code-code is on `name`, when it was given; `None` for the `PATH`.
    pub(crate) fn program(&self, name: &str) -> Option<String> {
        self.programs.borrow().get(name).cloned()
    }

    /// Run `program` on `name` from the next connection on.
    pub(crate) fn set_program(&self, name: &str, program: &str) {
        self.programs.borrow_mut().insert(name.to_string(), program.to_string());
    }

    /// The machine added here as `name`.
    pub(crate) fn machine(&self, name: &str) -> Option<Rc<CodeCodeMachine>> {
        self.machines.borrow().get(name).and_then(Weak::upgrade)
    }

    /// Follow the list of projects of `machine`, added here, from the next connection on.
    pub(crate) fn add_machine(&self, machine: &Rc<CodeCodeMachine>) {
        self.machines.borrow_mut().insert(machine.name(), Rc::downgrade(machine));
    }

    /// Stop following the list of projects of machine `name`: it was removed.
    pub(crate) fn remove_machine(&self, name: &str) {
        self.machines.borrow_mut().remove(name);
        if let Some(host) = self.connections.borrow().get(name) {
            host.unfollow_projects();
        }
    }
}

/// Connect to the machine on a thread of its own ([`connect::connect`]), then pass
/// messages through the connection's stdin and stdout. The `ssh` process goes in
/// `child` for the host to end.
fn spawn_connection(
    ssh: Ssh,
    program: String,
    hello: Value,
    passwords: Option<Passwords>,
    child: Arc<Mutex<Option<Child>>>,
    outgoing: Receiver<Value>,
    to_engine: Sender<Incoming>,
) {
    std::thread::spawn(move || {
        let authenticated = || {
            if let Some(passwords) = &passwords {
                passwords.accepted();
            }
        };
        let Link { child: process, stdin, mut stdout, mut stderr, welcome } = match connect::connect(&ssh, &program, &hello, authenticated) {
            Ok(link) => link,
            Err(ending) => {
                let _ = to_engine.send_blocking(Incoming::Ended(ending));
                return;
            }
        };
        *child.lock().unwrap_or_else(PoisonError::into_inner) = Some(process);
        if to_engine.send_blocking(Incoming::Message(welcome)).is_err() {
            return;
        }
        std::thread::spawn(move || {
            let mut writer = BufWriter::new(stdin);
            while let Ok(message) = outgoing.recv_blocking() {
                if protocol::write(&mut writer, &message).is_err() {
                    break;
                }
            }
        });
        let reason = loop {
            match protocol::read(&mut stdout) {
                Ok(Some(message)) => {
                    if to_engine.send_blocking(Incoming::Message(message)).is_err() {
                        return;
                    }
                }
                Ok(None) => break "the connection closed".to_string(),
                Err(error) => break error.to_string(),
            }
        };
        let mut said = String::new();
        if let Some(stderr) = stderr.as_mut() {
            let _ = stderr.read_to_string(&mut said);
        }
        let _ = to_engine.send_blocking(Incoming::Ended(Ending::because(last_line(&said).unwrap_or(reason))));
    });
}

/// The port of a page the other machine serves to itself (`http://localhost:5000`).
fn local_port(url: &str) -> Option<u16> {
    let url = url::Url::parse(url).ok()?;
    let local = matches!(url.host_str()?, "localhost" | "127.0.0.1" | "[::1]");
    local.then(|| url.port_or_known_default()).flatten()
}

/// `ssh -L`: the other machine's `port` on this one's.
fn forward_port(ssh: &Ssh, port: u16) -> std::io::Result<Child> {
    let forward = format!("{port}:localhost:{port}");
    ssh.command()
        .args(["-N", "-o", "ExitOnForwardFailure=yes", "-L", &forward, ssh.name()])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
}

/// Wait (a while) until something takes connections on `port` here.
fn wait_for_port(port: u16) {
    let started = std::time::Instant::now();
    while started.elapsed() < FORWARD_TIMEOUT {
        if TcpStream::connect(("127.0.0.1", port)).is_ok() {
            return;
        }
        std::thread::sleep(Duration::from_millis(200));
    }
}

#[cfg(test)]
mod tests {
    use super::local_port;

    #[test]
    fn pages_of_the_machine_itself_have_their_port_forwarded() {
        assert_eq!(local_port("http://localhost:5000/swagger"), Some(5000));
        assert_eq!(local_port("https://127.0.0.1:7001"), Some(7001));
        assert_eq!(local_port("https://example.com"), None);
    }
}
