//! One client's session: what it asks is answered here, on the engine's thread, and
//! what changes in the engine is sent to it.

mod projects;
mod sent_tests;
#[cfg(test)]
pub(super) mod tests;
mod threads;
mod watches;

use std::cell::RefCell;
use std::collections::HashMap;
use std::path::PathBuf;
use std::rc::Rc;
use std::time::{Duration, Instant};

use code_code_core::Ide;
use code_code_core::events::{DocumentId, Event, FrontendId, WorkspaceId};
use code_code_core::ide::{CloseReview, switch_checkout_branch};
use code_code_core::plugin::remote::{AgentTools, Caller, Callers, Dismissal, RemoteProjectInfo, this_computer};
use code_code_core::runtime::{self, LocalFuture, Model, Task, WeakModel};
use code_code_core::workspace::{Command, Navigate, Pending, Reply, Workspace};
use code_code_remote_protocol::text::TextDelta;
use code_code_remote_protocol::{self as protocol, ClientMessage, Hello, PRIVATE_EDITORS, Peer, Request, Response, ServerMessage, TUNNEL_QUESTIONS, Welcome};
use serde_json::Value;
use smol::channel::{Receiver, Sender};

use super::attached::{Attached, Unsent, project_closed};
use super::chat::Chat;
use super::load;
use super::tunnel::Tunnel;
use super::window::ClientWindow;
use crate::hosts::{Hosts, Reach};
use sent_tests::ClientTests;
use watches::WatchedTerminal;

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
    /// The client, as it said it is.
    caller: Caller,
    /// Whether the client edits in tabs of its own.
    private_editors: bool,
    /// Whether the client asks its user what `ssh` asks here to reach a machine for it.
    answers_ssh: bool,
    /// The watch of the jumps in a workspace, following them once the workspace was found.
    navigation: Option<(u64, Option<Rc<Navigate>>)>,
    out: Sender<Value>,
    tools: Rc<dyn AgentTools>,
    /// The connections to the machines added here, where code-code is on them, and the
    /// passwords known for them.
    hosts: Hosts,
    attached: HashMap<WorkspaceId, Attached>,
    /// The terminals the client watches, by watch; `None` while its workspace is looked up.
    terminals: HashMap<u64, Option<WatchedTerminal>>,
    /// The reviews of unsaved files the client asked for to close a project by, by id.
    reviews: HashMap<u64, CloseReview>,
    /// The list of projects as the client last had it, while it watches the list.
    watched_projects: Watched<Vec<RemoteProjectInfo>>,
    /// The machines added here as the client last had them, while it watches them.
    watched_machines: Watched<Vec<String>>,
    /// Who connects to this machine as the client last had it, while it watches that.
    watched_callers: Watched<Callers>,
    /// Whether this machine is a test machine as the client last had it, while it watches that.
    watched_test_machine: Watched<bool>,
    /// What says to the client how busy this machine is, while it watches that.
    load: Option<Task<()>>,
    /// The tunnels the client opened, by id.
    tunnels: HashMap<u64, Tunnel>,
    /// The id of the next tunnel.
    next_tunnel: u64,
    /// The chats the client opened with the agent-chat host here, by id.
    chats: HashMap<u64, Chat>,
    /// The id of the next chat.
    next_chat: u64,
    /// The tests the client sends here, by what it calls them.
    tests: HashMap<u64, ClientTests>,
    /// The client's window, once it attached it.
    window: Option<Rc<ClientWindow>>,
    /// Whether changes are waiting to be sent.
    batching: bool,
    /// When changes were last sent.
    last_flush: Option<Instant>,
}

/// The workspace a request names, once found.
type FindingWorkspace = LocalFuture<anyhow::Result<Model<Workspace>>>;

/// What a session acts on next.
enum Input {
    Client(ClientMessage),
    /// The client said something this code-code cannot read, and why it cannot;
    /// `asking` is the id of the request it makes, if it makes one.
    Unreadable { asking: Option<u64>, error: std::io::Error },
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
            caller: Caller::default(),
            private_editors: false,
            answers_ssh: false,
            navigation: None,
            out,
            tools,
            hosts,
            attached: HashMap::new(),
            terminals: HashMap::new(),
            reviews: HashMap::new(),
            watched_projects: Watched(None),
            watched_machines: Watched(None),
            watched_callers: Watched(None),
            watched_test_machine: Watched(None),
            load: None,
            tunnels: HashMap::new(),
            next_tunnel: 1,
            chats: HashMap::new(),
            next_chat: 1,
            tests: HashMap::new(),
            window: None,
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
                let asking = protocol::request_id(&message);
                match protocol::decode::<ClientMessage>(message) {
                    Ok(message) => Input::Client(message),
                    Err(error) => Input::Unreadable { asking, error },
                }
            };
            let engine = async { events.recv().await.map_or(Input::Ended, Input::Engine) };
            match smol::future::or(client, engine).await {
                Input::Client(ClientMessage::Hello(hello)) => {
                    if !this.borrow_mut().welcome(hello) {
                        break;
                    }
                }
                Input::Client(message) => Self::on_message(&this, message),
                Input::Unreadable { asking, error } => {
                    if !this.borrow().refuse(asking, &error) {
                        break;
                    }
                }
                Input::Engine(Event::ClientDismissed { frontend, dismissal }) => {
                    if this.borrow().frontend == frontend {
                        this.borrow().send(ServerMessage::Dismissed(dismissal));
                        break;
                    }
                }
                Input::Engine(event) => Self::on_event(&this, event),
                Input::Ended => break,
            }
        }
        this.borrow_mut().leave();
    }

    /// The client is gone, however it went.
    fn leave(&mut self) {
        self.detach_window();
        self.tests.clear();
        let _ = self.ide.update(|ide| ide.client_gone(self.frontend));
    }

    /// The client said something this code-code cannot read: a newer code-code may say
    /// what this one does not know. The request it makes (`asking`) is answered with
    /// that, and the session goes on. Anything else cannot be answered: this machine's
    /// user is told, and `false` says the session ends.
    fn refuse(&self, asking: Option<u64>, error: &std::io::Error) -> bool {
        let version = Peer::this().version;
        match asking {
            Some(id) => {
                self.respond(id, Err(anyhow::anyhow!("code-code {version} there could not read the request: {error}")));
                true
            }
            None => {
                self.tell_user("A connection from another machine ended", format!("It said something code-code {version} cannot read: {error}"));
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
            // Heard where the session may end for it ([`Self::run`]).
            ClientMessage::Hello(_) => {}
            ClientMessage::Request { id, request } => Self::on_request(this, id, request),
            ClientMessage::Tunnel { tunnel, message } => {
                if let Some(tunnel) = this.borrow().tunnels.get(&tunnel) {
                    tunnel.say(message);
                }
            }
            ClientMessage::CloseTunnel { tunnel } => {
                this.borrow_mut().tunnels.remove(&tunnel);
            }
            ClientMessage::AnswerTunnel { tunnel, answer } => {
                if let Some(tunnel) = this.borrow().tunnels.get(&tunnel) {
                    tunnel.answer(answer);
                }
            }
            ClientMessage::Chat { chat, frame } => {
                if let Some(chat) = this.borrow().chats.get(&chat) {
                    chat.say(frame);
                }
            }
            ClientMessage::UnwatchNavigation { watch } => this.borrow_mut().unwatch_navigation(watch),
            ClientMessage::UnwatchTerminal { watch } => {
                this.borrow_mut().terminals.remove(&watch);
            }
            ClientMessage::CloseChat { chat } => {
                this.borrow_mut().chats.remove(&chat);
            }
            ClientMessage::WindowAnswer { call, answer } => {
                if let Some(window) = &this.borrow().window {
                    window.answered(call, answer);
                }
            }
        }
    }

    /// The client said `hello`: say to it who this machine is, and who the client is to it.
    /// `false` when this machine keeps it out, which it is told.
    fn welcome(&mut self, hello: Hello) -> bool {
        self.private_editors = hello.peer.speaks(PRIVATE_EDITORS);
        self.answers_ssh = hello.peer.speaks(TUNNEL_QUESTIONS);
        self.caller = hello.caller.clone();
        let admitted = self.ide.update(|ide| ide.client_connected(self.frontend, hello.caller, hello.through));
        if matches!(admitted, Ok(false)) {
            self.send(ServerMessage::Dismissed(Dismissal::Blocked));
            return false;
        }
        let ide = self.ide.upgrade();
        let ide = ide.as_ref().map(|ide| ide.read());
        self.send(ServerMessage::Welcome(Welcome {
            peer: Peer::this(),
            frontend: self.frontend,
            computer: this_computer(),
            home: dirs::home_dir(),
            openings: ide.as_ref().map(|ide| ide.plugins().project_file_openings()).unwrap_or_default(),
            forms: ide.as_ref().map(|ide| ide.creation_forms(None)).unwrap_or_default(),
            looks: ide.as_ref().map(|ide| ide.plugins().looks()).unwrap_or_default(),
            mcp_port: ide.as_ref().map(|ide| ide.mcp_port()),
            ends_with_uis: ide.as_ref().is_some_and(|ide| ide.ends_with_uis()),
        }));
        true
    }

    fn on_request(this: &Rc<RefCell<Self>>, id: u64, request: Request) {
        match request {
            Request::WatchNavigation { watch, path, thread } => {
                let found = this.borrow_mut().begin_navigation_watch(watch, &path, thread);
                Self::answer_with(this, id, found, move |session, found| session.watch_navigation(watch, found));
            }
            Request::WatchTerminal { watch, path, thread, tab } => {
                let found = this.borrow_mut().begin_terminal_watch(watch, &path, thread);
                match found {
                    Ok(found) => Self::answer_with(this, id, found, move |session, found| session.watch_terminal(watch, found, &tab)),
                    Err(error) => this.borrow().respond(id, Err(error)),
                }
            }
            Request::TerminalInput { watch, action } => {
                let typing = this.borrow().terminal_input(watch, action);
                Self::answer_later(this, id, Box::pin(async move { typing?.await.map(Response::Reply) }));
            }
            Request::Command { workspace, command } => Self::run_command(this, id, workspace, command),
            Request::EditDocument { workspace, id: document, base, delta } => {
                Self::answer(this, id, |session| session.edit_document(workspace, document, base, delta).map(Response::Reply));
            }
            Request::Attach { path } => Self::answer(this, id, |session| session.attach(path)),
            Request::AttachThread { project_path, thread_id, expected_revision } => {
                let found = this.borrow().thread_workspace(&project_path, thread_id, expected_revision);
                Self::answer_with(this, id, found, move |session, found| {
                    Ok(Response::Attached { workspace: session.subscribe(&found?), revision: Some(expected_revision) })
                });
            }
            Request::Detach { workspace } => Self::answer(this, id, |session| {
                session.detach(workspace);
                Ok(Response::Reply(Reply::Done))
            }),
            Request::Tool { name, args } => {
                let call = this.borrow().tools.call(name, args);
                Self::answer_with(this, id, Box::pin(async move { call.await.map_err(anyhow::Error::msg) }), |session, answer| {
                    // The client hears what the tool closed before it hears the answer.
                    session.drop_closed(true);
                    answer.map(Response::Tool)
                });
            }
            Request::ThreadTool { project_path, thread_id, name, args, expected_revision } => {
                let call = this.borrow().thread_tool(&project_path, thread_id, expected_revision, name, args);
                Self::answer_later(this, id, call);
            }
            Request::ThreadChoices { project_path } => {
                let listing = this.borrow().thread_choices(project_path);
                Self::answer_later(this, id, listing);
            }
            Request::ConfigureThread { project_path, choice, values } => {
                let configuring = this.borrow().configure_thread(project_path, choice, values);
                Self::answer_later(this, id, configuring);
            }
            Request::ListProjects => Self::answer(this, id, |session| Ok(Response::Projects(session.projects()?))),
            Request::WatchProjects => Self::answer(this, id, |session| {
                let projects = session.projects()?;
                Ok(Response::Projects(session.watched_projects.watch(projects)))
            }),
            Request::ListDirectory { path } => Self::answer(this, id, |session| session.list_directory(path)),
            Request::CreateFolder { parent, name } => Self::answer(this, id, |session| session.create_folder(&parent, &name)),
            Request::OpenProject { path } => Self::answer(this, id, |session| session.open_project(path)),
            Request::CloseProject { path, discard } => Self::answer(this, id, |session| session.close_project(&path, discard)),
            Request::ReviewClose { path } => Self::answer(this, id, |session| session.review_close(&path)),
            Request::CloseReviewed { review, how } => {
                let closing = this.borrow_mut().close_reviewed(review, how);
                Self::answer_later(this, id, closing);
            }
            Request::TestForm { kind, values } => {
                let trying = this.borrow().test_form(&kind, &values);
                Self::answer_later(this, id, trying);
            }
            Request::CreateProject { kind, values } => Self::answer(this, id, |session| session.create_project(&kind, &values)),
            Request::EditForm { path } => Self::answer(this, id, |session| session.edit_form(&path)),
            Request::EditProject { path, values } => Self::answer(this, id, |session| session.edit_project(&path, &values)),
            Request::WatchMachines => Self::answer(this, id, |session| {
                let machines = session.machines()?;
                Ok(Response::Machines(session.watched_machines.watch(machines)))
            }),
            Request::WatchLoad => Self::answer(this, id, |session| {
                session.load = Some(load::watch(session.out.clone()));
                Ok(Response::Reply(Reply::Done))
            }),
            Request::WatchCallers => Self::answer(this, id, |session| {
                let callers = session.callers()?;
                let callers = session.watched_callers.watch(callers);
                session.send(ServerMessage::Callers(callers));
                Ok(Response::Reply(Reply::Done))
            }),
            Request::ChangeCallers { change } => {
                let changing = this.borrow().change_callers(change);
                Self::answer_later(this, id, changing);
            }
            Request::WatchTestMachine => Self::answer(this, id, |session| {
                let is_one = session.is_test_machine()?;
                let is_one = session.watched_test_machine.watch(is_one);
                session.send(ServerMessage::TestMachine(is_one));
                Ok(Response::Reply(Reply::Done))
            }),
            Request::SetTestMachine { on } => {
                let changing = this.borrow().set_test_machine(on);
                Self::answer_later(this, id, changing);
            }
            Request::OfferTests { tests, files } => Self::offer_tests(this, id, tests, files),
            Request::SendTestFiles { tests, pieces } => {
                let keeping = this.borrow().keep_test_files(tests, pieces);
                Self::answer_later(this, id, keeping);
            }
            Request::RunTests { tests, sent } => {
                let running = Self::run_tests(this, tests, sent);
                this.borrow().respond(id, running);
            }
            Request::EndTests { tests } => Self::answer(this, id, |session| {
                session.tests.remove(&tests);
                Ok(Response::Reply(Reply::Done))
            }),
            Request::OpenTunnel { machine, hello } => Self::answer(this, id, |session| session.open_tunnel(machine, hello)),
            Request::OpenChat => Self::answer(this, id, Self::open_chat),
            Request::Stop { discard } => Self::answer(this, id, |session| {
                session.ide()?.read().request_stop(discard)?;
                Ok(Response::Reply(Reply::Done))
            }),
            Request::AttachWindow { tools } => Self::answer(this, id, |session| session.attach_window(tools)),
            Request::ProjectShown { path } => Self::answer(this, id, |session| session.project_shown(&path)),
            Request::MoveProject { path, to } => Self::answer(this, id, |session| session.move_project(&path, to)),
            Request::ChangeMachines { change } => Self::answer(this, id, |session| {
                session.ide()?.update(|ide| ide.change_machines(change))?;
                Ok(Response::Reply(Reply::Done))
            }),
        }
    }

    /// Run a command of the client's editor on an attached workspace, and answer request
    /// `id` with what it did.
    fn run_command(this: &Rc<RefCell<Self>>, id: u64, workspace: WorkspaceId, command: Command) {
        let tab = matches!(command, Command::CloseDocument { .. } | Command::CloseOthers { .. } | Command::ActivateById { .. } | Command::MoveById { .. });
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

    /// Answer request `id` as [`Self::answer`] does, with what `answer` makes of what
    /// `finding` finds, once it does.
    fn answer_with<T: 'static>(this: &Rc<RefCell<Self>>, id: u64, finding: LocalFuture<anyhow::Result<T>>, answer: impl FnOnce(&mut Self, anyhow::Result<T>) -> anyhow::Result<Response> + 'static) {
        let this = this.clone();
        runtime::spawn(async move {
            let found = finding.await;
            Self::answer(&this, id, |session| answer(session, found));
        })
        .detach();
    }

    fn ide(&self) -> anyhow::Result<Model<Ide>> {
        self.ide.upgrade().ok_or_else(|| anyhow::anyhow!("code-code is closing"))
    }

    /// Connect to the code-code of `machine`, added here, saying the client's `hello`;
    /// what it says goes to the client through the new tunnel, as this machine hears it.
    fn open_tunnel(&mut self, machine: String, hello: Value) -> anyhow::Result<Response> {
        anyhow::ensure!(self.machines()?.contains(&machine), "No machine {machine} is added there");
        let reach = Reach::new(&self.hosts, self.ide()?.read().events());
        let tunnel = self.next_tunnel;
        self.next_tunnel += 1;
        self.tunnels.insert(tunnel, Tunnel::open(tunnel, &machine, protocol::passed_on(hello, &this_computer()), reach, self.answers_ssh, self.out.clone()));
        Ok(Response::Tunnel { tunnel })
    }

    /// Connect to the agent-chat host here; what it says goes to the client through the new chat.
    fn open_chat(&mut self) -> anyhow::Result<Response> {
        let chat = self.next_chat;
        self.next_chat += 1;
        self.chats.insert(chat, Chat::open(chat, self.out.clone())?);
        Ok(Response::Chat { chat })
    }

    /// The client is a UI of this machine from now on, whose window has the tools `tools`.
    fn attach_window(&mut self, tools: Vec<String>) -> anyhow::Result<Response> {
        let window = Rc::new(ClientWindow::new(tools, self.out.clone()));
        self.ide()?.update(|ide| ide.attach_window(self.frontend, window.clone()));
        if let Some(replaced) = self.window.replace(window) {
            replaced.close();
        }
        Ok(Response::Reply(Reply::Done))
    }

    /// The client's window is gone, if it attached one.
    fn detach_window(&mut self) {
        if let Some(window) = self.window.take() {
            window.close();
            let _ = self.ide.update(|ide| ide.detach_window(self.frontend));
        }
    }

    /// Whether the client's window is the one used last of those attached.
    fn is_in_front(&self) -> bool {
        self.window.is_some() && self.ide().is_ok_and(|ide| ide.read().window_in_front().is_some_and(|attached| attached.frontend == self.frontend))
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

    fn on_event(this: &Rc<RefCell<Self>>, event: Event) {
        let mut session = this.borrow_mut();
        match event {
            Event::WorkspaceChanged(workspace) | Event::TerminalChanged { workspace, .. } => {
                let terminal = match event {
                    Event::TerminalChanged { terminal, .. } => Some(terminal),
                    _ => None,
                };
                let mut changed = session.mark_watches(workspace, terminal);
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
                session.drop_closed(true);
                session.send_projects();
                session.send_machines();
            }
            Event::CallersChanged => session.send_callers(),
            Event::TestMachinesChanged => session.send_test_machine(),
            Event::OpenUrl(url) => {
                if !session.attached.is_empty() {
                    session.send(ServerMessage::OpenUrl(url));
                }
            }
            Event::CopyToClipboard(text) => {
                if session.window.is_some() {
                    session.send(ServerMessage::CopyToClipboard(text));
                }
            }
            Event::Error { workspace: Some(workspace), title, message } => {
                if session.attached.contains_key(&workspace) {
                    session.send(ServerMessage::Error { workspace, title, message });
                }
            }
            Event::Error { workspace: None, title, message } => {
                if session.window.is_some() {
                    session.send(ServerMessage::Notice { title, message });
                }
            }
            Event::Ask(question) => {
                if let Some(window) = session.window.as_ref().filter(|_| session.is_in_front()) {
                    window.ask(question);
                }
            }
            Event::StopRequested => {
                if session.window.is_some() {
                    session.send(ServerMessage::Stopping);
                }
            }
            Event::PasteRequested { .. } | Event::MachineLoadChanged | Event::ClientDismissed { .. } => {}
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

    /// Tell the client about attached workspaces whose project was closed here,
    /// `for_good` unless it opened again at once.
    fn drop_closed(&mut self, for_good: bool) {
        let Some(ide) = self.ide.upgrade() else {
            return;
        };
        let loaded: Vec<WorkspaceId> = ide.read().loaded_here().iter().map(|w| w.read().id()).collect();
        self.drop_closed_watches(&loaded);
        let closed: Vec<WorkspaceId> = self.attached.keys().filter(|id| !loaded.contains(id)).copied().collect();
        for workspace in closed {
            self.attached.remove(&workspace);
            self.send(ServerMessage::Closed { workspace, for_good });
        }
    }
}
