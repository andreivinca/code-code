//! One client's session: what it asks is answered here, on the engine's thread, and
//! what changes in the engine is sent to it.

use std::cell::RefCell;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::time::{Duration, Instant};

use code_code_core::Ide;
use code_code_core::events::{DocumentId, Event, FrontendId, TerminalId, WorkspaceId};
use code_code_core::machine_name::reached_through;
use code_code_core::paths::same_path;
use code_code_core::ide::{CloseDecision, CloseReview, ThreadBinding, switch_checkout_branch};
use code_code_core::plugin::remote::{AgentTools, RemoteCloseReview, RemoteProjectInfo, ReviewedClose, UnsavedDocument, this_computer};
use code_code_core::plugin::view::FormValues;
use code_code_core::runtime::{self, LocalFuture, Model, WeakModel};
use code_code_core::workspace::{Command, Pending, Reply, Workspace, terminal_tab_id};
use code_code_core::terminal::{TerminalScreen, TerminalSize};
use code_code_remote_protocol::screen::ScreenDelta;
use code_code_remote_protocol::text::TextDelta;
use code_code_remote_protocol::{self as protocol, ClientMessage, Request, Response, ServerMessage};
use serde_json::Value;
use smol::channel::{Receiver, Sender};

use super::attached::{Attached, Unsent, project_closed};
use super::chat::Chat;
use super::listing::{info_of, list_directory};
use super::tunnel::Tunnel;
use crate::hosts::Hosts;

/// The least time between two sends: changes that come sooner after a send gather
/// until then, so a burst of output travels once.
const BATCH: Duration = Duration::from_millis(25);

/// A list the client may watch: what the client last had of it, while it watches.
struct Watched<T>(Option<T>);

impl<T: Clone + PartialEq> Watched<T> {
    /// The client watches the list from now on, and has it as it is `now`.
    fn watch(&mut self, now: T) -> T {
        self.0 = Some(now.clone());
        now
    }

    /// The list as it is `now`, when the client watches it and has it otherwise: the
    /// client has it so from now on.
    fn changed(&mut self, now: T) -> Option<T> {
        if self.0.as_ref().is_none_or(|had| *had == now) {
            return None;
        }
        self.0 = Some(now.clone());
        Some(now)
    }
}

/// One client's connection, on the engine's thread.
pub(super) struct Session {
    ide: WeakModel<Ide>,
    /// Who the client is to this engine.
    frontend: FrontendId,
    private_editors: bool,
    navigation: Option<(u64, Option<Rc<code_code_core::workspace::Navigate>>)>,
    out: Sender<Value>,
    tools: Rc<dyn AgentTools>,
    /// Where code-code is on the machines added here.
    hosts: Hosts,
    attached: HashMap<WorkspaceId, Attached>,
    /// None while a thread binding is being looked up.
    terminals: HashMap<u64, Option<WatchedTerminal>>,
    /// The reviews of unsaved files the client asked for to close a project by, by id.
    reviews: HashMap<u64, CloseReview>,
    /// The list of projects as the client last had it, while it watches the list.
    watched_projects: Watched<Vec<RemoteProjectInfo>>,
    /// The machines added here as the client last had them, while it watches them.
    watched_machines: Watched<Vec<String>>,
    /// The tunnels the client opened, by id.
    tunnels: HashMap<u64, Tunnel>,
    /// The id of the next tunnel.
    next_tunnel: u64,
    /// The chats the client opened with the agent-chat host here, by id.
    chats: HashMap<u64, Chat>,
    /// The id of the next chat.
    next_chat: u64,
    /// Whether changes are waiting to be sent.
    batching: bool,
    /// When changes were last sent.
    last_flush: Option<Instant>,
}

struct WatchedTerminal {
    workspace: WeakModel<Workspace>,
    id: WorkspaceId,
    terminal: TerminalId,
    sent: TerminalScreen,
    size: Option<TerminalSize>,
    dirty: bool,
}

/// What a session acts on next.
enum Input {
    Client(ClientMessage),
    /// The client said something this code-code cannot read, and why it cannot.
    Unreadable(Value, std::io::Error),
    Engine(Event),
    Ended,
}

impl Session {
    pub(super) fn new(ide: WeakModel<Ide>, out: Sender<Value>, tools: Rc<dyn AgentTools>, hosts: Hosts) -> Self {
        let frontend = FrontendId::next();
        let tools = tools.for_frontend(frontend).unwrap_or(tools);
        Self {
            ide,
            frontend,
            private_editors: false,
            navigation: None,
            out,
            tools,
            hosts,
            attached: HashMap::new(),
            terminals: HashMap::new(),
            reviews: HashMap::new(),
            watched_projects: Watched(None),
            watched_machines: Watched(None),
            tunnels: HashMap::new(),
            next_tunnel: 1,
            chats: HashMap::new(),
            next_chat: 1,
            batching: false,
            last_flush: None,
        }
    }

    pub(super) async fn run(this: Rc<RefCell<Self>>, incoming: Receiver<Value>, events: Receiver<Event>) {
        loop {
            let client = async {
                let Ok(message) = incoming.recv().await else {
                    return Input::Ended;
                };
                match protocol::decode::<ClientMessage>(message.clone()) {
                    Ok(message) => Input::Client(message),
                    Err(error) => Input::Unreadable(message, error),
                }
            };
            let engine = async { events.recv().await.map_or(Input::Ended, Input::Engine) };
            match smol::future::or(client, engine).await {
                Input::Client(message) => Self::on_message(&this, message),
                Input::Unreadable(message, error) => {
                    if !this.borrow().refuse(&message, &error) {
                        break;
                    }
                }
                Input::Engine(event) => Self::on_event(&this, event),
                Input::Ended => break,
            }
        }
    }

    /// The client said `message`, which this code-code cannot read: a newer code-code
    /// may say what this one does not know. A request is answered with that, and the
    /// session goes on. Anything else cannot be answered: this machine's user is
    /// told, and `false` says the session ends.
    fn refuse(&self, message: &Value, error: &std::io::Error) -> bool {
        match protocol::request_id(message) {
            Some(id) => {
                self.respond(id, Err(anyhow::anyhow!("code-code {} there could not read the request: {error}", protocol::version())));
                true
            }
            None => {
                self.tell_user("A connection from another machine ended", format!("It said something code-code {} cannot read: {error}", protocol::version()));
                false
            }
        }
    }

    /// Show this machine's user that something failed in a connection from another machine.
    fn tell_user(&self, title: &str, message: String) {
        if let Ok(ide) = self.ide() {
            ide.read().events().emit(Event::Error { workspace: None, title: title.to_string(), message });
        }
    }

    /// Say `message` to the client. One that cannot go on the wire is not sent: a
    /// request is answered with why instead, and anything else this machine's user is told.
    fn send(&self, message: ServerMessage) {
        let error = match protocol::encode(&message) {
            Ok(message) => {
                let _ = self.out.try_send(message);
                return;
            }
            Err(error) => error,
        };
        match message {
            ServerMessage::Response { id, .. } => self.respond(id, Err(anyhow::anyhow!("The answer could not be sent: {error}"))),
            _ => self.tell_user("Another machine could not be told what changed here", error.to_string()),
        }
    }

    fn respond(&self, id: u64, result: anyhow::Result<Response>) {
        self.send(ServerMessage::Response { id, result: result.map_err(|e| format!("{e:#}")) });
    }

    fn on_message(this: &Rc<RefCell<Self>>, message: ClientMessage) {
        match message {
            ClientMessage::Hello { protocol, .. } => {
                let mut session = this.borrow_mut();
                session.private_editors = protocol.is_some_and(|version| version >= protocol::PRIVATE_EDITORS);
                session.send(ServerMessage::Welcome {
                    version: protocol::version(),
                    frontend: session.frontend,
                    computer: this_computer(),
                    home: dirs::home_dir(),
                    protocol: Some(protocol::PROTOCOL),
                    openings: session.ide().map(|ide| ide.read().plugins().project_file_openings()).unwrap_or_default(),
                    forms: session.ide().map(|ide| ide.read().creation_forms(None)).unwrap_or_default(),
                    looks: session.ide().map(|ide| ide.read().plugins().looks()).unwrap_or_default(),
                });
            }
            ClientMessage::Request { id, request } => Self::on_request(this, id, request),
            ClientMessage::Tunnel { tunnel, message } => {
                if let Some(tunnel) = this.borrow().tunnels.get(&tunnel) {
                    tunnel.say(message);
                }
            }
            ClientMessage::CloseTunnel { tunnel } => {
                this.borrow_mut().tunnels.remove(&tunnel);
            }
            ClientMessage::Chat { chat, frame } => {
                if let Some(chat) = this.borrow().chats.get(&chat) {
                    chat.say(frame);
                }
            }
            ClientMessage::UnwatchNavigation { watch } => {
                let mut session = this.borrow_mut();
                if session.navigation.as_ref().is_some_and(|(id, _)| *id == watch) {
                    session.navigation = None;
                }
            }
            ClientMessage::UnwatchTerminal { watch } => {
                this.borrow_mut().terminals.remove(&watch);
            }
            ClientMessage::CloseChat { chat } => {
                this.borrow_mut().chats.remove(&chat);
            }
        }
    }

    fn on_request(this: &Rc<RefCell<Self>>, id: u64, request: Request) {
        match request {
            Request::WatchNavigation { watch, path, thread } => {
                let mut session = this.borrow_mut();
                session.navigation = Some((watch, None));
                let binding = thread.map(|(thread, revision)| session.binding_of(path.clone(), thread, Some(revision)));
                let this = this.clone();
                runtime::spawn(async move {
                    let found = match binding {
                        Some(found) => found.await.map(Some),
                        None => Ok(None),
                    };
                    Self::answer(&this, id, |session| {
                        anyhow::ensure!(matches!(session.navigation, Some((n, _)) if n == watch), "Watch cancelled");
                        let workspace = session.watched_workspace(&path, found?)?;
                        let out = session.out.clone();
                        let navigate: Rc<code_code_core::workspace::Navigate> = Rc::new(move |path, line, column| {
                            let message = ServerMessage::Navigate { watch, path: path.to_owned(), line, column };
                            if let Ok(value) = protocol::encode(&message) {
                                let _ = out.try_send(value);
                            }
                        });
                        workspace.update(|w| w.follow_navigation(session.frontend, &navigate));
                        session.navigation = Some((watch, Some(navigate)));
                        Ok(Response::Reply(Reply::Done))
                    });
                }).detach();
            }
            Request::WatchTerminal { watch, path, thread, tab } => {
                let mut session = this.borrow_mut();
                if session.terminals.contains_key(&watch) {
                    session.respond(id, Err(anyhow::anyhow!("Already watching this terminal")));
                    return;
                }
                session.terminals.insert(watch, None);
                let binding = thread.map(|(thread, revision)| session.binding_of(path.clone(), thread, Some(revision)));
                let this = this.clone();
                runtime::spawn(async move {
                    let found = match binding {
                        Some(found) => found.await.map(Some),
                        None => Ok(None),
                    };
                    Self::answer(&this, id, |session| {
                        anyhow::ensure!(session.terminals.remove(&watch).is_some(), "Watch cancelled");
                        session.watch_terminal(watch, path, found?, tab)
                    });
                }).detach();
            }
            Request::TerminalInput { watch, action } => {
                let session = this.borrow();
                let Some(view) = session.terminals.get(&watch).and_then(Option::as_ref) else {
                    return session.respond(id, Err(anyhow::anyhow!("The terminal closed")));
                };
                let Some(workspace) = view.workspace.upgrade() else {
                    return session.respond(id, Err(project_closed()));
                };
                let pending = workspace.update(|w| w.apply(session.frontend, Command::Terminal { id: view.terminal, action }));
                Self::answer_later(this, id, Box::pin(async move { pending.await.map(Response::Reply) }));
            }
            Request::Command { workspace, command } => {
                let tab = matches!(command, Command::CloseDocument { .. } | Command::CloseOthers { .. }
                    | Command::ActivateById { .. } | Command::MoveById { .. });
                let pending = this.borrow().command(workspace, command);
                let this = this.clone();
                runtime::spawn(async move {
                    let result = match pending {
                        Ok(pending) => pending.await.map(Response::Reply),
                        Err(error) => Err(error),
                    };
                    let mut session = this.borrow_mut();
                    // A client retires a projected gesture on its reply. The
                    // workspace event can still be queued at this point.
                    if tab && let Some(attached) = session.attached.get_mut(&workspace) {
                        attached.mark_changed();
                    }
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
            Request::TestForm { kind, values } => {
                let test = this.borrow().ide().map(|ide| ide.read().test_form(None, &kind, &values));
                let this = this.clone();
                runtime::spawn(async move {
                    let result = match test {
                        Ok(test) => test.await.map(Response::Tested),
                        Err(error) => Err(error),
                    };
                    this.borrow().respond(id, result);
                })
                .detach();
            }
            Request::CreateProject { kind, values } => Self::answer(this, id, |session| session.create_project(&kind, &values)),
            Request::EditForm { path } => Self::answer(this, id, |session| session.edit_form(&path)),
            Request::EditProject { path, values } => Self::answer(this, id, |session| session.edit_project(&path, &values)),
            Request::ListProjects => Self::answer(this, id, |session| Ok(Response::Projects(session.projects()?))),
            Request::WatchProjects => Self::answer(this, id, |session| {
                let projects = session.projects()?;
                Ok(Response::Projects(session.watched_projects.watch(projects)))
            }),
            Request::WatchMachines => Self::answer(this, id, |session| {
                let machines = session.machines()?;
                Ok(Response::Machines(session.watched_machines.watch(machines)))
            }),
            Request::OpenTunnel { machine, hello } => Self::answer(this, id, |session| session.open_tunnel(machine, hello)),
            Request::OpenChat => Self::answer(this, id, Self::open_chat),
            Request::CloseProject { path, discard } => Self::answer(this, id, |session| session.close_project(&path, discard)),
            Request::ReviewClose { path } => Self::answer(this, id, |session| session.review_close(&path)),
            Request::CloseReviewed { review, how } => {
                let closing = this.borrow_mut().close_reviewed(review, how);
                Self::answer_later(this, id, closing);
            }
            Request::OpenProject { path } => Self::answer(this, id, |session| session.open_project(path)),
            Request::ListDirectory { path } => Self::answer(this, id, |session| session.list_directory(path)),
            Request::Attach { path } => Self::answer(this, id, |session| session.attach(path)),
            Request::AttachThread { project_path, thread_id, expected_revision } => Self::attach_thread(this, id, project_path, thread_id, expected_revision),
            Request::ThreadTool { project_path, thread_id, name, args, expected_revision } => {
                let (found, tools) = { (this.borrow().binding_of(project_path, thread_id, expected_revision), this.borrow().tools.clone()) };
                let this = this.clone();
                runtime::spawn(async move {
                    let result = match found.await {
                        Ok(binding) => tools.call_in_thread(binding, name, args).await.map(Response::Tool).map_err(anyhow::Error::msg),
                        Err(error) => Err(error),
                    };
                    this.borrow().respond(id, result);
                })
                .detach();
            }
            Request::NewThread { project_path } => {
                let proposing = this.borrow().new_thread(project_path);
                Self::answer_later(this, id, proposing);
            }
            Request::ThreadChoices { project_path } => {
                let listing = this.borrow().thread_choices(project_path);
                Self::answer_later(this, id, listing);
            }
            Request::ConfigureThread { project_path, choice, values } => {
                let configuring = this.borrow().configure_thread(project_path, choice, values);
                Self::answer_later(this, id, configuring);
            }
            Request::Detach { workspace } => Self::answer(this, id, |session| {
                session.detach(workspace);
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

    /// Answer request `id` with what `answering` answers, once it does.
    fn answer_later(this: &Rc<RefCell<Self>>, id: u64, answering: LocalFuture<anyhow::Result<Response>>) {
        let this = this.clone();
        runtime::spawn(async move {
            let result = answering.await;
            this.borrow().respond(id, result);
        })
        .detach();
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
        let program = self.hosts.program_or_default(&machine);
        let tunnel = self.next_tunnel;
        self.next_tunnel += 1;
        self.tunnels.insert(tunnel, Tunnel::open(tunnel, &machine, program, hello, self.out.clone()));
        Ok(Response::Tunnel { tunnel })
    }

    /// Connect to the agent-chat host here; what it says goes to the client through the new chat.
    fn open_chat(&mut self) -> anyhow::Result<Response> {
        let chat = self.next_chat;
        self.next_chat += 1;
        self.chats.insert(chat, Chat::open(chat, self.out.clone())?);
        Ok(Response::Chat { chat })
    }

    /// Close the project at `path`, unless anything is unsaved in its workspaces: the
    /// client throws unsaved changes away only once it reviewed them ([`Self::review_close`]).
    fn close_project(&self, path: &Path, discard: bool) -> anyhow::Result<Response> {
        let ide = self.ide()?;
        let ix = self.project_index(&ide, path)?;
        ide.update(|ide| ide.close_local_project(ix, false)).map_err(|error| match discard {
            true => anyhow::anyhow!("{error:#}. They are thrown away only once reviewed: update code-code on the machine closing it"),
            false => error,
        })?;
        Ok(Response::Reply(Reply::Done))
    }

    /// What the project at `path` has unsaved in all its workspaces, kept to close it by.
    fn review_close(&mut self, path: &Path) -> anyhow::Result<Response> {
        let ide = self.ide()?;
        let ix = self.project_index(&ide, path)?;
        let review = ide.read().review_close(ix)?;
        let unsaved = review.dirty.iter().map(|document| UnsavedDocument { path: document.path.clone(), place: document.place.label() }).collect();
        // A dialog can outlive its connection. A new session must never
        // interpret a confirmation from the previous session as its own.
        let id = uuid::Uuid::new_v4().as_u64_pair().1;
        self.reviews.retain(|_, previous| previous.owner != review.owner);
        self.reviews.insert(id, review);
        Ok(Response::CloseReview(RemoteCloseReview { review: id, unsaved }))
    }

    /// Close the project the review `review` reviewed, as `how` says; the review is used
    /// up either way.
    fn close_reviewed(&mut self, review: u64, how: ReviewedClose) -> LocalFuture<anyhow::Result<Response>> {
        let (ide, review) = (self.ide(), self.reviews.remove(&review));
        Box::pin(async move {
            let ide = ide?;
            let review = review.ok_or_else(|| anyhow::anyhow!("That review of unsaved files is gone: review them again"))?;
            match how {
                ReviewedClose::Save => Ide::save_and_close(&ide, &review).await?,
                ReviewedClose::Discard => ide.update(|ide| ide.close_reviewed(&review, CloseDecision::Discard))?,
            }
            Ok(Response::Reply(Reply::Done))
        })
    }

    fn open_project(&self, path: PathBuf) -> anyhow::Result<Response> {
        let ide = self.ide()?;
        let opened = ide.update(|ide| ide.add_project(path))?;
        Ok(Response::Project(info_of(&ide.read().projects()[opened.index])))
    }

    fn create_project(&self, kind: &str, values: &FormValues) -> anyhow::Result<Response> {
        let ide = self.ide()?;
        let opened = ide.update(|ide| ide.add_created_project(kind, values))?;
        Ok(Response::Project(info_of(&ide.read().projects()[opened.index])))
    }

    fn edit_form(&self, path: &Path) -> anyhow::Result<Response> {
        let ide = self.ide()?;
        let ix = self.project_index(&ide, path)?;
        let form = ide.read().local_edit_form(ix)?;
        Ok(Response::Form(form))
    }

    /// Change the project at `path` to `values`; it opens again with them, so the client
    /// is told its workspace closed before it hears the answer.
    fn edit_project(&mut self, path: &Path, values: &FormValues) -> anyhow::Result<Response> {
        let ide = self.ide()?;
        let ix = self.project_index(&ide, path)?;
        ide.update(|ide| ide.edit_local_project(ix, values))?;
        self.drop_closed();
        Ok(Response::Reply(Reply::Done))
    }

    /// Where the project of this machine at `path` is in the list.
    fn project_index(&self, ide: &Model<Ide>, path: &Path) -> anyhow::Result<usize> {
        ide.read().index_here(path).ok_or_else(|| anyhow::anyhow!("No project {} is open there", path.display()))
    }

    fn list_directory(&self, path: Option<PathBuf>) -> anyhow::Result<Response> {
        let ide = self.ide()?;
        let listing = list_directory(ide.read().plugins(), path)?;
        Ok(Response::Directory(listing))
    }

    fn attach(&mut self, path: PathBuf) -> anyhow::Result<Response> {
        let ide = self.ide()?;
        let workspace = ide.update(|ide| {
            let opened = ide.add_project(path)?;
            ide.loaded_workspace(opened.index)
        })?;
        Ok(Response::Attached { workspace: self.subscribe(&workspace), revision: None })
    }

    /// The client detached `workspace` once: it is no longer sent once every attach of
    /// it was detached.
    fn detach(&mut self, workspace: WorkspaceId) {
        if self.attached.get_mut(&workspace).is_some_and(|attached| !attached.detach()) {
            self.attached.remove(&workspace);
        }
    }

    /// The client shows `workspace` from now on, once more if it did already; its id.
    fn subscribe(&mut self, workspace: &Model<Workspace>) -> WorkspaceId {
        let id = workspace.read().id();
        match self.attached.get_mut(&id) {
            Some(attached) => attached.attach_again(),
            None => {
                self.attached.insert(id, Attached::new(workspace, self.private_editors.then_some(self.frontend)));
            }
        }
        id
    }

    /// Show the client the workspace thread `thread` of the chat of the project at
    /// `path` works in, as the chat's host here says, from now on, unless it works
    /// elsewhere than at `expected` (when given). Nothing this machine shows changes.
    fn attach_thread(this: &Rc<RefCell<Self>>, id: u64, path: PathBuf, thread: String, expected: Option<u64>) {
        let found = this.borrow().binding_of(path, thread, expected);
        let this = this.clone();
        runtime::spawn(async move {
            let result = match found.await {
                Ok(binding) => this.borrow_mut().attach_bound(&binding),
                Err(error) => Err(error),
            };
            let mut session = this.borrow_mut();
            session.respond(id, result);
            session.flush();
        })
        .detach();
    }

    /// What the chat's host here keeps of thread `thread`, which must work in a
    /// workspace of the project at `path`, open here, where it worked at revision
    /// `expected`. Only the host decides where the thread works.
    fn binding_of(&self, path: PathBuf, thread: String, expected: Option<u64>) -> LocalFuture<anyhow::Result<ThreadBinding>> {
        let open = self.ide().and_then(|ide| self.project_index(&ide, &path));
        let lookup = self.tools.thread_binding(thread.clone());
        Box::pin(async move {
            open?;
            let expected = protocol::required_revision(expected)?;
            let binding = lookup.await.map_err(anyhow::Error::msg)?;
            let binding = binding.ok_or_else(|| anyhow::anyhow!("Thread {thread} works in no project's workspace"))?;
            anyhow::ensure!(same_path(&binding.project, &path), "Thread {thread} was made for {}, not {}", binding.project.display(), path.display());
            anyhow::ensure!(binding.revision == expected, "Thread {thread} works elsewhere since (revision {}, not {expected}): look again where it works", binding.revision);
            Ok(binding)
        })
    }

    /// What a person's new thread of the chat of the project at `path`, open here, is
    /// made with, as the project's plugin proposes it.
    fn new_thread(&self, path: PathBuf) -> LocalFuture<anyhow::Result<Response>> {
        let proposing = self.tools.new_thread(path.clone());
        self.of_open_project(&path, Box::pin(async move { proposing.await.map(Response::NewThread) }))
    }

    /// The workspaces a new thread of the chat of the project at `path`, open here, can
    /// work in, as its plugin offers them now.
    fn thread_choices(&self, path: PathBuf) -> LocalFuture<anyhow::Result<Response>> {
        let listing = self.tools.thread_choices(path.clone());
        self.of_open_project(&path, Box::pin(async move { listing.await.map(Response::ThreadChoices) }))
    }

    /// The workspace of a person's new thread of the chat of the project at `path`,
    /// open here, of the choice `choice`, checked and set up with `values` of its form.
    fn configure_thread(&self, path: PathBuf, choice: String, values: FormValues) -> LocalFuture<anyhow::Result<Response>> {
        let configuring = self.tools.configure_thread(path.clone(), choice, values);
        self.of_open_project(&path, Box::pin(async move { configuring.await.map(Response::PreparedThread) }))
    }

    /// What `answering` answers of the project at `path`, unless it is not open here.
    fn of_open_project(&self, path: &Path, answering: LocalFuture<Result<Response, String>>) -> LocalFuture<anyhow::Result<Response>> {
        let open = self.ide().and_then(|ide| self.project_index(&ide, path));
        Box::pin(async move {
            open?;
            answering.await.map_err(anyhow::Error::msg)
        })
    }

    /// Attach the workspace the thread of `binding` works in, opened if need be; its
    /// project, which the client named, must still be open here.
    fn attach_bound(&mut self, binding: &ThreadBinding) -> anyhow::Result<Response> {
        let ide = self.ide()?;
        let ix = self.project_index(&ide, &binding.project)?;
        let workspace = ide.update(|ide| ide.thread_workspace(ix, binding))?;
        Ok(Response::Attached { workspace: self.subscribe(&workspace), revision: Some(binding.revision) })
    }

    fn workspace(&self, id: WorkspaceId) -> anyhow::Result<Model<Workspace>> {
        self.attached.get(&id).and_then(Attached::workspace).ok_or_else(project_closed)
    }

    /// Have an attached workspace do what the client asks, as its own frontend; a branch
    /// switch changes the files of every workspace of the checkout, so it goes through
    /// the IDE's check of them.
    fn command(&self, id: WorkspaceId, command: Command) -> anyhow::Result<Pending> {
        let model = self.workspace(id)?;
        if let Command::SwitchBranch { branch } = command {
            let ide = self.ide()?;
            return Ok(Box::pin(async move { switch_checkout_branch(&ide, &model, branch).await.map(|()| Reply::Done) }));
        }
        Ok(model.update(|w| w.apply(self.frontend, command)))
    }

    /// Change a document's text as the client's editor did, unless someone else
    /// changed it since the version the client changed: then the client gets the
    /// whole text again.
    fn edit_document(&mut self, workspace: WorkspaceId, id: DocumentId, base: u64, delta: TextDelta) -> anyhow::Result<Reply> {
        let frontend = self.frontend;
        self.attached.get_mut(&workspace).ok_or_else(project_closed)?.edit(frontend, id, base, delta)
    }

    fn watched_workspace(&self, path: &Path, binding: Option<ThreadBinding>) -> anyhow::Result<Model<Workspace>> {
        let ide = self.ide()?;
        let ix = self.project_index(&ide, path)?;
        ide.update(|ide| match binding {
            Some(binding) => ide.thread_workspace(ix, &binding),
            None => ide.loaded_workspace(ix),
        })
    }

    fn watch_terminal(&mut self, watch: u64, path: PathBuf, binding: Option<ThreadBinding>, tab: String) -> anyhow::Result<Response> {
        let model = self.watched_workspace(&path, binding)?;
        let workspace = model.read();
        let terminal = workspace.terminals().iter().find(|t| terminal_tab_id(t.id()) == tab)
            .ok_or_else(|| anyhow::anyhow!("The terminal closed"))?;
        self.terminals.insert(watch, Some(WatchedTerminal {
            workspace: model.downgrade(), id: workspace.id(), terminal: terminal.id(),
            sent: TerminalScreen::default(), size: None, dirty: true,
        }));
        Ok(Response::Reply(Reply::Done))
    }

    fn flush_terminals(&mut self) {
        self.terminals.retain(|watch, slot| {
            let Some(view) = slot else {
                return true;
            };
            if !std::mem::take(&mut view.dirty) {
                return true;
            }
            let now = view.workspace.upgrade().and_then(|w| {
                let w = w.read();
                let terminal = w.terminal(view.terminal)?;
                Some((terminal.size(), terminal.screen()))
            });
            let frame = if let Some((size, screen)) = now {
                if view.size == Some(size) && screen == view.sent {
                    return true;
                }
                let delta = ScreenDelta::between(&view.sent, &screen);
                view.sent = screen;
                view.size = Some(size);
                Some((size, delta))
            } else {
                None
            };
            let open = frame.is_some();
            let message = ServerMessage::TerminalFrame { watch: *watch, frame };
            if let Ok(value) = protocol::encode(&message) {
                return self.out.try_send(value).is_ok() && open;
            }
            if let Ok(value) = protocol::encode(&ServerMessage::TerminalFrame { watch: *watch, frame: None }) {
                let _ = self.out.try_send(value);
            }
            false
        });
    }

    fn on_event(this: &Rc<RefCell<Self>>, event: Event) {
        let mut session = this.borrow_mut();
        match event {
            Event::WorkspaceChanged(workspace) | Event::TerminalChanged { workspace, .. } => {
                let mut changed = false;
                for view in session.terminals.values_mut().flatten().filter(|v| v.id == workspace) {
                    if matches!(event, Event::TerminalChanged { terminal, .. } if terminal != view.terminal) {
                        continue;
                    }
                    view.dirty = true;
                    changed = true;
                }
                if let Some(attached) = session.attached.get_mut(&workspace) {
                    if matches!(event, Event::WorkspaceChanged(_)) {
                        attached.mark_changed();
                    } else {
                        attached.mark_screen_changed();
                    }
                    changed = true;
                }
                drop(session);
                if changed {
                    Self::batch(this);
                }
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
                if !session.attached.is_empty() || !session.chats.is_empty() {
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

    /// Send what changed: at once after a quiet moment, so the echo of a key does not
    /// wait; within a burst, [`BATCH`] after the last send, with whatever else changes meanwhile.
    fn batch(this: &Rc<RefCell<Self>>) {
        let mut session = this.borrow_mut();
        if session.batching {
            return;
        }
        let wait = session.last_flush.map_or(Duration::ZERO, |at| BATCH.saturating_sub(at.elapsed()));
        if wait.is_zero() {
            session.flush();
            return;
        }
        session.batching = true;
        drop(session);
        let this = this.clone();
        runtime::spawn(async move {
            runtime::sleep(wait).await;
            this.borrow_mut().flush();
        })
        .detach();
    }

    /// Send what changed in every attached workspace.
    fn flush(&mut self) {
        self.batching = false;
        self.last_flush = Some(Instant::now());
        self.flush_terminals();
        let ids: Vec<WorkspaceId> = self.attached.keys().copied().collect();
        for id in ids {
            self.flush_one(id);
        }
    }

    /// Send what changed in workspace `id`, if anything did.
    fn flush_one(&mut self, id: WorkspaceId) {
        let Some(attached) = self.attached.get_mut(&id) else {
            return;
        };
        let Some(Unsent { update, now }) = attached.take_update() else {
            return;
        };
        match protocol::encode(&ServerMessage::Update { workspace: id, update: Box::new(update) }) {
            Ok(message) => {
                attached.sent(now);
                let _ = self.out.try_send(message);
            }
            Err(error) => {
                if attached.fell_behind() {
                    self.send(ServerMessage::Error {
                        workspace: id,
                        title: "Changes were not sent".to_string(),
                        message: format!("The machine could not send what changed in the project, which shows here as it last was: {error}"),
                    });
                }
            }
        }
    }

    /// Send the list of projects, when the client watches it and it changed.
    fn send_projects(&mut self) {
        let Ok(projects) = self.projects() else {
            return;
        };
        if let Some(projects) = self.watched_projects.changed(projects) {
            self.send(ServerMessage::Projects(projects));
        }
    }

    /// Send the machines added here, when the client watches them and they changed.
    fn send_machines(&mut self) {
        let Ok(machines) = self.machines() else {
            return;
        };
        if let Some(machines) = self.watched_machines.changed(machines) {
            self.send(ServerMessage::Machines(machines));
        }
    }

    /// Tell the client about attached workspaces whose project was closed here.
    fn drop_closed(&mut self) {
        let Some(ide) = self.ide.upgrade() else {
            return;
        };
        let loaded: Vec<WorkspaceId> = ide.read().loaded_here().iter().map(|w| w.read().id()).collect();
        self.terminals.retain(|watch, view| {
            if view.as_ref().is_some_and(|view| !loaded.contains(&view.id)) {
                if let Ok(value) = protocol::encode(&ServerMessage::TerminalFrame { watch: *watch, frame: None }) {
                    let _ = self.out.try_send(value);
                }
                return false;
            }
            true
        });
        let closed: Vec<WorkspaceId> = self.attached.keys().filter(|id| !loaded.contains(id)).copied().collect();
        for workspace in closed {
            self.attached.remove(&workspace);
            self.send(ServerMessage::Closed { workspace });
        }
    }
}

#[cfg(test)]
pub(super) mod tests {
    use std::rc::Rc;

    use std::path::{Path, PathBuf};

    use code_code_core::Ide;
    use code_code_core::events::FrontendId;
    use code_code_core::paths;
    use code_code_core::ide::{BindingState, ThreadBinding, WorkspaceKey};
    use code_code_core::plugin::fixture::{self, NotebookPlugin};
    use code_code_core::plugin::remote::{AgentTools, ReviewedClose, UnsavedDocument};
    use code_code_core::plugin::{PreparedThread, Provisioning, ThreadChoices};
    use code_code_core::runtime::LocalFuture;
    use code_code_core::runtime;
    use code_code_core::plugin::view::{FieldKind, Form, FormField, FormValues};
    use code_code_core::plugin::{FolderProject, Plugins, ProjectMaker, ProjectModel, ProjectPlugin, ToolInstall};
    use code_code_remote_protocol::{Response, ServerMessage};
    use serde_json::Value;

    use super::Session;
    use crate::hosts::Hosts;

    /// The file a note project keeps its text in.
    const NOTE_FILE: &str = "note.form";

    /// Projects made from a form of one field, `text`: a folder in `0` holding the text.
    struct NotePlugin(PathBuf);

    impl NotePlugin {
        fn form(text: &str) -> Form {
            Form { title: "Add Note".into(), fields: vec![FormField::new("text", "Text", FieldKind::Text).value(text)], submit: "Add".into(), test: None }
        }
    }

    impl ProjectPlugin for NotePlugin {
        fn kind(&self) -> &'static str {
            "note"
        }

        fn open_label(&self) -> Option<&'static str> {
            None
        }

        fn claims(&self, path: &Path) -> bool {
            path.join(NOTE_FILE).is_file()
        }

        fn open(&self, path: &Path) -> anyhow::Result<Box<dyn ProjectModel>> {
            Ok(Box::new(FolderProject::open(path)?))
        }

        fn icon(&self) -> &'static str {
            ""
        }

        fn missing_tools(&self) -> Option<ToolInstall> {
            None
        }

        fn maker(&self) -> Option<&dyn ProjectMaker> {
            Some(self)
        }
    }

    impl ProjectMaker for NotePlugin {
        fn creation_form(&self) -> Form {
            Self::form("")
        }

        fn create(&self, values: &FormValues) -> anyhow::Result<PathBuf> {
            let dir = self.0.join("note");
            std::fs::create_dir_all(&dir)?;
            self.edit(&dir, values)?;
            Ok(dir)
        }

        fn edit_form(&self, path: &Path) -> anyhow::Result<Form> {
            Ok(Self::form(&std::fs::read_to_string(path.join(NOTE_FILE))?))
        }

        fn edit(&self, path: &Path, values: &FormValues) -> anyhow::Result<()> {
            Ok(std::fs::write(path.join(NOTE_FILE), values.get("text").cloned().unwrap_or_default())?)
        }
    }

    fn note(text: &str) -> FormValues {
        FormValues::from([("text".to_string(), text.to_string())])
    }

    /// Agents' tools for a session whose client calls none.
    struct NoTools;

    impl AgentTools for NoTools {
        fn call(&self, name: String, _: Value) -> LocalFuture<Result<Value, String>> {
            Box::pin(async move { Err(format!("No tool {name} here")) })
        }

        fn thread_binding(&self, thread: String) -> LocalFuture<Result<Option<ThreadBinding>, String>> {
            Box::pin(async move { Err(format!("No thread {thread} here")) })
        }

        fn call_in_thread(&self, _: ThreadBinding, name: String, _: Value) -> LocalFuture<Result<Value, String>> {
            Box::pin(async move { Err(format!("No tool {name} here")) })
        }

        fn new_thread(&self, project: PathBuf) -> LocalFuture<Result<Value, String>> {
            Box::pin(async move { Err(format!("No chat for {} here", project.display())) })
        }

        fn thread_choices(&self, project: PathBuf) -> LocalFuture<Result<ThreadChoices, String>> {
            Box::pin(async move { Err(format!("No chat for {} here", project.display())) })
        }

        fn configure_thread(&self, project: PathBuf, _: String, _: FormValues) -> LocalFuture<Result<PreparedThread, String>> {
            Box::pin(async move { Err(format!("No chat for {} here", project.display())) })
        }
    }

    /// Agents' tools of a machine whose chat's host keeps the threads `0`; a tool
    /// answers which thread's workspace it ran on.
    pub(crate) struct Threads(pub(crate) Vec<ThreadBinding>);

    impl AgentTools for Threads {
        fn call(&self, name: String, _: Value) -> LocalFuture<Result<Value, String>> {
            Box::pin(async move { Err(format!("{name} names no thread")) })
        }

        fn thread_binding(&self, thread: String) -> LocalFuture<Result<Option<ThreadBinding>, String>> {
            let kept = self.0.iter().find(|binding| binding.thread == thread).cloned();
            Box::pin(async move { Ok(kept) })
        }

        fn call_in_thread(&self, binding: ThreadBinding, name: String, _: Value) -> LocalFuture<Result<Value, String>> {
            Box::pin(async move { Ok(serde_json::json!({ "tool": name, "thread": binding.thread })) })
        }

        fn new_thread(&self, project: PathBuf) -> LocalFuture<Result<Value, String>> {
            Box::pin(async move { Ok(serde_json::json!({ "project": project })) })
        }

        fn thread_choices(&self, _: PathBuf) -> LocalFuture<Result<ThreadChoices, String>> {
            Box::pin(async move { Ok(ThreadChoices::original_only()) })
        }

        fn configure_thread(&self, project: PathBuf, choice: String, _: FormValues) -> LocalFuture<Result<PreparedThread, String>> {
            let prepared = PreparedThread { project, kind: fixture::KIND.into(), files: false, choice, provisioning: Provisioning::NewInstance, configured: Default::default(), pinned: false };
            Box::pin(async move { Ok(prepared) })
        }
    }

    /// Why `result` failed; empty when it did not.
    fn refusal<T>(result: anyhow::Result<T>) -> String {
        result.err().map(|error| format!("{error:#}")).unwrap_or_default()
    }

    /// A notebook's thread `thread`, working in a notebook of its own.
    pub(crate) fn own_notebook(thread: &str, project: &Path) -> ThreadBinding {
        ThreadBinding {
            thread: thread.into(),
            project: project.to_path_buf(),
            kind: fixture::KIND.into(),
            choice: fixture::SCRATCH.into(),
            provisioning: Provisioning::NewInstance,
            settings: None,
            label: None,
            cwd: project.to_path_buf(),
            checkout: None,
            state: BindingState::Ready,
            revision: 1,
        }
    }

    #[cfg(unix)]
    #[test]
    fn watches_an_inactive_pty_without_selecting_it_or_attaching_documents() {
        use code_code_core::terminal::{TerminalScreen, TerminalSize};
        use code_code_core::workspace::TerminalAction;
        use code_code_remote_protocol::{ClientMessage, Request, decode, encode};
        use std::time::Duration;

        let dir = std::env::temp_dir().join(format!("code-code-pty-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir(&dir).unwrap();
        let dir = paths::canonical(&dir).unwrap();
        let ide = Ide::in_memory(Plugins::new(Vec::new(), Vec::new()));
        ide.update(|ide| ide.open_project(dir.clone())).unwrap();
        let workspace = ide.update(|ide| ide.loaded_workspace(0)).unwrap();
        let (shown, other) = workspace.update(|w| {
            w.open_terminal(None, None, true).unwrap();
            let shown = w.active_panel_tab();
            let ix = w.open_terminal(None, None, false).unwrap();
            (shown, w.panel_tabs()[ix].id.clone())
        });
        let (send, receive) = crate::server::session_in_process(&ide, Rc::new(Threads(Vec::new())));
        let ask = |id, request| send.try_send(encode(&ClientMessage::Request { id, request }).unwrap()).unwrap();
        ask(1, Request::WatchTerminal { watch: 7, path: dir.clone(), thread: None, tab: other });
        let fit = TerminalSize { columns: 64, lines: 12, ..Default::default() };
        let run = async {
            let mut screen = TerminalScreen::default();
            let mut sent = false;
            let mut closed = false;
            loop {
                match decode::<ServerMessage>(receive.recv().await.unwrap()).unwrap() {
                    ServerMessage::Response { result, .. } => { result.unwrap(); }
                    ServerMessage::TerminalFrame { watch: 7, frame: Some((size, delta)) } => {
                        delta.apply(&mut screen).unwrap();
                        if !sent {
                            ask(2, Request::TerminalInput { watch: 7, action: TerminalAction::Resize(fit) });
                            ask(3, Request::TerminalInput { watch: 7, action: TerminalAction::Type(b"printf 'cc%s\\n' terminal\r".to_vec()) });
                            sent = true;
                        }
                        if !closed && size == fit && screen.lines.iter().any(|line| line.text.contains("ccterminal")) {
                            assert_eq!(workspace.read().active_panel_tab(), shown);
                            ask(4, Request::TerminalInput { watch: 7, action: TerminalAction::Type(b"exit\r".to_vec()) });
                            closed = true;
                        }
                    }
                    ServerMessage::TerminalFrame { watch: 7, frame: None } => {
                        assert!(closed);
                        break;
                    }
                    _ => panic!("unexpected message while watching just a terminal"),
                }
            }
        };
        runtime::block_on(smol::future::or(run, async {
            runtime::sleep(Duration::from_secs(10)).await;
            panic!("Timed out waiting for the PTY");
        }));
        workspace.update(|w| w.close_panel_tab(shown.unwrap())).unwrap();
        std::fs::remove_dir(&dir).unwrap();
    }

    #[test]
    fn two_clients_attach_different_threads_without_changing_what_shows_here() {
        let dir = std::env::temp_dir().join(format!("code-code-host-threads-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let dir = paths::canonical(&dir).unwrap();
        std::fs::write(dir.join(fixture::MARKER), "").unwrap();
        let ide = Ide::in_memory(Plugins::new(vec![Box::new(NotebookPlugin)], Vec::new()));
        ide.update(|ide| ide.open_project(dir.clone())).unwrap();
        let tools = Rc::new(Threads(vec![own_notebook("t1", &dir), own_notebook("t2", &dir), own_notebook("elsewhere", &dir.join("other"))]));
        let session = || Session::new(ide.downgrade(), smol::channel::unbounded().0, tools.clone(), Hosts::default());
        let attach = |session: &mut Session, thread: &str| {
            let binding = runtime::block_on(session.binding_of(dir.clone(), thread.into(), Some(1)))?;
            match session.attach_bound(&binding)? {
                Response::Attached { workspace, revision } => Ok((workspace, revision)),
                _ => anyhow::bail!("not attached"),
            }
        };
        let (mut one, mut two) = (session(), session());
        let shown = ide.read().active();

        let (first, revision) = attach(&mut one, "t1").unwrap();
        let (second, _) = attach(&mut two, "t2").unwrap();
        assert_eq!(revision, Some(1));
        assert_ne!(first, second);
        assert_eq!(attach(&mut one, "t1").unwrap().0, first, "the thread's workspace opened twice");
        one.detach(first);
        assert!(one.attached.contains_key(&first), "detaching one attach stopped the other");
        one.detach(first);
        assert!(!one.attached.contains_key(&first));
        let unversioned = runtime::block_on(one.binding_of(dir.clone(), "t1".into(), None));
        assert!(refusal(unversioned).contains("Update"));
        let moved = runtime::block_on(one.binding_of(dir.clone(), "t1".into(), Some(2)));
        assert!(refusal(moved).contains("works elsewhere since"));
        assert_eq!((ide.read().active(), ide.read().selected_thread()), (shown, None), "attaching a thread's workspace showed it here");
        assert_eq!(ide.read().projects().len(), 1, "a thread's workspace was listed as a project");
        assert_eq!(ide.read().owner_of(second), Some((0, WorkspaceKey::Instance("t2".into()))));

        assert!(refusal(attach(&mut one, "elsewhere")).contains("was made for"));
        assert!(refusal(attach(&mut one, "unknown")).contains("no project's workspace"));
        let closed = runtime::block_on(two.binding_of(dir.join("closed"), "t2".into(), None));
        assert!(refusal(closed).contains("No project"));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_new_thread_is_proposed_by_this_machine_for_a_project_open_here_only() {
        let dir = std::env::temp_dir().join(format!("code-code-host-new-thread-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let dir = paths::canonical(&dir).unwrap();
        std::fs::write(dir.join(fixture::MARKER), "").unwrap();
        let ide = Ide::in_memory(Plugins::new(vec![Box::new(NotebookPlugin)], Vec::new()));
        ide.update(|ide| ide.open_project(dir.clone())).unwrap();
        let session = Session::new(ide.downgrade(), smol::channel::unbounded().0, Rc::new(Threads(Vec::new())), Hosts::default());

        let Ok(Response::NewThread(proposed)) = runtime::block_on(session.new_thread(dir.clone())) else {
            panic!("no new thread proposed for a project open here");
        };
        assert_eq!(proposed, serde_json::json!({ "project": dir }));
        let closed = runtime::block_on(session.new_thread(dir.join("closed")));
        assert!(refusal(closed).contains("No project"));

        let Ok(Response::ThreadChoices(choices)) = runtime::block_on(session.thread_choices(dir.clone())) else {
            panic!("no choices listed for a project open here");
        };
        assert_eq!(choices, ThreadChoices::original_only());
        let Ok(Response::PreparedThread(prepared)) = runtime::block_on(session.configure_thread(dir.clone(), fixture::SANDBOX.into(), FormValues::new())) else {
            panic!("no workspace set up for a project open here");
        };
        assert_eq!((prepared.project, prepared.choice.as_str()), (dir.clone(), fixture::SANDBOX));
        assert!(refusal(runtime::block_on(session.thread_choices(dir.join("closed")))).contains("No project"));
        assert!(refusal(runtime::block_on(session.configure_thread(dir.join("closed"), fixture::SANDBOX.into(), FormValues::new()))).contains("No project"));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_project_with_unsaved_changes_no_client_shows_closes_only_as_reviewed() {
        close_hidden_workspace(ReviewedClose::Discard, "original");
        close_hidden_workspace(ReviewedClose::Save, "changed since reconnect");
    }

    /// Close a project with an unsaved file in a hidden workspace after a reconnect.
    fn close_hidden_workspace(how: ReviewedClose, expected: &str) {
        let dir = std::env::temp_dir().join(format!("code-code-host-close-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let dir = paths::canonical(&dir).unwrap();
        std::fs::write(dir.join(fixture::MARKER), "").unwrap();
        let file = dir.join("note.txt");
        std::fs::write(&file, "original").unwrap();
        let ide = Ide::in_memory(Plugins::new(vec![Box::new(NotebookPlugin)], Vec::new()));
        let index = ide.update(|ide| ide.open_project(dir.clone())).unwrap().index;
        let child = ide.update(|ide| ide.thread_workspace(index, &own_notebook("t1", &dir))).unwrap();
        let write = |text: &str| child.update(|w| w.write_file(&file, text.into(), false, FrontendId::next())).unwrap();
        write("unsaved");
        let (out, _client) = smol::channel::unbounded();
        let mut session = Session::new(ide.downgrade(), out, Rc::new(NoTools), Hosts::default());
        let listed = || ide.read().projects().iter().any(|project| project.path() == dir);

        let refused = refusal(session.close_project(&dir, false));
        assert!(refused.contains("note.txt"), "the refusal does not name the unsaved file: {refused}");
        assert!(refusal(session.close_project(&dir, true)).contains("only once reviewed"));
        assert!(listed());

        let review = |session: &mut Session| match session.review_close(&dir) {
            Ok(Response::CloseReview(review)) => review,
            _ => panic!("no review"),
        };
        let first = review(&mut session);
        assert_eq!(first.unsaved, vec![UnsavedDocument { path: file.clone(), place: "thread t1's own".into() }]);
        write("changed after the review");
        let stale = runtime::block_on(session.close_reviewed(first.review, ReviewedClose::Discard));
        assert!(refusal(stale).contains("changed since it was reviewed"));
        assert!(refusal(runtime::block_on(session.close_reviewed(first.review, ReviewedClose::Discard))).contains("review them again"));
        assert!(listed());

        let before_reconnect = review(&mut session);
        drop(session);
        write("changed since reconnect");
        let (out, _client) = smol::channel::unbounded();
        let mut session = Session::new(ide.downgrade(), out, Rc::new(NoTools), Hosts::default());
        let second = review(&mut session);
        assert!(runtime::block_on(session.close_reviewed(before_reconnect.review, ReviewedClose::Discard)).is_err());
        assert!(listed());
        runtime::block_on(session.close_reviewed(second.review, how)).unwrap();
        assert!(!listed());
        assert_eq!(std::fs::read_to_string(&file).unwrap(), expected);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_project_made_from_a_form_is_made_and_changed_there() {
        let dir = std::env::temp_dir().join(format!("code-code-host-form-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let dir = paths::canonical(&dir).unwrap();
        let ide = Ide::in_memory(Plugins::new(vec![Box::new(NotePlugin(dir.clone()))], Vec::new()));
        let (out, client) = smol::channel::unbounded();
        let mut session = Session::new(ide.downgrade(), out, Rc::new(NoTools), Hosts::default());

        let Ok(Response::Project(made)) = session.create_project("note", &note("first")) else {
            panic!("the note was not made");
        };
        assert_eq!(made.kind, "note");
        assert_eq!(ide.read().active(), None, "making a project for a client showed it there");
        let Ok(Response::Form(form)) = session.edit_form(&made.path) else {
            panic!("the note's form was not given");
        };
        assert_eq!(form.fields[0].value, "first");

        let Ok(Response::Attached { workspace, .. }) = session.attach(made.path.clone()) else {
            panic!("the note was not attached");
        };
        session.edit_project(&made.path, &note("second")).unwrap();
        let heard: Vec<ServerMessage> = std::iter::from_fn(|| client.try_recv().ok()).filter_map(|message| code_code_remote_protocol::decode(message).ok()).collect();
        assert!(
            heard.iter().any(|message| matches!(message, ServerMessage::Closed { workspace: closed } if *closed == workspace)),
            "the client was not told its workspace of the note closed"
        );
        assert!(ide.read().projects().iter().any(|project| project.path() == made.path), "the changed note left the list");
        let Ok(Response::Form(form)) = session.edit_form(&made.path) else {
            panic!("the changed note's form was not given");
        };
        assert_eq!(form.fields[0].value, "second");
        let _ = std::fs::remove_dir_all(&dir);
    }
}
