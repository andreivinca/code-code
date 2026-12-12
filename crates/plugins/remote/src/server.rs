//! Serving this machine's projects and Lead to code-codes of other machines. Each
//! connection is a session: a frontend of this engine, like the window, that
//! shows the workspaces it attached to and sends them commands. What changes in
//! them is sent back as [`WorkspaceUpdate`]s, a few at a time; the lists of projects
//! and of machines, when the session watches them, as a whole. A session also
//! reaches the machines added here through tunnels: this machine connects to them,
//! and passes the messages on.

use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::io::{BufRead, BufReader, BufWriter};
use std::net::{TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::process::Child;
use std::rc::Rc;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use anyhow::Context as _;
use code_code_core::Ide;
use code_code_core::events::{DocumentId, Event, FrontendId, WorkspaceId};
use code_code_core::ide::ProjectEntry;
use code_code_core::paths::same_path;
use code_code_core::plugin::FOLDER_KIND;
use code_code_core::plugin::remote::{AgentTools, RemoteProjectInfo, reached_through, this_computer};
use code_code_core::runtime::{self, Model, WeakModel};
use code_code_core::workspace::{Reply, TextSource, Workspace, WorkspaceState as _};
use serde_json::Value;
use smol::channel::{Receiver, Sender, unbounded};

use crate::connect::{Ending, Ssh};
use crate::endpoint::Endpoint;
use crate::host::{DEFAULT_PROGRAM, Hosts, Incoming, spawn_connection};
use crate::protocol::{self, ClientMessage, Entry, Listing, Request, Response, ServerMessage, Target};
use crate::replica::WorkspaceData;
use crate::text::TextDelta;

/// How long changes gather before they are sent, so a burst of output travels once.
const BATCH: Duration = Duration::from_millis(25);

/// Take connections from code-codes of other machines, as the relay hands them
/// over; `hosts` says where code-code is on the machines added here. Fails when no
/// port can be had or the endpoint file cannot be written.
pub(crate) fn serve(ide: &Model<Ide>, tools: Rc<dyn AgentTools>, hosts: &Hosts) -> anyhow::Result<()> {
    let listener = TcpListener::bind(("127.0.0.1", 0))?;
    let endpoint = Endpoint::new(listener.local_addr()?.port());
    endpoint.publish()?;
    let (connections, accepted) = unbounded::<Connection>();
    let token = endpoint.token.clone();
    std::thread::spawn(move || {
        for stream in listener.incoming().flatten() {
            let (connections, token) = (connections.clone(), token.clone());
            std::thread::spawn(move || {
                if let Some(connection) = Connection::open(stream, &token) {
                    let _ = connections.send_blocking(connection);
                }
            });
        }
    });
    let (ide, hosts) = (ide.downgrade(), hosts.clone());
    runtime::spawn(async move {
        while let Ok(connection) = accepted.recv().await {
            let Some(model) = ide.upgrade() else { break };
            let events = model.read().events().subscribe();
            let session = Rc::new(RefCell::new(Session::new(ide.clone(), connection.out, tools.clone(), hosts.clone())));
            runtime::spawn(Session::run(session, connection.incoming, events)).detach();
        }
        endpoint.withdraw();
    })
    .detach();
    Ok(())
}

/// A client's connection, once it gave the token: its messages and the way back,
/// as they are on the wire.
struct Connection {
    incoming: Receiver<Value>,
    out: Sender<Value>,
}

impl Connection {
    /// Check the token the connection starts with, then pass its messages on in
    /// both directions on threads of their own.
    fn open(stream: TcpStream, token: &str) -> Option<Self> {
        let mut reader = BufReader::new(stream.try_clone().ok()?);
        let mut line = String::new();
        reader.read_line(&mut line).ok()?;
        if line.trim() != token {
            return None;
        }
        let (to_engine, incoming) = unbounded::<Value>();
        std::thread::spawn(move || {
            while let Ok(Some(message)) = protocol::read(&mut reader) {
                if to_engine.send_blocking(message).is_err() {
                    break;
                }
            }
        });
        let (out, outgoing) = unbounded::<Value>();
        std::thread::spawn(move || {
            let mut writer = BufWriter::new(stream);
            while let Ok(message) = outgoing.recv_blocking() {
                if protocol::write(&mut writer, &message).is_err() {
                    break;
                }
            }
            let _ = writer.get_ref().shutdown(std::net::Shutdown::Both);
        });
        Some(Self { incoming, out })
    }
}

/// A workspace a client shows, and what it was sent of it.
struct Attached {
    workspace: WeakModel<Workspace>,
    /// What the client has: what it was sent, and its own edits.
    sent: WorkspaceData,
    /// Documents whose whole text goes with the next update.
    resend: HashSet<DocumentId>,
    changed: bool,
}

/// A tunnel a client opened to a machine added here.
struct Tunnel {
    /// Where what the client says to that machine goes.
    out: Sender<Value>,
    /// The `ssh` process carrying the connection to that machine, once it is made.
    ssh: Arc<Mutex<Option<Child>>>,
}

impl Drop for Tunnel {
    fn drop(&mut self) {
        if let Some(child) = self.ssh.lock().unwrap_or_else(PoisonError::into_inner).as_mut() {
            let _ = child.kill();
            let _ = child.wait();
        }
    }
}

/// One client's connection, on the engine's thread.
struct Session {
    ide: WeakModel<Ide>,
    /// Who the client is to this engine.
    frontend: FrontendId,
    out: Sender<Value>,
    tools: Rc<dyn AgentTools>,
    /// Where code-code is on the machines added here.
    hosts: Hosts,
    attached: HashMap<WorkspaceId, Attached>,
    /// The list of projects as the client last had it, while it watches the list.
    watched_projects: Option<Vec<RemoteProjectInfo>>,
    /// The machines added here as the client last had them, while it watches them.
    watched_machines: Option<Vec<String>>,
    /// The tunnels the client opened, by id.
    tunnels: HashMap<u64, Tunnel>,
    /// The id of the next tunnel.
    next_tunnel: u64,
    /// Whether changes are waiting to be sent.
    batching: bool,
}

/// What a session acts on next.
enum Input {
    Client(ClientMessage),
    Engine(Event),
    Ended,
}

impl Session {
    fn new(ide: WeakModel<Ide>, out: Sender<Value>, tools: Rc<dyn AgentTools>, hosts: Hosts) -> Self {
        Self {
            ide,
            frontend: FrontendId::next(),
            out,
            tools,
            hosts,
            attached: HashMap::new(),
            watched_projects: None,
            watched_machines: None,
            tunnels: HashMap::new(),
            next_tunnel: 1,
            batching: false,
        }
    }

    async fn run(this: Rc<RefCell<Self>>, incoming: Receiver<Value>, events: Receiver<Event>) {
        loop {
            let client = async {
                match incoming.recv().await.map(protocol::decode::<ClientMessage>) {
                    Ok(Ok(message)) => Input::Client(message),
                    _ => Input::Ended,
                }
            };
            let engine = async { events.recv().await.map_or(Input::Ended, Input::Engine) };
            match smol::future::or(client, engine).await {
                Input::Client(message) => Self::on_message(&this, message),
                Input::Engine(event) => Self::on_event(&this, event),
                Input::Ended => break,
            }
        }
    }

    fn send(&self, message: ServerMessage) {
        let _ = self.out.try_send(protocol::encode(&message));
    }

    fn respond(&self, id: u64, result: anyhow::Result<Response>) {
        self.send(ServerMessage::Response { id, result: result.map_err(|e| format!("{e:#}")) });
    }

    fn on_message(this: &Rc<RefCell<Self>>, message: ClientMessage) {
        match message {
            ClientMessage::Hello { .. } => {
                let session = this.borrow();
                session.send(ServerMessage::Welcome {
                    version: protocol::version(),
                    frontend: session.frontend,
                    computer: this_computer(),
                    protocol: Some(protocol::PROTOCOL),
                    openings: session.ide().map(|ide| ide.read().plugins().project_file_openings()).unwrap_or_default(),
                });
            }
            ClientMessage::Request { id, request } => Self::on_request(this, id, request),
            ClientMessage::Tunnel { tunnel, message } => {
                if let Some(tunnel) = this.borrow().tunnels.get(&tunnel) {
                    let _ = tunnel.out.try_send(message);
                }
            }
            ClientMessage::CloseTunnel { tunnel } => {
                this.borrow_mut().tunnels.remove(&tunnel);
            }
        }
    }

    fn on_request(this: &Rc<RefCell<Self>>, id: u64, request: Request) {
        match request {
            Request::Command { workspace, command } => {
                let pending = this.borrow().workspace(workspace).map(|model| {
                    let frontend = this.borrow().frontend;
                    model.update(|w| w.apply(frontend, command))
                });
                let this = this.clone();
                runtime::spawn(async move {
                    let result = match pending {
                        Ok(pending) => pending.await.map(Response::Reply),
                        Err(error) => Err(error),
                    };
                    let mut session = this.borrow_mut();
                    session.flush_one(workspace);
                    session.respond(id, result);
                })
                .detach();
            }
            Request::Tool { name, args } => {
                let call = this.borrow().tools.call(name, args);
                let this = this.clone();
                runtime::spawn(async move {
                    let result = call.await.map(Response::Tool).map_err(anyhow::Error::msg);
                    this.borrow().respond(id, result);
                })
                .detach();
            }
            Request::ListProjects => Self::answer(this, id, |session| Ok(Response::Projects(session.projects()?))),
            Request::WatchProjects => Self::answer(this, id, |session| {
                let projects = session.projects()?;
                session.watched_projects = Some(projects.clone());
                Ok(Response::Projects(projects))
            }),
            Request::WatchMachines => Self::answer(this, id, |session| {
                let machines = session.machines()?;
                session.watched_machines = Some(machines.clone());
                Ok(Response::Machines(machines))
            }),
            Request::OpenTunnel { machine, hello } => Self::answer(this, id, |session| session.open_tunnel(machine, hello)),
            Request::CloseProject { path } => Self::answer(this, id, |session| session.close_project(&path)),
            Request::OpenProject { path } => Self::answer(this, id, |session| session.open_project(path)),
            Request::ListDirectory { path } => Self::answer(this, id, |session| session.list_directory(path)),
            Request::Attach { target } => Self::answer(this, id, |session| session.attach(target)),
            Request::Detach { workspace } => Self::answer(this, id, |session| {
                session.attached.remove(&workspace);
                Ok(Response::Reply(Reply::Done))
            }),
            Request::EditDocument { workspace, id: document, base, delta } => {
                Self::answer(this, id, |session| session.edit_document(workspace, document, base, delta).map(Response::Reply));
            }
        }
    }

    /// Answer request `id` at once with what `answer` gives, and send what it changed.
    fn answer(this: &Rc<RefCell<Self>>, id: u64, answer: impl FnOnce(&mut Self) -> anyhow::Result<Response>) {
        let mut session = this.borrow_mut();
        let result = answer(&mut session);
        session.respond(id, result);
        session.flush();
    }

    fn ide(&self) -> anyhow::Result<Model<Ide>> {
        self.ide.upgrade().ok_or_else(|| anyhow::anyhow!("code-code is closing"))
    }

    /// The projects of this machine's list.
    fn projects(&self) -> anyhow::Result<Vec<RemoteProjectInfo>> {
        let ide = self.ide()?;
        let projects = ide.read().projects().iter().filter(|p| !p.is_remote()).map(info_of).collect();
        Ok(projects)
    }

    /// The names of the machines added here.
    fn machines(&self) -> anyhow::Result<Vec<String>> {
        let ide = self.ide()?;
        let machines = ide.read().machines().iter().map(|entry| entry.name()).filter(|name| reached_through(name).is_none()).collect();
        Ok(machines)
    }

    /// Connect to the code-code of `machine`, added here, saying the client's `hello`;
    /// what it says goes to the client through the new tunnel, as this machine hears it.
    fn open_tunnel(&mut self, machine: String, hello: Value) -> anyhow::Result<Response> {
        anyhow::ensure!(self.machines()?.contains(&machine), "No machine {machine} is added there");
        let program = self.hosts.program(&machine).unwrap_or_else(|| DEFAULT_PROGRAM.to_string());
        let tunnel = self.next_tunnel;
        self.next_tunnel += 1;
        let (out, outgoing) = unbounded::<Value>();
        let (to_tunnel, incoming) = unbounded::<Incoming>();
        let ssh = Arc::new(Mutex::new(None));
        spawn_connection(Ssh::new(&machine, Vec::new()), program, hello, None, ssh.clone(), outgoing, to_tunnel);
        let client = self.out.clone();
        runtime::spawn(async move {
            while let Ok(incoming) = incoming.recv().await {
                let (message, ended) = match incoming {
                    Incoming::Message(message) => (ServerMessage::Tunnelled { tunnel, message }, false),
                    Incoming::Ended(Ending { reason, program_missing }) => (ServerMessage::TunnelEnded { tunnel, reason, program_missing }, true),
                };
                if client.try_send(protocol::encode(&message)).is_err() || ended {
                    break;
                }
            }
        })
        .detach();
        self.tunnels.insert(tunnel, Tunnel { out, ssh });
        Ok(Response::Tunnel { tunnel })
    }

    fn close_project(&mut self, path: &Path) -> anyhow::Result<Response> {
        let ide = self.ide()?;
        let ix = ide.read().projects().iter().position(|p| !p.is_remote() && same_path(p.path(), path));
        let ix = ix.ok_or_else(|| anyhow::anyhow!("No project {} is open there", path.display()))?;
        ide.update(|ide| ide.close_project(ix))?;
        Ok(Response::Reply(Reply::Done))
    }

    fn open_project(&mut self, path: PathBuf) -> anyhow::Result<Response> {
        let ide = self.ide()?;
        let ix = ide.update(|ide| ide.add_project(path))?;
        Ok(Response::Project(info_of(&ide.read().projects()[ix])))
    }

    fn list_directory(&mut self, path: Option<PathBuf>) -> anyhow::Result<Response> {
        let ide = self.ide()?;
        let path = match path {
            Some(path) => std::path::absolute(&path).with_context(|| format!("Could not read {}", path.display()))?,
            None => dirs::home_dir().ok_or_else(|| anyhow::anyhow!("There is no home folder"))?,
        };
        let ide = ide.read();
        let kind = |path: &Path| Some(ide.plugins().kind_of(path)).filter(|kind| *kind != FOLDER_KIND).map(str::to_string);
        let mut entries: Vec<Entry> = std::fs::read_dir(&path)
            .with_context(|| format!("Could not read {}", path.display()))?
            .flatten()
            .filter(|entry| !entry.file_name().to_string_lossy().starts_with('.'))
            .filter_map(|entry| {
                let path = entry.path();
                let folder = path.is_dir();
                let kind = kind(&path);
                (folder || kind.is_some()).then(|| Entry { name: entry.file_name().to_string_lossy().into_owned(), path, folder, kind })
            })
            .collect();
        entries.sort_by(|a, b| b.folder.cmp(&a.folder).then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase())));
        let parent = path.parent().map(Path::to_path_buf);
        Ok(Response::Directory(Listing { path, parent, entries }))
    }

    fn attach(&mut self, target: Target) -> anyhow::Result<Response> {
        let ide = self.ide()?;
        let workspace = ide.update(|ide| match target {
            Target::Project(path) => {
                let ix = ide.add_project(path)?;
                ide.loaded_workspace(ix)
            }
            Target::Lead => Ok(ide.lead_workspace()),
        })?;
        let id = workspace.read().id();
        let attached = Attached { workspace: workspace.downgrade(), sent: WorkspaceData::default(), resend: HashSet::new(), changed: true };
        self.attached.insert(id, attached);
        Ok(Response::Attached { workspace: id })
    }

    fn workspace(&self, id: WorkspaceId) -> anyhow::Result<Model<Workspace>> {
        self.attached.get(&id).and_then(|a| a.workspace.upgrade()).ok_or_else(|| anyhow::anyhow!("The project was closed"))
    }

    /// Change a document's text as the client's editor did, unless someone else
    /// changed it since the version the client changed: then the client gets the
    /// whole text again.
    fn edit_document(&mut self, workspace: WorkspaceId, id: DocumentId, base: u64, delta: TextDelta) -> anyhow::Result<Reply> {
        let model = self.workspace(workspace)?;
        let source = TextSource::Frontend(self.frontend);
        let edited = model.read().document(id).map(|doc| {
            anyhow::ensure!(!doc.changes().changed_by_others_since(base, source), "The text changed there meanwhile; the change was not made");
            let mut text = doc.text().ok_or_else(|| anyhow::anyhow!("Not a text document"))?.to_string();
            delta.apply(&mut text)?;
            Ok(text)
        });
        let attached = self.attached.get_mut(&workspace).expect("found above");
        match edited {
            Some(Ok(text)) => {
                attached.sent.set_text(id, text.clone());
                model.update(|w| w.set_document_text(id, text, self.frontend));
                Ok(Reply::Done)
            }
            Some(Err(error)) => {
                attached.resend.insert(id);
                attached.changed = true;
                Err(error)
            }
            None => anyhow::bail!("The document was closed"),
        }
    }

    fn on_event(this: &Rc<RefCell<Self>>, event: Event) {
        let mut session = this.borrow_mut();
        match event {
            Event::WorkspaceChanged(workspace) | Event::TerminalChanged { workspace, .. } => {
                let Some(attached) = session.attached.get_mut(&workspace) else { return };
                attached.changed = true;
                drop(session);
                Self::batch(this);
            }
            Event::DiskChanged { workspace, structure } => {
                if session.attached.contains_key(&workspace) {
                    session.send(ServerMessage::DiskChanged { workspace, structure });
                }
            }
            Event::ProjectsChanged => {
                session.drop_closed();
                session.send_projects();
                session.send_machines();
            }
            Event::OpenUrl(url) => {
                if !session.attached.is_empty() {
                    session.send(ServerMessage::OpenUrl(url));
                }
            }
            Event::CopyToClipboard(text) => {
                if !session.attached.is_empty() {
                    session.send(ServerMessage::CopyToClipboard(text));
                }
            }
            Event::Error { workspace: Some(workspace), title, message } => {
                if session.attached.contains_key(&workspace) {
                    session.send(ServerMessage::Error { workspace, title, message });
                }
            }
            Event::PasteRequested { .. } | Event::Ask(_) | Event::Error { workspace: None, .. } => {}
        }
    }

    /// Send what changed shortly, with whatever else changes meanwhile.
    fn batch(this: &Rc<RefCell<Self>>) {
        if std::mem::replace(&mut this.borrow_mut().batching, true) {
            return;
        }
        let this = this.clone();
        runtime::spawn(async move {
            runtime::sleep(BATCH).await;
            this.borrow_mut().flush();
        })
        .detach();
    }

    /// Send what changed in every attached workspace.
    fn flush(&mut self) {
        self.batching = false;
        let ids: Vec<WorkspaceId> = self.attached.keys().copied().collect();
        for id in ids {
            self.flush_one(id);
        }
    }

    /// Send what changed in workspace `id`, if anything did.
    fn flush_one(&mut self, id: WorkspaceId) {
        let Some(attached) = self.attached.get_mut(&id).filter(|a| a.changed) else { return };
        let Some(workspace) = attached.workspace.upgrade() else { return };
        attached.changed = false;
        let data = WorkspaceData::capture(&workspace.read());
        let update = data.update_from(&attached.sent, &attached.resend);
        attached.resend.clear();
        attached.sent = data;
        if !update.is_empty() {
            self.send(ServerMessage::Update { workspace: id, update });
        }
    }

    /// Send the list of projects, when the client watches it and it changed.
    fn send_projects(&mut self) {
        let Some(watched) = &self.watched_projects else { return };
        let Ok(projects) = self.projects() else { return };
        if *watched != projects {
            self.watched_projects = Some(projects.clone());
            self.send(ServerMessage::Projects(projects));
        }
    }

    /// Send the machines added here, when the client watches them and they changed.
    fn send_machines(&mut self) {
        let Some(watched) = &self.watched_machines else { return };
        let Ok(machines) = self.machines() else { return };
        if *watched != machines {
            self.watched_machines = Some(machines.clone());
            self.send(ServerMessage::Machines(machines));
        }
    }

    /// Tell the client about attached workspaces whose project was closed here.
    fn drop_closed(&mut self) {
        let Some(ide) = self.ide.upgrade() else { return };
        let loaded: Vec<WorkspaceId> = ide.read().loaded_here().iter().map(|w| w.read().id()).collect();
        let closed: Vec<WorkspaceId> = self.attached.keys().filter(|id| !loaded.contains(id)).copied().collect();
        for workspace in closed {
            self.attached.remove(&workspace);
            self.send(ServerMessage::Closed { workspace });
        }
    }
}

/// What a client's project list shows of a project of this machine.
fn info_of(project: &ProjectEntry) -> RemoteProjectInfo {
    RemoteProjectInfo {
        name: project.name().to_string(),
        path: project.path().to_path_buf(),
        dir: project.dir().to_path_buf(),
        kind: project.kind().to_string(),
        detail: project.detail().to_string(),
    }
}
