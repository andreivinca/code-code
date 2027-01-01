//! The window on Git repositories of its own and a chat host inside the test, its
//! agent answering every message at once: clicked through as a person does, the chat
//! and the IDE below it show the same thread.

use std::cell::RefCell;
use std::future::Future;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::process::Command as Process;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use agent_chat_host::{Host, HostOptions};
use agent_chat_ui::panel::agent::AgentView;
use agent_chat_ui::project_threads::CreationState;
use agent_chat_ui::store::{AppStore, StoreEvent};
use bytes::Bytes;
use code_code_chat::changes::Since;
use code_code_chat::runtime as chat_runtime;
use code_code_core::Ide;
use code_code_core::chat::ChatLink;
use code_code_core::ide::ProjectRef;
use code_code_core::paths::canonical;
use code_code_core::plugin::Plugins;
use code_code_core::plugin::remote::{Flow, FlowAnswer, FlowStep, Pick, TextQuestion};
use code_code_core::runtime::{LocalFuture, Model};
use code_code_core::state::AppState;
use futures::{SinkExt as _, StreamExt as _};
use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{AnyWindowHandle, App, AppContext as _, Context, ElementId, Entity, TestAppContext};
use loft_config::Paths;
use loft_harness::{BackgroundTask, Capabilities, Harness, HarnessEvent, SessionCommand, SessionConfig, SessionHandle, ToolResult};
use loft_client::Client;
use loft_protocol::{ClientKind, DeltaChannel, HarnessId, ItemBody, ItemId, ItemStatus, ThreadId, ThreadWorkspace, ToolKind, TurnStatus, WorkIn};
use tokio::sync::watch;
use tokio_util::codec::{FramedRead, FramedWrite, LengthDelimitedCodec};

use super::Shell;

mod chat;
mod closing;
mod data;
mod documents;
mod flows;
mod lead;
mod network;
mod panel_keys;
mod program;
mod project_picker;
mod projects_panel;
mod renaming;
mod sending;
mod test_runs;
mod thread_switch;
mod thread_workspaces;

/// How long the window may take to show what the host or the engine did.
const PATIENCE: Duration = Duration::from_secs(30);

/// The bytes a connection to the host holds on its way, each way.
const BUFFER: usize = 64 * 1024;

/// What the agent answers each message with.
const ANSWER: &str = "Done.";

/// What starts a message that has the agent say it started the thread the rest names, and
/// go on working.
const START_THREAD: &str = "Say you started ";

/// The message that has the agent leave a server running in the background, as the call
/// `SERVER`, and end its turn.
const LEAVE_SERVER: &str = "Leave a server running";
const SERVER: &str = "server";

/// What starts a message that has the agent write the file the rest names, in its folder.
const WRITE_FILE: &str = "Write ";

/// The host's settings. Titles and suggested messages are written by the agent's own
/// program, which would run on the account of whoever runs the tests.
const HOST_SETTINGS: &str = "[titles]\ngenerate = false\n\n[threads]\nsuggest_next = false\n";

/// An agent that answers each message at once, and keeps the folders its sessions
/// worked in and what it was told. It is the chat's default agent, so the window's new
/// threads use it.
struct Agent {
    cwds: Arc<Mutex<Vec<PathBuf>>>,
    heard: Arc<Mutex<Vec<String>>>,
}

impl Harness for Agent {
    fn id(&self) -> HarnessId {
        HarnessId(code_code_chat::threads::DEFAULT_AGENT.to_owned())
    }

    fn capabilities(&self) -> Capabilities {
        Capabilities { client_session_id: true, ..Capabilities::default() }
    }

    fn open_session(&self, config: SessionConfig) -> anyhow::Result<SessionHandle> {
        self.cwds.lock().unwrap().push(config.cwd.clone());
        let (handle, mut ends) = SessionHandle::pair();
        let cwd = config.cwd.clone();
        let heard = self.heard.clone();
        let session = config.resume.or(config.new_session_id).unwrap_or_else(|| "session".to_owned());
        tokio::spawn(async move {
            ends.emit(HarnessEvent::SessionReady { native_session_id: session, model: None, slash_commands: Vec::new(), models: Vec::new() });
            let mut turn = 0;
            while let Some(command) = ends.commands.recv().await {
                if let SessionCommand::StartTurn(input) = &command {
                    heard.lock().unwrap().push(input.text.clone());
                }
                match command {
                    SessionCommand::StartTurn(input) if input.text == "Wait for interrupt" => {}
                    SessionCommand::Interrupt => {
                        ends.emit(HarnessEvent::TurnCompleted { status: TurnStatus::Interrupted, usage: None, error: None });
                    }
                    SessionCommand::StartTurn(input) => {
                        turn += 1;
                        if let Some(started) = input.text.strip_prefix(START_THREAD) {
                            let id = format!("{turn}-start");
                            ends.emit(HarnessEvent::ItemStarted { native_id: id.clone(), body: starting_call(), parent: None });
                            let result = ToolResult { output: serde_json::json!({ "thread_id": started }).to_string(), ..ToolResult::default() };
                            ends.emit(HarnessEvent::ItemCompleted { native_id: id, body: None, tool_result: Some(result), status: ItemStatus::Completed });
                            continue;
                        }
                        if input.text == LEAVE_SERVER {
                            ends.emit(HarnessEvent::ItemStarted { native_id: SERVER.to_owned(), body: server_call(), parent: None });
                            ends.emit(HarnessEvent::BackgroundTasks(vec![server_task()]));
                        }
                        if let Some(file) = input.text.strip_prefix(WRITE_FILE) {
                            std::fs::write(cwd.join(file), "written by the agent\n").unwrap();
                        }
                        let id = format!("{turn}-answer");
                        ends.emit(HarnessEvent::ItemStarted { native_id: id.clone(), body: ItemBody::AssistantMessage { text: String::new() }, parent: None });
                        ends.emit(HarnessEvent::ItemDelta { native_id: id.clone(), channel: DeltaChannel::Text, text: ANSWER.to_owned() });
                        ends.emit(HarnessEvent::ItemCompleted { native_id: id, body: None, tool_result: None, status: ItemStatus::Completed });
                        ends.emit(HarnessEvent::TurnCompleted { status: TurnStatus::Completed, usage: None, error: None });
                    }
                    SessionCommand::StopBackgroundTask(id) if id == SERVER => {
                        ends.emit(HarnessEvent::BackgroundTasks(Vec::new()));
                        ends.emit(HarnessEvent::ItemCompleted { native_id: id, body: None, tool_result: None, status: ItemStatus::Failed });
                    }
                    SessionCommand::Shutdown => {
                        break;
                    }
                    _ => {}
                }
            }
            ends.emit(HarnessEvent::Exited { code: Some(0), stderr_tail: String::new() });
        });
        Ok(handle)
    }
}

/// The agent's command that goes on after its turn.
fn server_call() -> ItemBody {
    ItemBody::ToolCall {
        tool: "Shell".to_owned(),
        tool_kind: ToolKind::Command,
        title: "npm run dev".to_owned(),
        input: serde_json::json!({ "command": "npm run dev" }),
        output: None,
        is_error: false,
        images: Vec::new(),
    }
}

fn server_task() -> BackgroundTask {
    BackgroundTask { id: SERVER.to_owned(), title: "npm run dev".to_owned(), started_at_ms: None, call: Some(SERVER.to_owned()), subagent: false, stoppable: true, wakes_agent: false }
}

/// The agent's call of code-code's tool that starts a thread.
fn starting_call() -> ItemBody {
    ItemBody::ToolCall {
        tool: "mcp__code-code__send_chat_message".to_owned(),
        tool_kind: ToolKind::Mcp,
        title: "send_chat_message".to_owned(),
        input: serde_json::json!({ "project": "notes", "new_thread": true, "text": "Tidy the notes" }),
        output: None,
        is_error: false,
        images: Vec::new(),
    }
}

/// What the connections to the host do with what is said over them.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Line {
    Open,
    /// What is said to the host stays on its way.
    HoldsToHost,
    /// What the host says stays on its way.
    HoldsFromHost,
    /// There are none, and what was on its way is lost.
    Cut,
}

/// The way to `host`, inside this process.
#[derive(Clone)]
struct Way {
    host: Arc<Host>,
    line: watch::Sender<Line>,
    /// The host is too old to know messages by name.
    is_old: Arc<AtomicBool>,
}

impl Way {
    fn to(host: &Arc<Host>) -> Self {
        Self { host: host.clone(), line: watch::Sender::new(Line::Open), is_old: Arc::default() }
    }

    /// A connection as the engine takes one: its frames as JSON texts both ways.
    fn link(&self) -> anyhow::Result<ChatLink> {
        anyhow::ensure!(*self.line.borrow() != Line::Cut, "the line is cut");
        let runtime = chat_runtime::handle();
        let _entered = runtime.enter();
        let (ours, theirs) = tokio::io::duplex(BUFFER);
        self.host.serve(theirs);
        let (link, bridge) = ChatLink::pair();
        let ChatLink { send: to_client, receive: from_client } = bridge;
        let (read, write) = tokio::io::split(ours);
        let mut line = self.line.subscribe();
        runtime.spawn(async move {
            let mut frames = FramedRead::new(read, LengthDelimitedCodec::new());
            while let Some(Some(Ok(frame))) = until_cut(&mut line, frames.next()).await {
                if !passes(&mut line, Line::HoldsFromHost).await || to_client.send(String::from_utf8_lossy(&frame).into_owned()).await.is_err() {
                    break;
                }
            }
        });
        let (mut line, is_old) = (self.line.subscribe(), self.is_old.clone());
        runtime.spawn(async move {
            let mut frames = FramedWrite::new(write, LengthDelimitedCodec::new());
            while let Some(Ok(text)) = until_cut(&mut line, from_client.recv()).await {
                let text = match is_old.load(Ordering::Relaxed) {
                    true => text.replacen(r#""op":"deliver_message""#, r#""op":"not_known_yet""#, 1),
                    false => text,
                };
                if !passes(&mut line, Line::HoldsToHost).await || frames.send(Bytes::from(text)).await.is_err() {
                    break;
                }
            }
        });
        Ok(link)
    }
}

/// What `said` comes to, unless `line` is cut first.
async fn until_cut<T>(line: &mut watch::Receiver<Line>, said: impl Future<Output = T>) -> Option<T> {
    tokio::select! {
        biased;
        _ = line.wait_for(|line| *line == Line::Cut) => None,
        said = said => Some(said),
    }
}

/// Wait while `line` is as `held`; whether what was held can go on, the line not cut.
async fn passes(line: &mut watch::Receiver<Line>, held: Line) -> bool {
    line.wait_for(|line| *line != held).await.is_ok_and(|line| *line != Line::Cut)
}

/// Run `git` with `args` in `dir`, which is to succeed; what it printed.
fn git(dir: &Path, args: &[&str]) -> String {
    let output = Process::new("git")
        .args(args)
        .current_dir(dir)
        .env("GIT_AUTHOR_NAME", "Test")
        .env("GIT_AUTHOR_EMAIL", "test@example.com")
        .env("GIT_COMMITTER_NAME", "Test")
        .env("GIT_COMMITTER_EMAIL", "test@example.com")
        .output()
        .unwrap();
    assert!(output.status.success(), "git {args:?}: {}", String::from_utf8_lossy(&output.stderr));
    String::from_utf8_lossy(&output.stdout).trim().to_owned()
}

/// A repository at `dir` on branch `main`, with one commit of `lib.rs`.
fn repository(dir: &Path) {
    std::fs::create_dir_all(dir).unwrap();
    git(dir, &["init", "-q", "-b", "main"]);
    std::fs::write(dir.join("lib.rs"), "fn main() {}\n").unwrap();
    git(dir, &["add", "."]);
    git(dir, &["commit", "-q", "-m", "First"]);
}

/// The window, its engine and the chat's host.
struct Fixture {
    /// The folder holding the projects and the host's state, removed with the fixture.
    _home: tempfile::TempDir,
    host: Arc<Host>,
    /// How the window reaches the host.
    way: Way,
    /// The folders the agent's sessions worked in.
    cwds: Arc<Mutex<Vec<PathBuf>>>,
    /// What the agent was told, in order.
    heard: Arc<Mutex<Vec<String>>>,
    ide: Model<Ide>,
    window: AnyWindowHandle,
    shell: Entity<Shell>,
    /// The Git project, `app`, shown first.
    app: PathBuf,
    /// A folder project beside it, `notes`.
    notes: PathBuf,
}

impl Fixture {
    /// Windows may keep the watched directory open. Remove the checkout's
    /// link and registration without deleting that directory under the watcher.
    fn remove_worktree(&self, worktree: &Path) {
        if !cfg!(windows) {
            git(&self.app, &["worktree", "remove", "--force", worktree.to_str().unwrap()]);
            assert!(!worktree.exists());
            return;
        }
        std::fs::remove_file(worktree.join(".git")).unwrap();
        git(&self.app, &["worktree", "prune", "--expire", "now"]);
        let registered = git(&self.app, &["worktree", "list", "--porcelain"]);
        assert_eq!(registered.lines().filter(|line| line.starts_with("worktree ")).count(), 1);
    }

    /// The window with the projects `app` (a Git repository, shown) and `notes` (a
    /// folder), and the chat of `app` showing; the Lead panel is hidden, as it starts a
    /// thread of its own once drawn.
    fn start(cx: &mut TestAppContext) -> Self {
        Self::with_plugins(Plugins::new(Vec::new(), Vec::new()), cx)
    }

    fn with_plugins(plugins: Plugins, cx: &mut TestAppContext) -> Self {
        cx.executor().allow_parking();
        let home = tempfile::tempdir().unwrap();
        let app = home.path().join("app");
        repository(&app);
        let notes = home.path().join("notes");
        std::fs::create_dir_all(&notes).unwrap();
        std::fs::write(notes.join("todo.md"), "# Todo\n").unwrap();
        let (app, notes) = (canonical(&app).unwrap(), canonical(&notes).unwrap());
        let cwds = Arc::new(Mutex::new(Vec::new()));
        let heard = Arc::new(Mutex::new(Vec::new()));
        let host = {
            let _entered = chat_runtime::handle().enter();
            let paths = Paths::new(home.path().join(".agent-chat"));
            paths.ensure_dirs().unwrap();
            std::fs::write(paths.config_file(), HOST_SETTINGS).unwrap();
            let options = HostOptions { paths, harnesses: vec![Arc::new(Agent { cwds: cwds.clone(), heard: heard.clone() })], capture_login_env: false, mcp_servers: Vec::new() };
            Arc::new(Host::open(options).unwrap())
        };
        cx.update(|cx| crate::init(Vec::new(), cx));
        let way = Way::to(&host);
        let ide = Self::engine(&way, AppState::first(), plugins);
        ide.update(|ide| ide.add_project(notes.clone())).unwrap();
        ide.update(|ide| ide.change_window(|window| window.set_lead_panel_visible(false)));
        let (window, shell) = Self::open_window(&ide, Some(app.clone()), cx);
        let this = Self { _home: home, host, way, cwds, heard, ide, window, shell, app, notes };
        let active = this.ide.read().active();
        this.update(cx, |shell, cx| shell.show_chat(active, cx));
        this.until("the chat of app reached its host", cx, |this, cx| this.store(&this.app, cx).is_some_and(|store| matches!(store.read(cx).creation(), CreationState::Ready { .. })));
        this.until("the chat starts a thread automatically", cx, |this, cx| this.chat_thread(&this.app, cx).is_some());
        this.until_composer_shows(cx);
        this
    }

    /// The engine starting from `state`, reaching this machine's host by `way`.
    fn engine(way: &Way, state: AppState, plugins: Plugins) -> Model<Ide> {
        let ide = Ide::in_memory_from(plugins, state);
        let way = way.clone();
        ide.update(|ide| ide.reach_chat_here(move || way.link()));
        ide
    }

    /// The window showing `ide`, opened at `open`, else at what the engine restores.
    fn open_window(ide: &Model<Ide>, open: Option<PathBuf>, cx: &mut TestAppContext) -> (AnyWindowHandle, Entity<Shell>) {
        let built = Rc::new(RefCell::new(None));
        let window = cx.add_window({
            let (ide, built) = (ide.clone(), built.clone());
            move |window, cx| {
                let shell = cx.new(|cx| Shell::showing(ide, open, window, cx));
                *built.borrow_mut() = Some(shell.clone());
                gpui_kit::base::Root::new(shell, window, cx)
            }
        });
        let shell = built.borrow_mut().take().expect("the window was built");
        cx.update_window(window.into(), |_, window, _| window.activate_window()).unwrap();
        (window.into(), shell)
    }

    /// Close the window and start anew from what the engine saved, the host running on:
    /// the window opens at what the engine restores.
    fn restart(self, cx: &mut TestAppContext) -> Self {
        self.restart_after(|_| {}, cx)
    }

    /// As [`Self::restart`], with `meanwhile` done while no window is open.
    fn restart_after(self, meanwhile: impl FnOnce(&mut TestAppContext), cx: &mut TestAppContext) -> Self {
        let state = self.ide.read().state().borrow().clone();
        cx.update_window(self.window, |_, window, _| window.remove_window()).unwrap();
        drop((self.shell, self.ide));
        cx.run_until_parked();
        meanwhile(cx);
        let ide = Self::engine(&self.way, state, Plugins::new(Vec::new(), Vec::new()));
        let (window, shell) = Self::open_window(&ide, None, cx);
        Self { ide, window, shell, ..self }
    }

    /// Update the shell, in its window.
    fn update<R>(&self, cx: &mut TestAppContext, update: impl FnOnce(&mut Shell, &mut Context<Shell>) -> R) -> R {
        cx.update_window(self.window, |_, _, cx| self.shell.update(cx, update)).unwrap()
    }

    /// Wait until `done`, which `what` says, checking each time the window is drawn.
    fn until(&self, what: &str, cx: &mut TestAppContext, done: impl Fn(&Self, &mut App) -> bool) {
        let deadline = Instant::now() + PATIENCE;
        loop {
            cx.run_until_parked();
            cx.update_window(self.window, |_, window, cx| window.render_frame(cx)).unwrap();
            if cx.update(|cx| done(self, cx)) {
                return;
            }
            assert!(Instant::now() < deadline, "{what}: not in time");
            std::thread::sleep(Duration::from_millis(10));
        }
    }

    /// Whether `id` is drawn.
    fn shows(&self, id: impl Into<ElementId>, cx: &mut TestAppContext) -> bool {
        let id = id.into();
        cx.run_until_parked();
        cx.update_window(self.window, |_, window, cx| {
            window.render_frame(cx);
            window.try_find(id).is_some()
        })
        .unwrap()
    }

    /// Wait until `id` is drawn, or, with `gone`, no longer is.
    fn wait(&self, id: impl Into<ElementId>, gone: bool, cx: &mut TestAppContext) {
        let id = id.into();
        let deadline = Instant::now() + PATIENCE;
        while self.shows(id.clone(), cx) == gone {
            assert!(Instant::now() < deadline, "{id:?} was not {} in time", if gone {
                "gone"
            } else {
                "drawn"
            });
            std::thread::sleep(Duration::from_millis(10));
        }
    }

    /// Click `id`, once it is drawn.
    fn click(&self, id: impl Into<ElementId>, cx: &mut TestAppContext) {
        let id = id.into();
        self.wait(id.clone(), false, cx);
        cx.update_window(self.window, |_, window, cx| window.click(id, cx)).unwrap();
        cx.run_until_parked();
    }

    fn check_idle_chat(&self, cx: &mut TestAppContext) {
        cx.update_window(self.window, |_, window, cx| {
            window.render_frame(cx);
            let chat = window.within("chat-panel");
            assert!(chat.try_find("notice").is_none());
            assert!(chat.try_find("stop").is_none());
            assert!(chat.try_find("send").is_some());
        }).unwrap();
    }

    /// The chat of the project at `path`, once opened.
    fn store(&self, path: &Path, cx: &App) -> Option<Entity<AppStore>> {
        let project = ProjectRef { machine: None, path: path.to_path_buf() };
        self.shell.read(cx).chat.read(cx).chats.get(&project).map(|chat| chat.store.clone())
    }

    /// The project at `path`, as its chat names it.
    fn owner(path: &Path) -> ProjectRef {
        ProjectRef { machine: None, path: path.to_path_buf() }
    }

    /// The folder of the workspace the window shows.
    fn shown_dir(&self) -> Option<PathBuf> {
        let current = self.ide.read().current()?;
        current.read().project_info().map(|info| info.dir.clone())
    }

    /// The thread the IDE shows with its project.
    fn ide_thread(&self) -> Option<String> {
        self.ide.read().selected_thread().map(str::to_owned)
    }

    /// The thread the chat of the project at `path` shows.
    fn chat_thread(&self, path: &Path, cx: &App) -> Option<ThreadId> {
        let chat = self.shell.read(cx).chat.read(cx);
        chat.chats.get(&Self::owner(path)).and_then(|chat| chat.shown_thread(cx))
    }

    /// Whether the window shows a notice in place of the editors.
    fn notice(&self, cx: &App) -> Option<String> {
        self.shell.read(cx).notice.as_ref().map(|(_, notice)| notice.title.to_string())
    }

    /// The thread `id` as the host keeps it.
    fn thread(&self, id: &ThreadId) -> loft_protocol::Thread {
        let (host, id) = (self.host.clone(), id.clone());
        chat_runtime::handle().block_on(async move {
            let (ours, theirs) = tokio::io::duplex(BUFFER);
            host.serve(theirs);
            let (client, _events) = Client::connect_over(Box::new(ours), ClientKind::LocalUi, "test", &[]).await.unwrap();
            agent_chat_connect::thread_workspace(&client, id).await.unwrap()
        })
    }

    /// Start a new thread of `app` from the title bar's +, and wait until the chat shows
    /// it, made: its id.
    fn new_thread(&self, cx: &mut TestAppContext) -> ThreadId {
        let before: Vec<ThreadId> = cx.update(|cx| self.store(&self.app, cx).unwrap().read(cx).listed_threads().map(|thread| thread.id.clone()).collect());
        self.click("new-thread-button", cx);
        let mut made = None;
        self.until("the new thread shows", cx, |this, cx| {
            let store = this.store(&this.app, cx).unwrap();
            let store = store.read(cx);
            let new = store.listed_threads().find(|thread| !before.contains(&thread.id)).map(|thread| thread.id.clone());
            new.is_some() && store.selected == new
        });
        cx.update(|cx| {
            let store = self.store(&self.app, cx).unwrap();
            made = store.read(cx).selected.clone();
        });
        self.until_composer_shows(cx);
        made.unwrap()
    }

    /// Wait until the thread the chat shows has its composer, which takes the keyboard when
    /// it first shows.
    fn until_composer_shows(&self, cx: &mut TestAppContext) {
        self.wait("composer-card", false, cx);
    }

    /// Have the unstarted thread `id` work in a new worktree of its own, as its Work in
    /// menu does, and wait until the host made it.
    fn move_to_new_worktree(&self, id: &ThreadId, cx: &mut TestAppContext) -> PathBuf {
        let store = cx.update(|cx| self.store(&self.app, cx).unwrap());
        cx.update(|cx| store.update(cx, |store, cx| store.set_thread_workspace(id.clone(), WorkIn::NewWorktree { branch: None }, cx)));
        let mut path = None;
        self.until("the worktree is made", cx, |this, cx| {
            let store = this.store(&this.app, cx).unwrap();
            let thread = store.read(cx).listed_threads().find(|thread| thread.id == *id).cloned();
            matches!(thread.map(|thread| thread.workspace), Some(ThreadWorkspace::Worktree { .. }))
        });
        cx.update(|cx| {
            let store = self.store(&self.app, cx).unwrap();
            if let Some(ThreadWorkspace::Worktree { path: made, .. }) = store.read(cx).listed_threads().find(|thread| thread.id == *id).map(|thread| thread.workspace.clone()) {
                path = Some(PathBuf::from(made));
            }
        });
        canonical(&path.unwrap()).unwrap()
    }

    fn shows_files_only(&self, project: &Path, cx: &App) -> bool {
        self.shown_dir().as_deref() == Some(project) && self.notice(cx).is_none()
            && self.ide.read().chat_shown().is_none() && self.chat_thread(project, cx).is_none()
    }

    fn shows_new_thread(&self, project: &Path, cx: &App) -> bool {
        self.shown_dir().as_deref() == Some(project) && self.notice(cx).is_none()
            && self.chat_thread(project, cx).is_some_and(|id| {
                self.ide_thread().as_deref() == Some(id.0.as_str()) && !self.thread(&id).is_started()
            })
    }

    /// Wait until the chat of `app` and the IDE both show thread `id`, in `dir`.
    fn until_both_show(&self, id: &ThreadId, dir: &Path, cx: &mut TestAppContext) {
        let what = format!("the chat and the IDE show {id} in {}", dir.display());
        self.until(&what, cx, |this, cx| {
            this.chat_thread(&this.app, cx).as_ref() == Some(id) && this.ide_thread().as_deref() == Some(id.0.as_str()) && this.shown_dir().as_deref() == Some(dir) && this.notice(cx).is_none()
        });
    }

    /// Wait until the chat of `app` shows the closed thread `id`, which stays closed, with
    /// the project's original; then reopen it.
    fn reopen_shown(&self, id: &ThreadId, cx: &mut TestAppContext) {
        self.until("the closed thread shows beside the original", cx, |this, cx| {
            this.chat_thread(&this.app, cx).as_ref() == Some(id) && this.shown_dir().as_ref() == Some(&this.app) && this.notice(cx).is_none()
        });
        self.wait("reopen-thread", false, cx);
        assert!(!self.shows("composer-card", cx));
        assert_eq!(self.thread(id).active_at_ms, Some(0), "choosing a closed thread reopened it");
        self.click("reopen-thread", cx);
        self.until("the host has the thread open", cx, |this, _| this.thread(id).active_at_ms.is_some_and(|at| at > 0));
        self.wait("composer-card", false, cx);
    }

    /// The row of the project at `path` in the Projects panel.
    fn project_row(&self, path: &Path) -> ElementId {
        let ix = self.ide.read().projects().iter().position(|project| project.path() == path).unwrap();
        ("project", ix).into()
    }

    /// Show the files of the project at `path` from the Projects panel, then its chat again,
    /// which resumes the project's last conversation.
    fn show_chat_of(&self, path: &Path, cx: &mut TestAppContext) {
        self.click(self.project_row(path), cx);
        self.until("the project's files show without a chat", cx, |this, _| {
            this.shown_dir().as_deref() == Some(path) && this.ide.read().chat_shown().is_none()
        });
        self.click("toggle-chat", cx);
    }

    fn show_active_threads(&self, cx: &mut TestAppContext) {
        self.click("active-threads", cx);
    }

    /// Send thread `id` of `app` a message, as its chat does, and wait until its agent
    /// answered.
    fn send(&self, id: &ThreadId, cx: &mut TestAppContext) {
        self.say(id, "Go", cx);
    }

    /// Send `text` to the thread `id`, and wait for the agent's answer.
    fn say(&self, id: &ThreadId, text: &str, cx: &mut TestAppContext) {
        let store = cx.update(|cx| self.store(&self.app, cx).unwrap());
        cx.update(|cx| store.update(cx, |store, cx| store.send_message(id.clone(), text.into(), cx)));
        self.until("the agent answered", cx, |this, cx| {
            let store = this.store(&this.app, cx).unwrap();
            let thread = store.read(cx).listed_threads().find(|thread| thread.id == *id).cloned();
            thread.is_some_and(|thread| thread.is_started() && thread.status == loft_protocol::ThreadStatus::Idle)
        });
    }

    /// Have the host say that the agent of `parent` started `child`, a thread not started yet, as code-code does when
    /// one agent sends work to another.
    fn put_under(&self, child: &ThreadId, parent: &ThreadId) {
        self.ask_host(loft_protocol::Request::SetThreadParent { thread_id: child.clone(), parent: parent.clone() });
    }

    /// Ask `request` of the host over a connection of its own.
    fn ask_host(&self, request: loft_protocol::Request) {
        let host = self.host.clone();
        chat_runtime::handle().block_on(async move {
            let (ours, theirs) = tokio::io::duplex(BUFFER);
            host.serve(theirs);
            let (client, _events) = Client::connect_over(Box::new(ours), ClientKind::LocalUi, "test", &[]).await.unwrap();
            client.request(request).await.unwrap();
        });
    }

    /// Wait until the row `child` stands under `parent`, set in from it.
    fn until_on_branch(&self, parent: &str, child: &str, cx: &mut TestAppContext) {
        self.until(&format!("{child} on a branch under {parent}"), cx, |this, cx| {
            cx.update_window(this.window, |_, window, cx| {
                window.render_frame(cx);
                let (Some(parent), Some(child)) = (window.try_find(parent.to_owned()), window.try_find(child.to_owned())) else {
                    return false;
                };
                let (parent, child) = (parent.bounds(), child.bounds());
                child.top() >= parent.bottom() && child.left() > parent.left() && child.right() <= parent.right()
            }).unwrap()
        });
    }

    /// Two threads of `app` its agent answered: the first working in a worktree of its
    /// own, the second, shown, in the project; and that worktree.
    fn two_threads(&self, cx: &mut TestAppContext) -> (ThreadId, PathBuf, ThreadId) {
        let first = self.new_thread(cx);
        let worktree = self.move_to_new_worktree(&first, cx);
        self.until_both_show(&first, &worktree, cx);
        self.send(&first, cx);
        let second = self.new_thread(cx);
        self.until_both_show(&second, &self.app, cx);
        self.send(&second, cx);
        (first, worktree, second)
    }
}
