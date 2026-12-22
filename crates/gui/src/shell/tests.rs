//! The window on Git repositories of its own and a chat host inside the test, its
//! agent answering every message at once: clicked through as a person does, the chat
//! and the IDE below it show the same thread.

use std::cell::RefCell;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::process::Command as Process;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use agent_chat_host::{Host, HostOptions};
use agent_chat_ui::panel::agent::AgentView;
use agent_chat_ui::project_threads::CreationState;
use agent_chat_ui::store::{AppStore, StoreEvent};
use bytes::Bytes;
use code_code_chat::runtime as chat_runtime;
use code_code_core::Ide;
use code_code_core::chat::ChatLink;
use code_code_core::ide::ProjectRef;
use code_code_core::paths::canonical;
use code_code_core::plugin::Plugins;
use code_code_core::plugin::remote::{Flow, FlowAnswer, FlowStep, Pick};
use code_code_core::runtime::{LocalFuture, Model};
use code_code_core::state::AppState;
use futures::{SinkExt as _, StreamExt as _};
use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{AnyWindowHandle, App, AppContext as _, Context, ElementId, Entity, TestAppContext};
use loft_config::Paths;
use loft_harness::{Capabilities, Harness, HarnessEvent, SessionCommand, SessionConfig, SessionHandle};
use loft_client::Client;
use loft_protocol::{ClientKind, DeltaChannel, HarnessId, ItemBody, ItemId, ItemStatus, ThreadId, ThreadWorkspace, TurnStatus, WorkIn};
use tokio_util::codec::{FramedRead, FramedWrite, LengthDelimitedCodec};

use super::Shell;

mod data;
mod program;

/// How long the window may take to show what the host or the engine did.
const PATIENCE: Duration = Duration::from_secs(30);

/// The bytes a connection to the host holds on its way, each way.
const BUFFER: usize = 64 * 1024;

/// What the agent answers each message with.
const ANSWER: &str = "Done.";

/// An agent that answers each message at once, and keeps the folders its sessions
/// worked in. It is the chat's default agent, so the window's new threads use it.
struct Agent {
    cwds: Arc<Mutex<Vec<PathBuf>>>,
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
        let session = config.resume.or(config.new_session_id).unwrap_or_else(|| "session".to_owned());
        tokio::spawn(async move {
            ends.emit(HarnessEvent::SessionReady { native_session_id: session, model: None, slash_commands: Vec::new(), models: Vec::new() });
            let mut turn = 0;
            while let Some(command) = ends.commands.recv().await {
                match command {
                    SessionCommand::StartTurn(input) if input.text == "Wait for interrupt" => {}
                    SessionCommand::Interrupt => {
                        ends.emit(HarnessEvent::TurnCompleted { status: TurnStatus::Interrupted, usage: None, error: None });
                    }
                    SessionCommand::StartTurn(_) => {
                        turn += 1;
                        let id = format!("{turn}-answer");
                        ends.emit(HarnessEvent::ItemStarted { native_id: id.clone(), body: ItemBody::AssistantMessage { text: String::new() }, parent: None });
                        ends.emit(HarnessEvent::ItemDelta { native_id: id.clone(), channel: DeltaChannel::Text, text: ANSWER.to_owned() });
                        ends.emit(HarnessEvent::ItemCompleted { native_id: id, body: None, tool_result: None, status: ItemStatus::Completed });
                        ends.emit(HarnessEvent::TurnCompleted { status: TurnStatus::Completed, usage: None, error: None });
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

/// A connection to `host`, inside this process, as the engine takes one: its frames
/// as JSON texts both ways.
fn link_to(host: &Arc<Host>) -> anyhow::Result<ChatLink> {
    let runtime = chat_runtime::handle();
    let _entered = runtime.enter();
    let (ours, theirs) = tokio::io::duplex(BUFFER);
    host.serve(theirs);
    let (link, bridge) = ChatLink::pair();
    let ChatLink { send: to_client, receive: from_client } = bridge;
    let (read, write) = tokio::io::split(ours);
    runtime.spawn(async move {
        let mut frames = FramedRead::new(read, LengthDelimitedCodec::new());
        while let Some(Ok(frame)) = frames.next().await {
            if to_client.send(String::from_utf8_lossy(&frame).into_owned()).await.is_err() {
                break;
            }
        }
    });
    runtime.spawn(async move {
        let mut frames = FramedWrite::new(write, LengthDelimitedCodec::new());
        while let Ok(text) = from_client.recv().await {
            if frames.send(Bytes::from(text)).await.is_err() {
                break;
            }
        }
    });
    Ok(link)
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
    /// The folders the agent's sessions worked in.
    cwds: Arc<Mutex<Vec<PathBuf>>>,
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
    /// folder), and the chat of `app` showing.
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
        let host = {
            let _entered = chat_runtime::handle().enter();
            let options = HostOptions { paths: Paths::new(home.path().join(".agent-chat")), harnesses: vec![Arc::new(Agent { cwds: cwds.clone() })], capture_login_env: false, mcp_servers: Vec::new() };
            Arc::new(Host::open(options).unwrap())
        };
        cx.update(|cx| crate::init(Vec::new(), cx));
        let ide = Self::engine(&host, AppState::first(), plugins);
        ide.update(|ide| ide.add_project(notes.clone())).unwrap();
        let (window, shell) = Self::open_window(&ide, Some(app.clone()), cx);
        let this = Self { _home: home, host, cwds, ide, window, shell, app, notes };
        let active = this.ide.read().active();
        this.update(cx, |shell, cx| shell.show_chat(active, cx));
        this.until("the chat of app reached its host", cx, |this, cx| this.store(&this.app, cx).is_some_and(|store| matches!(store.read(cx).creation(), CreationState::Ready { .. })));
        this.until("the chat starts a thread automatically", cx, |this, cx| this.chat_thread(&this.app, cx).is_some());
        this
    }

    /// The engine starting from `state`, reaching `host` as this machine's.
    fn engine(host: &Arc<Host>, state: AppState, plugins: Plugins) -> Model<Ide> {
        let ide = Ide::in_memory_from(plugins, state);
        let host = host.clone();
        ide.update(|ide| ide.reach_chat_here(move || link_to(&host)));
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
        let state = self.ide.read().state().borrow().clone();
        cx.update_window(self.window, |_, window, _| window.remove_window()).unwrap();
        cx.run_until_parked();
        let ide = Self::engine(&self.host, state, Plugins::new(Vec::new(), Vec::new()));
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

    /// Click `id`, once it is drawn.
    fn click(&self, id: impl Into<ElementId>, cx: &mut TestAppContext) {
        let id = id.into();
        let deadline = Instant::now() + PATIENCE;
        while !self.shows(id.clone(), cx) {
            assert!(Instant::now() < deadline, "{id:?} was not drawn in time");
            std::thread::sleep(Duration::from_millis(10));
        }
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
        made.unwrap()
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
}

#[gpui_kit::test]
fn a_full_disk_warns_and_the_chat_recovers_without_another_message(cx: &mut TestAppContext) {
    let fixture = Fixture::start(cx);
    let id = fixture.new_thread(cx);
    fixture.until_both_show(&id, &fixture.app, cx);
    let store = cx.update(|cx| fixture.store(&fixture.app, cx).unwrap());
    // Fail the real host's transactions in this fixture's temporary database.
    // Streaming begins normally. Neither the final item nor the turn end fits.
    let db = rusqlite::Connection::open(Paths::new(fixture._home.path().join(".agent-chat")).db_file()).unwrap();
    db.execute_batch("CREATE TRIGGER full_disk BEFORE INSERT ON events
        WHEN (NEW.type = 'turn_updated' AND json_extract(NEW.payload, '$.turn.status') = 'completed')
          OR (NEW.type = 'item_upserted' AND json_extract(NEW.payload, '$.item.body.kind') = 'assistant_message'
              AND json_extract(NEW.payload, '$.item.status') = 'completed')
        BEGIN SELECT RAISE(ABORT, 'database or disk is full'); END;").unwrap();
    cx.update(|cx| store.update(cx, |store, cx| store.send_message(id.clone(), "Answer".into(), vec![], cx)));
    fixture.until("a warning without pressing Stop", cx, |this, cx| {
        cx.update_window(this.window, |_, window, _| window.try_find("notice").is_some()).unwrap()
    });
    db.execute_batch("DROP TRIGGER full_disk").unwrap();
    fixture.until("the host retries the answer and turn end", cx, |_, cx| {
        let state = store.read(cx).selected_thread().unwrap();
        state.read(cx).model.as_ref().is_some_and(|model| {
            model.turns.len() == 1 && model.turns[0].status == TurnStatus::Completed
                && model.thread.status == loft_protocol::ThreadStatus::Idle
                && model.items.iter().any(|item| item.status == ItemStatus::Completed
                    && matches!(&item.body, ItemBody::AssistantMessage { text } if text == ANSWER))
        })
    });
    fixture.check_idle_chat(cx);
}

#[gpui_kit::test]
fn stop_resyncs_a_stale_chat_when_the_host_has_no_running_turn(cx: &mut TestAppContext) {
    let fixture = Fixture::start(cx);
    let id = fixture.new_thread(cx);
    fixture.until_both_show(&id, &fixture.app, cx);
    let store = cx.update(|cx| fixture.store(&fixture.app, cx).unwrap());
    cx.update(|cx| store.update(cx, |store, cx| store.send_message(id.clone(), "Answer".into(), vec![], cx)));
    let state = cx.update(|cx| store.read(cx).selected_thread().unwrap());
    let finished = |_: &Fixture, cx: &mut App| {
        state.read(cx).model.as_ref().is_some_and(|model| model.last_turn().is_some_and(|turn| turn.status == TurnStatus::Completed))
    };
    fixture.until("the agent finished", cx, finished);
    // Simulate missing just the terminal event in the client's copy.
    state.update(cx, |state, cx| {
        let model = state.model.as_mut().unwrap();
        model.turns[0].status = TurnStatus::Running;
        model.thread.status = loft_protocol::ThreadStatus::Running;
        cx.notify();
    });
    fixture.click("stop", cx);
    fixture.until("the real final status is restored", cx, finished);
    fixture.check_idle_chat(cx);
}

#[gpui_kit::test]
fn the_title_bar_tracks_working_agents_with_projects_hidden(cx: &mut TestAppContext) {
    let fixture = Fixture::start(cx);
    let id = fixture.new_thread(cx);
    fixture.until_both_show(&id, &fixture.app, cx);
    fixture.ide.update(|ide| ide.change_window(|window| window.set_projects_panel_visible(false)));
    let store = cx.update(|cx| fixture.store(&fixture.app, cx).unwrap());
    assert!(!fixture.shows("working-agents", cx));
    cx.update(|cx| store.update(cx, |store, cx| store.send_message(id.clone(), "Wait for interrupt".into(), Vec::new(), cx)));
    let count = |this: &Fixture, cx: &mut App| this.shell.read(cx).threads.read(cx).working(cx);
    fixture.until("one agent working", cx, |this, cx| count(this, cx) == 1);
    let current_dot = |cx: &mut App| {
        let rows = fixture.shell.read(cx).threads.read(cx).rows(agent_chat_ui::active::ThreadSet::Active, cx);
        assert_eq!(rows[0].dot.id, id);
        assert!(rows[0].dot.state.shown);
        cx.update_window(fixture.window, |_, window, cx| {
            window.render_frame(cx);
            let button = window.find("active-threads").bounds().scale(window.scale_factor());
            let foreground = agent_chat_ui::theme::Palette::of(cx).foreground;
            assert!(!window.painted_quads().iter().any(|q| {
                button.contains(&q.bounds.center()) && q.border_color == foreground && q.border_widths.left.0 > 0.
            }), "unexpected selection ring while {:?}", rows[0].dot.state.status);
        }).unwrap();
        rows[0].dot.state.status
    };
    assert_eq!(cx.update(current_dot), loft_protocol::ThreadStatus::Running);
    assert!(!fixture.shows(fixture.project_row(&fixture.app), cx));
    assert!(fixture.shows("working-agents", cx));
    let check_position = |cx: &mut TestAppContext| {
        cx.update_window(fixture.window, |_, window, cx| {
            window.render_frame(cx);
            let count = window.find("working-agents").bounds();
            let dots = window.find("active-threads").bounds();
            let gap = dots.left() - count.right();
            assert!(gap >= gpui_kit::px(0.) && gap <= gpui_kit::px(16.), "unexpected gap {gap:?}");
            assert!((count.center().y - dots.center().y).abs() <= gpui_kit::px(1.));
        }).unwrap();
    };
    check_position(cx);
    fixture.update(cx, |shell, cx| shell.show_chat(None, cx));
    fixture.ide.update(|ide| ide.change_window(|window| window.set_lead_panel_visible(false)));
    cx.run_until_parked();
    check_position(cx);
    cx.update(|cx| store.update(cx, |store, cx| store.interrupt(id.clone(), cx)));
    fixture.until("no agents working", cx, |this, cx| count(this, cx) == 0);
    assert_eq!(cx.update(current_dot), loft_protocol::ThreadStatus::Idle);
    assert!(!fixture.shows("working-agents", cx));
}

#[gpui_kit::test]
fn the_window_and_its_close_tool_share_activity_with_the_host(cx: &mut TestAppContext) {
    use code_code_mcp::{ToolArgs, WindowTools};

    let fixture = Fixture::start(cx);
    let id = fixture.new_thread(cx);
    fixture.until_both_show(&id, &fixture.app, cx);
    fixture.until("the host heard the opening", cx, |this, _| this.thread(&id).active_at_ms.is_some_and(|at| at > 0));
    let tools = super::window_tools::DesktopWindowTools::new(fixture.ide.downgrade(), smol::channel::unbounded().0);
    let args = ToolArgs::new(serde_json::json!({ "project": fixture.app, "thread": id }));
    let result = code_code_core::runtime::block_on(tools.call("close_chat_thread", &args)).unwrap();
    assert_eq!(result["active"], serde_json::json!([]));
    assert_eq!(fixture.thread(&id).active_at_ms, Some(0));
    fixture.until("closing the last thread hides Chat", cx, |this, cx| this.shows_files_only(&this.app, cx));
}

#[gpui_kit::test]
fn a_new_threads_worktree_shows_beside_it(cx: &mut TestAppContext) {
    let fixture = Fixture::start(cx);
    let first = fixture.new_thread(cx);
    fixture.until_both_show(&first, &fixture.app, cx);
    let worktree = fixture.move_to_new_worktree(&first, cx);
    fixture.until_both_show(&first, &worktree, cx);
    let kept = fixture.thread(&first);
    assert!(matches!(&kept.workspace, ThreadWorkspace::Worktree { path, .. } if canonical(Path::new(path)).unwrap() == worktree), "the host keeps {:?}", kept.workspace);
    fixture.send(&first, cx);
    let cwds = fixture.cwds.lock().unwrap().clone();
    assert_eq!(cwds.iter().map(|cwd| canonical(cwd).unwrap()).collect::<Vec<_>>(), vec![worktree], "the agent worked elsewhere");
}

impl Fixture {
    /// The row of the project at `path` in the Projects panel.
    fn project_row(&self, path: &Path) -> ElementId {
        let ix = self.ide.read().projects().iter().position(|project| project.path() == path).unwrap();
        ("project", ix).into()
    }

    fn show_active_threads(&self, cx: &mut TestAppContext) {
        self.click("active-threads", cx);
    }

    /// Send thread `id` of `app` a message, as its chat does, and wait until its agent
    /// answered.
    fn send(&self, id: &ThreadId, cx: &mut TestAppContext) {
        let store = cx.update(|cx| self.store(&self.app, cx).unwrap());
        cx.update(|cx| store.update(cx, |store, cx| store.send_message(id.clone(), "Go".into(), Vec::new(), cx)));
        self.until("the agent answered", cx, |this, cx| {
            let store = this.store(&this.app, cx).unwrap();
            let thread = store.read(cx).listed_threads().find(|thread| thread.id == *id).cloned();
            thread.is_some_and(|thread| thread.is_started() && thread.status == loft_protocol::ThreadStatus::Idle)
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

#[gpui_kit::test]
fn a_thread_picked_from_the_dots_shows_in_the_chat_at_once_and_its_workspace_below(cx: &mut TestAppContext) {
    let fixture = Fixture::start(cx);
    let (first, worktree, second) = fixture.two_threads(cx);
    fixture.show_active_threads(cx);
    let row = format!("active-{first}");
    assert!(fixture.shows(row.clone(), cx));
    cx.update_window(fixture.window, |_, window, cx| window.click(row, cx)).unwrap();
    let shown = cx.update(|cx| fixture.chat_thread(&fixture.app, cx));
    assert_eq!(shown.as_ref(), Some(&first), "the chat showed another thread while its workspace opened");
    fixture.until_both_show(&first, &worktree, cx);
    fixture.show_active_threads(cx);
    fixture.click(format!("active-{second}"), cx);
    fixture.until_both_show(&second, &fixture.app, cx);
}

#[gpui_kit::test]
fn the_last_thread_picked_wins_however_quickly_they_are_picked(cx: &mut TestAppContext) {
    let fixture = Fixture::start(cx);
    let (first, _, second) = fixture.two_threads(cx);
    for _ in 0..3 {
        fixture.show_active_threads(cx);
        let rows = [format!("active-{first}"), format!("active-{second}")];
        for row in &rows {
            assert!(fixture.shows(row.clone(), cx));
        }
        cx.update_window(fixture.window, |_, window, cx| {
            window.click(rows[0].clone(), cx);
            let view = fixture.shell.read(cx).chat.read(cx).chats[&Fixture::owner(&fixture.app)].view.clone();
            view.update(cx, |view, cx| view.open_listed(second.clone(), cx));
        })
        .unwrap();
        fixture.until_both_show(&second, &fixture.app, cx);
        std::thread::sleep(Duration::from_millis(200));
        cx.run_until_parked();
        assert_eq!(fixture.ide_thread().as_deref(), Some(second.0.as_str()), "a slower answer for the first thread took the IDE");
        assert_eq!(fixture.shown_dir().as_deref(), Some(fixture.app.as_path()));
    }
}

#[gpui_kit::test]
fn project_rows_resume_the_last_thread_and_its_worktree(cx: &mut TestAppContext) {
    let fixture = Fixture::start(cx);
    let (first, worktree, second) = fixture.two_threads(cx);
    fixture.show_active_threads(cx);
    fixture.click(format!("active-{first}"), cx);
    fixture.until_both_show(&first, &worktree, cx);
    fixture.click(fixture.project_row(&fixture.notes), cx);
    fixture.until("first visit starts a notes thread", cx, |this, cx| this.shows_new_thread(&this.notes, cx));
    fixture.show_active_threads(cx);
    fixture.click(format!("close-active-{first}"), cx);
    fixture.until("the background worktree thread closed", cx, |this, cx| this.chat_thread(&this.app, cx).is_none());
    fixture.click(fixture.project_row(&fixture.app), cx);
    fixture.until_both_show(&first, &worktree, cx);
    let ix = fixture.ide.read().projects().iter().position(|project| project.path() == fixture.app).unwrap();
    fixture.click(format!("thread-row-{ix}-{second}"), cx);
    fixture.until_both_show(&second, &fixture.app, cx);
}

#[gpui_kit::test]
fn the_thread_project_picker_searches_folded_machines_and_resets_on_reopen(cx: &mut TestAppContext) {
    let fixture = Fixture::start(cx);
    let id = fixture.new_thread(cx);
    fixture.until_both_show(&id, &fixture.app, cx);
    let app = fixture.ide.read().index_of(&Fixture::owner(&fixture.app)).unwrap();
    let notes = fixture.ide.read().index_of(&Fixture::owner(&fixture.notes)).unwrap();
    let machine = ("thread-project-machine", 0usize);
    let current = ("thread-project-option", app);
    let other = ("thread-project-option", notes);
    fixture.click("thread-project", cx);
    assert!(fixture.shows(current, cx));
    cx.update_window(fixture.window, |_, window, _| {
        assert_eq!(window.find(current).selected(), Some(true));
        assert_eq!(window.find(other).selected(), Some(false));
        assert_eq!(window.find(machine).expanded(), Some(true));
        assert!(window.find(machine).bounds().top() >= window.find("thread-project").bounds().bottom());
    }).unwrap();
    fixture.click(machine, cx);
    assert!(!fixture.shows(other, cx));
    cx.update_window(fixture.window, |_, window, cx| window.input("NotEs", cx)).unwrap();
    assert!(fixture.shows(other, cx));
    assert!(!fixture.shows(current, cx));
    cx.update_window(fixture.window, |_, window, cx| window.input("xyz", cx)).unwrap();
    assert!(fixture.shows("thread-project-empty", cx));
    cx.update_window(fixture.window, |_, window, cx| window.press("escape", cx)).unwrap();
    assert!(!fixture.shows("thread-project-empty", cx));
    fixture.until_both_show(&id, &fixture.app, cx);
    fixture.click("thread-project", cx);
    assert!(fixture.shows(current, cx));
    assert!(fixture.shows(other, cx));
    fixture.click(current, cx);
    assert!(!fixture.shows(machine, cx));
    fixture.until_both_show(&id, &fixture.app, cx);
}

#[gpui_kit::test]
fn the_thread_project_picker_accepts_a_search_from_the_keyboard(cx: &mut TestAppContext) {
    let fixture = Fixture::start(cx);
    let id = fixture.new_thread(cx);
    fixture.until_both_show(&id, &fixture.app, cx);
    fixture.click("thread-project", cx);
    cx.update_window(fixture.window, |_, window, cx| window.input("notes", cx)).unwrap();
    let ix = fixture.ide.read().index_of(&Fixture::owner(&fixture.notes)).unwrap();
    assert!(fixture.shows(("thread-project-option", ix), cx));
    cx.update_window(fixture.window, |_, window, cx| window.press("enter", cx)).unwrap();
    fixture.until("the filtered project opens", cx, |this, cx| this.shows_new_thread(&this.notes, cx));
    assert_eq!(fixture.shown_dir().as_ref(), Some(&fixture.notes));
    assert!(!fixture.thread(&id).is_started());
}

#[gpui_kit::test]
fn the_thread_project_picker_moves_an_unsent_message_and_closes_the_empty_source(cx: &mut TestAppContext) {
    let fixture = Fixture::start(cx);
    let id = fixture.new_thread(cx);
    fixture.until_both_show(&id, &fixture.app, cx);
    let ix = fixture.ide.read().index_of(&Fixture::owner(&fixture.notes)).unwrap();
    assert!(fixture.shows("thread-project", cx));
    fixture.click(format!("thread-composer-{id}"), cx);
    cx.update_window(fixture.window, |_, window, cx| window.input("draft", cx)).unwrap();
    fixture.click("thread-project", cx);
    fixture.click(("thread-project-option", ix), cx);
    assert_eq!(fixture.shown_dir().as_ref(), Some(&fixture.notes));
    fixture.until("the notes thread has the draft", cx, |this, cx| {
        this.shows_new_thread(&this.notes, cx)
            && this.chat_thread(&this.notes, cx).is_some_and(|id| this.thread(&id).draft_text() == Some("draft"))
    });
    let target = cx.update(|cx| fixture.chat_thread(&fixture.notes, cx).unwrap());
    assert_eq!(fixture.thread(&id).active_at_ms, Some(0));
    assert!(fixture.thread(&id).draft_text().is_none());
    assert_eq!(canonical(Path::new(&fixture.thread(&target).cwd)).unwrap(), fixture.notes);
    assert!(fixture.shows("thread-project", cx));
    fixture.click(format!("thread-composer-{target}"), cx);
    cx.update_window(fixture.window, |_, window, cx| window.press("enter", cx)).unwrap();
    fixture.until("the new project receives the message", cx, |this, _| this.thread(&target).is_started());
    assert!(!fixture.shows("thread-project", cx));
    assert!(!fixture.thread(&id).is_started());
}

#[gpui_kit::test]
fn leaving_a_pending_thread_project_change_keeps_the_source_draft(cx: &mut TestAppContext) {
    let fixture = Fixture::start(cx);
    let id = fixture.new_thread(cx);
    fixture.until_both_show(&id, &fixture.app, cx);
    fixture.click(format!("thread-composer-{id}"), cx);
    cx.update_window(fixture.window, |_, window, cx| window.input("keep", cx)).unwrap();
    fixture.click(fixture.project_row(&fixture.notes), cx);
    fixture.until("notes is open", cx, |this, cx| this.shows_new_thread(&this.notes, cx));
    let (source, target, store) = cx.update(|cx| {
        let chats = &fixture.shell.read(cx).chat.read(cx).chats;
        let notes = &chats[&Fixture::owner(&fixture.notes)];
        (chats[&Fixture::owner(&fixture.app)].view.downgrade(), notes.view.clone(), notes.store.clone())
    });
    let ready = cx.update(|cx| store.read(cx).creation().clone());
    cx.update(|cx| {
        store.update(cx, |store, cx| store.set_creation(CreationState::Loading, cx));
        target.update(cx, |view, cx| view.start_new_from(source, id.clone(), cx));
    });
    fixture.click(fixture.project_row(&fixture.app), cx);
    fixture.until_both_show(&id, &fixture.app, cx);
    cx.update(|cx| store.update(cx, |store, cx| store.set_creation(ready, cx)));
    fixture.until("the background creation finishes", cx, |this, cx| this.chat_thread(&this.notes, cx).is_some());
    cx.executor().advance_clock(Duration::from_secs(1));
    fixture.until("the original draft remains", cx, |this, _| this.thread(&id).draft_text() == Some("keep"));
    fixture.until_both_show(&id, &fixture.app, cx);
}

#[gpui_kit::test]
fn the_title_switch_spans_projects_and_creates_in_the_last_thread_project(cx: &mut TestAppContext) {
    let fixture = Fixture::start(cx);
    assert!(!fixture.shows("show-threads", cx));
    assert!(!fixture.shows("threads-list", cx));
    let first = fixture.new_thread(cx);
    fixture.until_both_show(&first, &fixture.app, cx);
    fixture.send(&first, cx);
    fixture.update(cx, |shell, cx| shell.show_chat(None, cx));
    fixture.click(fixture.project_row(&fixture.notes), cx);
    fixture.until("notes with no chat open", cx, |this, _| this.shown_dir().as_deref() == Some(this.notes.as_path()));
    assert!(!fixture.shows("closed-chat-threads", cx));
    fixture.ide.update(|ide| ide.change_window(|window| window.set_projects_panel_visible(false)));
    fixture.show_active_threads(cx);
    assert!(fixture.shows(format!("active-{first}"), cx));
    cx.update_window(fixture.window, |_, window, _| {
        assert!(window.find("active-threads").bounds().right() <= window.find("new-thread-button").bounds().left());
    }).unwrap();
    fixture.click(format!("active-{first}"), cx);
    fixture.until_both_show(&first, &fixture.app, cx);
    assert!(fixture.ide.read().chat_shown().is_none());
    fixture.ide.update(|ide| ide.change_window(|window| window.set_projects_panel_visible(true)));
    fixture.click(fixture.project_row(&fixture.notes), cx);
    let another = fixture.new_thread(cx);
    fixture.until_both_show(&another, &fixture.app, cx);
    let notes = fixture.ide.read().index_of(&Fixture::owner(&fixture.notes)).unwrap();
    cx.update_window(fixture.window, |_, window, cx| window.hover(("project", notes), cx)).unwrap();
    fixture.click(("project-new-thread", notes), cx);
    fixture.until("a new thread in notes", cx, |this, cx| this.chat_thread(&this.notes, cx).is_some());
    let second = cx.update(|cx| fixture.chat_thread(&fixture.notes, cx).unwrap());
    fixture.show_active_threads(cx);
    let assert_above = |newer: &ThreadId, older: &ThreadId, cx: &mut TestAppContext| {
        assert!(fixture.shows(format!("active-{newer}"), cx));
        cx.update_window(fixture.window, |_, window, _| {
            let top = |id: &ThreadId| window.find(format!("active-{id}")).bounds().top();
            assert!(top(newer) < top(older));
        }).unwrap();
    };
    assert_above(&second, &first, cx);
    fixture.click(format!("active-{first}"), cx);
    fixture.until_both_show(&first, &fixture.app, cx);
    assert!(fixture.ide.read().chat_shown().is_some());
    fixture.show_active_threads(cx);
    assert_above(&first, &second, cx);
    fixture.click(format!("active-{second}"), cx);
    fixture.until("the notes thread and its project", cx, |this, cx| {
        this.shown_dir().as_deref() == Some(this.notes.as_path()) && this.chat_thread(&this.notes, cx).as_ref() == Some(&second)
    });
}

#[gpui_kit::test]
fn the_global_switch_closes_background_and_last_threads_without_showing_history(cx: &mut TestAppContext) {
    let fixture = Fixture::start(cx);
    let first = fixture.new_thread(cx);
    fixture.until_both_show(&first, &fixture.app, cx);
    fixture.send(&first, cx);
    fixture.click(fixture.project_row(&fixture.notes), cx);
    fixture.until("notes starts a thread", cx, |this, cx| this.shows_new_thread(&this.notes, cx));
    let initial = cx.update(|cx| fixture.chat_thread(&fixture.notes, cx).unwrap());
    let ix = fixture.ide.read().active().unwrap();
    cx.update_window(fixture.window, |_, window, cx| window.hover(("project", ix), cx)).unwrap();
    fixture.click(("project-new-thread", ix), cx);
    fixture.until("plus starts another notes thread", cx, |this, cx| {
        this.shows_new_thread(&this.notes, cx) && this.chat_thread(&this.notes, cx).as_ref() != Some(&initial)
    });
    let current = cx.update(|cx| fixture.chat_thread(&fixture.notes, cx).unwrap());
    fixture.show_active_threads(cx);
    fixture.click("close-idle", cx);
    fixture.until("idle app thread closed", cx, |this, _| this.thread(&first).active_at_ms == Some(0));
    assert_eq!(cx.update(|cx| fixture.chat_thread(&fixture.notes, cx)), Some(current.clone()));
    assert_eq!(fixture.shown_dir().as_deref(), Some(fixture.notes.as_path()));
    let notes_threads = |cx: &mut App| fixture.store(&fixture.notes, cx).unwrap().read(cx).listed_threads().count();
    let before = cx.update(notes_threads);
    fixture.click(format!("close-active-{current}"), cx);
    fixture.until("closing the last notes thread hides Chat", cx, |this, cx| this.shows_files_only(&this.notes, cx));
    assert_eq!(cx.update(notes_threads), before);
    assert!(!cx.update(|cx| fixture.shell.read(cx).chat.read(cx).is_visible()));
    assert!(!fixture.shows("threads-list", cx));
    assert!(fixture.shows("new-thread-button", cx));
    fixture.click(fixture.project_row(&fixture.app), cx);
    fixture.until("browsing app leaves Chat hidden", cx, |this, _| this.shown_dir().as_ref() == Some(&this.app) && this.ide.read().chat_shown().is_none());
    fixture.click("new-thread-button", cx);
    fixture.until("plus shows Chat with a new thread", cx, |this, cx| {
        this.shows_new_thread(&this.notes, cx) && this.chat_thread(&this.notes, cx).as_ref() != Some(&current)
    });
    assert_eq!(cx.update(notes_threads), before + 1);
    fixture.click(fixture.project_row(&fixture.app), cx);
    fixture.until_both_show(&first, &fixture.app, cx);
    fixture.until("the closed thread reopens", cx, |this, _| this.thread(&first).active_at_ms.is_some_and(|at| at > 0));
}

#[gpui_kit::test]
fn new_thread_shortcut_from_the_composer_opens_another_thread(cx: &mut TestAppContext) {
    let fixture = Fixture::start(cx);
    let first = fixture.new_thread(cx);
    fixture.until_both_show(&first, &fixture.app, cx);
    fixture.click(format!("thread-composer-{first}"), cx);
    let keys = match cfg!(target_os = "macos") {
        true => "cmd-n",
        false => "ctrl-n",
    };
    cx.update_window(fixture.window, |_, window, cx| window.press(keys, cx)).unwrap();
    fixture.until("the shortcut opens a new thread", cx, |this, cx| {
        this.shows_new_thread(&this.app, cx) && this.chat_thread(&this.app, cx).is_some_and(|id| id != first)
    });
}

#[gpui_kit::test]
fn the_close_tab_key_closes_the_subagent_shown_and_not_the_file_behind_it(cx: &mut TestAppContext) {
    let fixture = Fixture::start(cx);
    let thread = fixture.new_thread(cx);
    fixture.until_both_show(&thread, &fixture.app, cx);
    let file = fixture.app.join("lib.rs");
    let store = cx.update(|cx| fixture.store(&fixture.app, cx).unwrap());
    cx.update_window(fixture.window, |_, window, cx| {
        let view = fixture.shell.read(cx).current_view().unwrap();
        view.update(cx, |view, cx| view.open_file(file, window, cx));
    })
    .unwrap();
    let open_files = |this: &Fixture| this.ide.read().current().unwrap().read().docs().len();
    fixture.until("the file is open", cx, |this, _| open_files(this) == 1);
    fixture.update(cx, |shell, cx| {
        let subagent = cx.new(|cx| AgentView::new(store, thread, ItemId::new(), cx));
        shell.current_view().unwrap().update(cx, |view, cx| view.show_subagent(subagent, cx));
    });
    assert!(fixture.shows(("agent-tab", 0_usize), cx));
    cx.update_window(fixture.window, |_, window, cx| window.press("ctrl-f4", cx)).unwrap();
    assert!(!fixture.shows(("agent-tab", 0_usize), cx));
    assert_eq!(open_files(&fixture), 1);
}

/// A remote plugin's flow whose first step comes when the test sends it.
struct Steps(smol::channel::Receiver<FlowStep>);

impl Flow for Steps {
    fn start(&self) -> LocalFuture<FlowStep> {
        let steps = self.0.clone();
        Box::pin(async move { steps.recv().await.unwrap() })
    }

    fn answer(&self, _: FlowAnswer) -> LocalFuture<FlowStep> {
        self.start()
    }
}

#[gpui_kit::test]
fn a_flow_goes_on_over_the_project_switched_to_and_keeps_the_keyboard(cx: &mut TestAppContext) {
    let fixture = Fixture::start(cx);
    let (steps, coming) = smol::channel::unbounded();
    let (chosen, choice) = smol::channel::bounded(1);
    cx.update_window(fixture.window, |_, window, cx| {
        fixture.shell.update(cx, |shell, cx| shell.run_flow(Some(("remote", Box::new(Steps(coming)))), Some(chosen), window, cx));
    })
    .unwrap();
    assert!(fixture.shows("flow-palette", cx));
    let notes = cx.update(|_| fixture.ide.read().index_of(&Fixture::owner(&fixture.notes)).unwrap());
    cx.update_window(fixture.window, |_, window, cx| window.press(&format!("alt-{}", notes + 1), cx)).unwrap();
    fixture.until("the other project shows", cx, |this, _| this.shown_dir().as_ref() == Some(&this.notes));
    assert!(fixture.shows("flow-palette", cx));
    let pick = Pick { placeholder: "Folder".into(), items: Vec::new(), typed: Some("Open {}".into()), working: "Opening...".into(), query: String::new(), title: None };
    steps.try_send(FlowStep::Pick(pick)).unwrap();
    cx.run_until_parked();
    cx.update_window(fixture.window, |_, window, cx| window.input("work", cx)).unwrap();
    cx.update_window(fixture.window, |_, window, cx| window.press("enter", cx)).unwrap();
    steps.try_send(FlowStep::Chosen(PathBuf::from("/srv/work"))).unwrap();
    fixture.until("the folder typed is chosen", cx, |_, _| choice.len() == 1);
    assert_eq!(choice.try_recv(), Ok(PathBuf::from("/srv/work")));
    assert!(!fixture.shows("flow-palette", cx));
}

#[gpui_kit::test]
fn a_folder_choice_closed_without_one_is_answered(cx: &mut TestAppContext) {
    let fixture = Fixture::start(cx);
    let (steps, coming) = smol::channel::unbounded();
    let (chosen, choice) = smol::channel::bounded::<PathBuf>(1);
    cx.update_window(fixture.window, |_, window, cx| {
        fixture.shell.update(cx, |shell, cx| shell.run_flow(Some(("remote", Box::new(Steps(coming)))), Some(chosen), window, cx));
    })
    .unwrap();
    let pick = Pick { placeholder: "Folder".into(), items: Vec::new(), typed: None, working: String::new(), query: String::new(), title: None };
    steps.try_send(FlowStep::Pick(pick)).unwrap();
    assert!(fixture.shows("flow-palette", cx));
    cx.update_window(fixture.window, |_, window, cx| window.press("escape", cx)).unwrap();
    assert!(!fixture.shows("flow-palette", cx));
    assert!(choice.is_closed(), "whoever asked for the folder hears that none was chosen");
}

#[gpui_kit::test]
fn ctrl_tab_previews_active_threads_until_control_is_released(cx: &mut TestAppContext) {
    use gpui_kit::Modifiers;
    use gpui_kit::test::TestEventExt as _;

    let fixture = Fixture::start(cx);
    let (first, worktree, second) = fixture.two_threads(cx);
    let third = fixture.new_thread(cx);
    fixture.until_both_show(&third, &fixture.app, cx);
    let hold = |modifiers, cx: &mut TestAppContext| {
        cx.update_window(fixture.window, |_, window, cx| window.change_modifiers(modifiers, cx)).unwrap();
    };
    let tab = |cx: &mut TestAppContext| {
        cx.update_window(fixture.window, |_, window, cx| {
            window.key_down("tab", false, cx);
            window.key_up("tab", cx);
        }).unwrap();
        assert!(fixture.shows("thread-palette", cx));
    };
    let release = |cx: &mut TestAppContext| {
        cx.update_window(fixture.window, |_, window, cx| window.change_modifiers(Modifiers::default(), cx)).unwrap();
        assert!(!fixture.shows("thread-palette", cx));
    };
    hold(Modifiers::control(), cx);
    tab(cx);
    assert_eq!(cx.update(|cx| fixture.chat_thread(&fixture.app, cx)), Some(third.clone()));
    tab(cx);
    hold(Modifiers::control_shift(), cx);
    tab(cx);
    cx.update_window(fixture.window, |_, window, cx| window.change_modifiers(Modifiers::control(), cx)).unwrap();
    assert!(fixture.shows("thread-palette", cx));
    assert_eq!(cx.update(|cx| fixture.chat_thread(&fixture.app, cx)), Some(third.clone()));
    release(cx);
    fixture.until_both_show(&second, &fixture.app, cx);

    hold(Modifiers::control_shift(), cx);
    tab(cx);
    release(cx);
    fixture.until_both_show(&first, &worktree, cx);

    hold(Modifiers::control(), cx);
    tab(cx);
    cx.update_window(fixture.window, |_, window, cx| window.press("escape", cx)).unwrap();
    release(cx);
    assert_eq!(cx.update(|cx| fixture.chat_thread(&fixture.app, cx)), Some(first));
}

#[gpui_kit::test]
fn ctrl_tab_repeats_until_control_is_released_before_tab(cx: &mut TestAppContext) {
    use gpui_kit::Modifiers;
    use gpui_kit::test::TestEventExt as _;

    let fixture = Fixture::start(cx);
    let (first, worktree, _) = fixture.two_threads(cx);
    let third = fixture.new_thread(cx);
    fixture.until_both_show(&third, &fixture.app, cx);
    cx.update_window(fixture.window, |_, window, cx| {
        window.change_modifiers(Modifiers::control(), cx);
        window.key_down("tab", false, cx);
        window.key_down("tab", true, cx);
    }).unwrap();
    assert!(fixture.shows("thread-palette", cx));
    assert_eq!(cx.update(|cx| fixture.chat_thread(&fixture.app, cx)), Some(third));
    cx.update_window(fixture.window, |_, window, cx| {
        window.change_modifiers(Modifiers::default(), cx);
        // Wayland repeats can carry the modifiers of the original press.
        window.key_down("ctrl-tab", true, cx);
        window.key_up("tab", cx);
    }).unwrap();
    assert!(!fixture.shows("thread-palette", cx));
    fixture.until_both_show(&first, &worktree, cx);
}

#[gpui_kit::test]
fn ctrl_tab_switches_projects_without_revealing_hidden_chat(cx: &mut TestAppContext) {
    use gpui_kit::Modifiers;
    use gpui_kit::test::TestEventExt as _;

    let fixture = Fixture::start(cx);
    let first = fixture.new_thread(cx);
    fixture.until_both_show(&first, &fixture.app, cx);
    fixture.send(&first, cx);
    fixture.click(fixture.project_row(&fixture.notes), cx);
    fixture.until("notes starts a thread", cx, |this, cx| this.shows_new_thread(&this.notes, cx));
    fixture.update(cx, |shell, cx| shell.show_chat(None, cx));
    fixture.until("the chat hides", cx, |this, _| this.ide.read().chat_shown().is_none());
    cx.update_window(fixture.window, |_, window, cx| {
        window.change_modifiers(Modifiers::control(), cx);
        window.key_down("tab", false, cx);
        window.key_up("tab", cx);
        assert!(window.try_find("thread-palette").is_some());
        assert_eq!(fixture.shown_dir().as_deref(), Some(fixture.notes.as_path()));
        window.change_modifiers(Modifiers::default(), cx);
    }).unwrap();
    fixture.until_both_show(&first, &fixture.app, cx);
    assert!(fixture.ide.read().chat_shown().is_none());
}

#[gpui_kit::test]
fn the_command_palette_opens_thread_search(cx: &mut TestAppContext) {
    let fixture = Fixture::start(cx);
    let (first, worktree, second) = fixture.two_threads(cx);
    let command = cx.update_window(fixture.window, |_, window, cx| {
        window.press(if cfg!(target_os = "macos") {
            "cmd-shift-p"
        } else {
            "ctrl-shift-p"
        }, cx);
        let bounds = window.find("command").bounds();
        window.input("Switch Threads", cx);
        window.press("enter", cx);
        bounds
    }).unwrap();
    assert!(fixture.shows("thread-palette", cx));
    assert!(fixture.shows(format!("active-{first}"), cx));
    assert!(fixture.shows(format!("active-{second}"), cx));
    cx.update_window(fixture.window, |_, window, cx| {
        let search = window.find("thread-search").bounds();
        assert_eq!(search.origin, command.origin);
        assert_eq!(search.size.width, command.size.width);
        window.press("down", cx);
        window.press("enter", cx);
    }).unwrap();
    fixture.until_both_show(&first, &worktree, cx);
}

#[gpui_kit::test]
fn the_title_switch_pages_searches_and_reopens_closed_threads(cx: &mut TestAppContext) {
    let fixture = Fixture::start(cx);
    let active = fixture.new_thread(cx);
    fixture.until_both_show(&active, &fixture.app, cx);
    let ids = chat_runtime::handle().block_on(async {
        let (ours, theirs) = tokio::io::duplex(BUFFER);
        fixture.host.serve(theirs);
        let (client, _events) = Client::connect_over(Box::new(ours), ClientKind::LocalUi, "test", &[]).await.unwrap();
        let mut ids = Vec::new();
        for index in 0..7 {
            let harness = HarnessId(code_code_chat::threads::DEFAULT_AGENT.into());
            let id = agent_chat_connect::start_thread(&client, fixture.notes.to_string_lossy().into_owned(), harness).await.unwrap();
            client.request(loft_protocol::Request::SetDraft {
                thread_id: id.clone(), text: format!("Plan {index}"),
            }).await.unwrap();
            client.request(loft_protocol::Request::SetThreadActive {
                thread_id: id.clone(), activity: loft_protocol::ThreadActivity::Close,
            }).await.unwrap();
            ids.push(id);
        }
        ids
    });
    fixture.show_active_threads(cx);
    fixture.until("a second page of closed threads", cx, |this, cx| cx.update_window(this.window, |_, window, _| window.try_find("load-more-threads").is_some()).unwrap());
    let oldest = format!("closed-{}", ids[0]);
    assert!(!fixture.shows(oldest.clone(), cx));
    assert!(fixture.shows(format!("active-{active}"), cx));
    fixture.click("load-more-threads", cx);
    assert!(!fixture.shows("load-more-threads", cx));
    assert!(fixture.shows(oldest.clone(), cx));
    fixture.click("thread-search", cx);
    cx.update_window(fixture.window, |_, window, cx| window.input("PLAN 0", cx)).unwrap();
    fixture.until("only the matching draft remains", cx, |this, cx| {
        cx.update_window(this.window, |_, window, _| {
            window.try_find(oldest.clone()).is_some() && window.try_find(format!("closed-{}", ids[6])).is_none() && window.try_find(format!("active-{active}")).is_none()
        }).unwrap()
    });
    fixture.click(oldest, cx);
    fixture.until("the closed thread opens in notes", cx, |this, cx| this.chat_thread(&this.notes, cx).as_ref() == Some(&ids[0]));
    fixture.show_active_threads(cx);
    fixture.until("the reopened thread is active", cx, |this, cx| cx.update_window(this.window, |_, window, _| window.try_find(format!("active-{}", ids[0])).is_some()).unwrap());
    assert!(!fixture.shows(format!("closed-{}", ids[0]), cx));
    assert!(fixture.shows(format!("active-{active}"), cx));
}

#[gpui_kit::test]
fn with_the_chat_hidden_a_dot_in_the_title_bar_switches_the_ide(cx: &mut TestAppContext) {
    let fixture = Fixture::start(cx);
    let (first, worktree, second) = fixture.two_threads(cx);
    fixture.update(cx, |shell, cx| shell.show_chat(None, cx));
    fixture.until("the chat hides", cx, |this, _| this.ide.read().chat_shown().is_none());
    fixture.click("active-threads", cx);
    fixture.click(format!("active-{first}"), cx);
    fixture.until_both_show(&first, &worktree, cx);
    assert!(fixture.ide.read().chat_shown().is_none(), "the dot showed the chat");
    fixture.click("active-threads", cx);
    fixture.click(format!("active-{second}"), cx);
    fixture.until_both_show(&second, &fixture.app, cx);
}

#[gpui_kit::test]
fn enter_opens_the_file_selected_with_the_explorer_arrows(cx: &mut TestAppContext) {
    let fixture = Fixture::start(cx);
    fixture.until("the explorer loaded", cx, |this, _| {
        this.ide.read().current().is_some_and(|current| current.read().explorer().is_some())
    });
    let press = |key: &str, cx: &mut TestAppContext| {
        cx.update_window(fixture.window, |_, window, cx| {
            window.render_frame(cx);
            window.press(key, cx);
        }).unwrap();
        cx.run_until_parked();
    };
    press(if cfg!(target_os = "macos") {
        "cmd-shift-e"
    } else {
        "ctrl-shift-e"
    }, cx);
    press("down", cx);
    press("up", cx);
    let current = fixture.ide.read().current().unwrap();
    assert!(current.read().docs().is_empty());
    press("enter", cx);
    assert_eq!(current.read().docs().active().map(|doc| doc.path.clone()), Some(fixture.app.join("lib.rs")));
    press("enter", cx);
    assert_eq!(current.read().docs().len(), 1);
}

#[gpui_kit::test]
fn what_a_threads_chat_asks_is_done_in_its_workspace(cx: &mut TestAppContext) {
    let fixture = Fixture::start(cx);
    let (first, worktree, _) = fixture.two_threads(cx);
    fixture.show_active_threads(cx);
    fixture.click(format!("active-{first}"), cx);
    fixture.until_both_show(&first, &worktree, cx);
    let store = cx.update(|cx| fixture.store(&fixture.app, cx).unwrap());
    cx.update(|cx| store.update(cx, |_, cx| cx.emit(StoreEvent::OpenFile { thread_id: first.clone(), rel_path: "lib.rs".into() })));
    let file = worktree.join("lib.rs");
    fixture.until("the worktree's file opens", cx, |this, _| {
        this.ide.read().current().is_some_and(|current| current.read().docs().active().is_some_and(|doc| doc.path == file))
    });
    cx.update(|cx| store.update(cx, |_, cx| cx.emit(StoreEvent::RunCommand { thread_id: first.clone(), title: "Here".into(), command: "echo ok > terminal-ran.txt".into() })));
    fixture.until("the command runs in the worktree", cx, |this, _| {
        worktree.join("terminal-ran.txt").exists()
            && this.ide.read().current().is_some_and(|current| current.read().terminal_tabs().iter().any(|tab| tab.title == "Here"))
    });
    assert!(!fixture.app.join("terminal-ran.txt").exists());
}

#[gpui_kit::test]
fn opening_a_workspace_preserves_the_width_of_chat(cx: &mut TestAppContext) {
    use crate::workspace::{NoticeAction, ThreadNotice};
    use gpui_kit::{px, size};

    let fixture = Fixture::start(cx);
    let id = fixture.new_thread(cx);
    fixture.until_both_show(&id, &fixture.app, cx);
    cx.simulate_window_resize(fixture.window, size(px(1250.), px(900.)));
    let chat_bounds = |cx: &mut TestAppContext| {
        assert!(fixture.shows("chat-panel", cx));
        cx.update_window(fixture.window, |_, window, _| window.find("chat-panel").bounds()).unwrap()
    };
    for (editor, right) in [(false, true), (false, false), (true, true), (true, false)] {
        fixture.ide.update(|ide| {
            ide.change_window(|window| window.set_lead_panel_visible(true));
            ide.change_window(|window| window.set_editor_area_visible(editor));
            ide.change_window(|window| window.set_right_panel_visible(right));
        });
        let before = chat_bounds(cx);
        assert!(before.size.width > px(0.));
        let notice = ThreadNotice {
            title: "Opening this thread's workspace".into(),
            detail: "".into(),
            actions: vec![NoticeAction { label: "Open Original".into(), run: Rc::new(|_, _| {}) }],
        };
        fixture.update(cx, |shell, cx| {
            shell.notice = Some((Fixture::owner(&fixture.app), Rc::new(notice)));
            shell.show_notice(cx);
        });
        let during = chat_bounds(cx);
        assert_eq!(during.size.width, before.size.width, "editor={editor}, right={right}");
        assert_eq!(during.left(), before.left());
        cx.update_window(fixture.window, |_, window, _| {
            let action = window.find(("thread-notice-action", 0usize)).bounds();
            assert!(action.size.width > px(0.));
            assert!(action.right() <= window.viewport_size().width);
            if editor || right {
                assert_eq!(during, before);
                assert!(action.left() >= during.right());
            } else {
                assert!(action.top() >= during.bottom());
            }
        }).unwrap();
        fixture.update(cx, |shell, cx| {
            shell.notice = None;
            shell.show_notice(cx);
        });
        assert_eq!(chat_bounds(cx), before);
    }
}

#[gpui_kit::test]
fn a_thread_whose_worktree_is_gone_says_why_until_the_original_is_asked_for(cx: &mut TestAppContext) {
    let fixture = Fixture::start(cx);
    let (first, worktree, _) = fixture.two_threads(cx);
    std::fs::write(fixture.app.join("local.rs"), "local").unwrap();
    fixture.until("the original has one change", cx, |this, cx| this.changed_files(cx) == Some(1));
    assert!(fixture.shows("toggle-editor-area", cx));
    fixture.remove_worktree(&worktree);
    fixture.show_active_threads(cx);
    fixture.click(format!("active-{first}"), cx);
    fixture.until("a notice says why", cx, |this, cx| this.notice(cx).as_deref() == Some("This thread's workspace cannot be opened"));
    assert_eq!(cx.update(|cx| fixture.chat_thread(&fixture.app, cx)), Some(first.clone()));
    assert_ne!(fixture.shown_dir().as_deref(), Some(worktree.as_path()), "the gone worktree shows");
    assert!(!fixture.shows("toggle-editor-area", cx), "the status bar acts on the workspace behind the notice");
    assert!(cx.update(|cx| fixture.store(&fixture.app, cx).unwrap().read(cx).git().is_none()), "the chat still reports the original's changes");
    fixture.click(("thread-notice-action", 1usize), cx);
    fixture.until("app shows its own files without starting a thread", cx, |this, cx| this.shows_files_only(&this.app, cx));
    fixture.until("the original's change returns", cx, |this, cx| this.changed_files(cx) == Some(1));
}

impl Fixture {
    /// How many files are changed in the workspace shown, as its Changes panel and the
    /// chat of `app` both count them; `None` until they agree.
    fn changed_files(&self, cx: &App) -> Option<usize> {
        let view = self.shell.read(cx).current_view()?;
        let shown = view.read(cx).git(cx)?.changed_files;
        let chat = self.store(&self.app, cx)?.read(cx).git()?.changed_files;
        (shown == chat).then_some(shown)
    }
}

#[gpui_kit::test]
fn the_changes_shown_are_those_of_where_the_thread_shown_works(cx: &mut TestAppContext) {
    let fixture = Fixture::start(cx);
    let (first, worktree, second) = fixture.two_threads(cx);
    std::fs::write(worktree.join("new.rs"), "fn new() {}\n").unwrap();
    fixture.show_active_threads(cx);
    fixture.click(format!("active-{first}"), cx);
    fixture.until_both_show(&first, &worktree, cx);
    fixture.until("the worktree's change shows", cx, |this, cx| this.changed_files(cx) == Some(1));
    fixture.show_active_threads(cx);
    fixture.click(format!("active-{second}"), cx);
    fixture.until_both_show(&second, &fixture.app, cx);
    fixture.until("the project's own changes show", cx, |this, cx| this.changed_files(cx) == Some(0));
}

#[gpui_kit::test]
fn another_project_picked_while_a_threads_workspace_opens_stays(cx: &mut TestAppContext) {
    let fixture = Fixture::start(cx);
    let (first, _, _) = fixture.two_threads(cx);
    fixture.show_active_threads(cx);
    let (row, notes) = (format!("active-{first}"), fixture.project_row(&fixture.notes));
    assert!(fixture.shows(row.clone(), cx) && fixture.shows(notes.clone(), cx));
    cx.update_window(fixture.window, |_, window, cx| {
        window.click(row, cx);
        window.click(notes, cx);
    })
    .unwrap();
    fixture.until("notes shows", cx, |this, cx| this.shown_dir().as_deref() == Some(this.notes.as_path()) && this.notice(cx).is_none());
    std::thread::sleep(Duration::from_millis(200));
    fixture.until("notes still shows", cx, |this, cx| this.shows_new_thread(&this.notes, cx));
}

#[gpui_kit::test]
fn a_restart_with_the_chat_hidden_shows_the_thread_shown_last_where_it_works(cx: &mut TestAppContext) {
    let fixture = Fixture::start(cx);
    let (first, worktree, _) = fixture.two_threads(cx);
    fixture.show_active_threads(cx);
    fixture.click(format!("active-{first}"), cx);
    fixture.until_both_show(&first, &worktree, cx);
    fixture.update(cx, |shell, cx| shell.show_chat(None, cx));
    fixture.until("the chat hides", cx, |this, _| this.ide.read().chat_shown().is_none());
    let fixture = fixture.restart(cx);
    fixture.until_both_show(&first, &worktree, cx);
    assert!(fixture.ide.read().chat_shown().is_none(), "the restart showed the chat");
}

#[gpui_kit::test]
fn first_visit_finds_closed_history_without_a_saved_selection(cx: &mut TestAppContext) {
    let fixture = Fixture::start(cx);
    let id = chat_runtime::handle().block_on(async {
        let (ours, theirs) = tokio::io::duplex(BUFFER);
        fixture.host.serve(theirs);
        let (client, _events) = Client::connect_over(Box::new(ours), ClientKind::LocalUi, "test", &[]).await.unwrap();
        let harness = HarnessId(code_code_chat::threads::DEFAULT_AGENT.into());
        let id = agent_chat_connect::start_thread(&client, fixture.notes.to_string_lossy().into_owned(), harness).await.unwrap();
        client.request(loft_protocol::Request::SetThreadActive {
            thread_id: id.clone(), activity: loft_protocol::ThreadActivity::Close,
        }).await.unwrap();
        id
    });
    fixture.click(fixture.project_row(&fixture.notes), cx);
    fixture.until("the existing thread reopens", cx, |this, cx| {
        this.chat_thread(&this.notes, cx).as_ref() == Some(&id)
            && this.thread(&id).active_at_ms.is_some_and(|at| at > 0)
    });
    assert_eq!(cx.update(|cx| fixture.store(&fixture.notes, cx).unwrap().read(cx).listed_threads().count()), 1);
}

/// A window tool can request a thread by ID. The host also knows other projects' IDs.
#[gpui_kit::test]
fn opening_another_projects_thread_never_subscribes_or_sends_to_it(cx: &mut TestAppContext) {
    let fixture = Fixture::start(cx);
    let own = fixture.new_thread(cx);
    fixture.until_both_show(&own, &fixture.app, cx);
    let foreign = chat_runtime::handle().block_on(async {
        let (ours, theirs) = tokio::io::duplex(BUFFER);
        fixture.host.serve(theirs);
        let (client, _events) = Client::connect_over(Box::new(ours), ClientKind::LocalUi, "test", &[]).await.unwrap();
        let harness = HarnessId(code_code_chat::threads::DEFAULT_AGENT.into());
        agent_chat_connect::start_thread(&client, fixture.notes.to_string_lossy().into_owned(), harness).await.unwrap()
    });
    let store = cx.update(|cx| fixture.store(&fixture.app, cx).unwrap());
    fixture.until("the other project has a thread", cx, |_, cx| store.read(cx).workspace.threads.iter().any(|thread| thread.id == foreign));
    let ix = fixture.ide.read().active();
    fixture.ide.update(|ide| ide.show_chat(ix, Some(foreign.0.clone()))).unwrap();
    fixture.until("the IDE rejects the wrong project", cx, |this, cx| this.notice(cx).as_deref() == Some("This thread's workspace cannot be opened"));
    cx.update(|cx| {
        assert!(store.read(cx).selected.is_none());
        assert!(!store.read(cx).threads.contains_key(&foreign));
        store.update(cx, |store, cx| store.send_message(foreign.clone(), "Wrong project".into(), Vec::new(), cx));
    });
    fixture.ide.update(|ide| ide.show_chat(ix, Some(own.0.clone()))).unwrap();
    fixture.until_both_show(&own, &fixture.app, cx);
    fixture.send(&own, cx);
    assert!(!fixture.thread(&foreign).is_started());
    assert_eq!(fixture.thread(&foreign).active_at_ms, None);
}

/// The same ID and revision can outlive a checkout removed outside the IDE.
#[gpui_kit::test]
fn picking_the_current_thread_again_checks_its_worktree(cx: &mut TestAppContext) {
    let fixture = Fixture::start(cx);
    let first = fixture.new_thread(cx);
    let worktree = fixture.move_to_new_worktree(&first, cx);
    fixture.until_both_show(&first, &worktree, cx);
    fixture.send(&first, cx);
    fixture.show_active_threads(cx);
    fixture.remove_worktree(&worktree);
    fixture.click(format!("active-{first}"), cx);
    fixture.until("the deleted worktree is unavailable", cx, |this, cx| this.notice(cx).as_deref() == Some("This thread's workspace cannot be opened"));
    assert!(!worktree.join(".git").exists());
}

#[gpui_kit::test]
fn the_chat_header_shows_the_local_branch_once(cx: &mut TestAppContext) {
    let fixture = Fixture::start(cx);
    let id = fixture.new_thread(cx);
    fixture.until_both_show(&id, &fixture.app, cx);
    let store = cx.update(|cx| fixture.store(&fixture.app, cx).unwrap());
    fixture.until("the chat sees main", cx, |_, cx| store.read(cx).git().and_then(|git| git.branch.as_deref()) == Some("main"));
    cx.update_window(fixture.window, |_, window, cx| {
        window.render_frame(cx);
        assert_eq!(window.find("thread-destination").label(), Some("main"));
        assert!(window.try_find("chat-close").is_none());
        assert!(window.try_find("thread-work").is_none());
    }).unwrap();
}

/// The branch picker uses the same machine and chat host as the thread it shows.
#[gpui_kit::test]
fn a_branch_change_reaches_the_selected_worktree(cx: &mut TestAppContext) {
    let fixture = Fixture::start(cx);
    git(&fixture.app, &["branch", "feature"]);
    let id = fixture.new_thread(cx);
    let worktree = fixture.move_to_new_worktree(&id, cx);
    fixture.until_both_show(&id, &worktree, cx);
    let store = cx.update(|cx| fixture.store(&fixture.app, cx).unwrap());
    cx.update(|cx| store.update(cx, |store, cx| store.set_thread_branch(id.clone(), Some("feature".into()), cx)));
    fixture.until("the chat sees the new branch", cx, |_, cx| store.read(cx).git().and_then(|git| git.branch.as_deref()) == Some("feature"));
    assert_eq!(git(&worktree, &["branch", "--show-current"]), "feature");
    assert_eq!(git(&fixture.app, &["branch", "--show-current"]), "main");
}

#[gpui_kit::test]
fn closing_the_selected_project_row_switches_threads_then_hides_chat(cx: &mut TestAppContext) {
    let fixture = Fixture::start(cx);
    let (first, worktree, second) = fixture.two_threads(cx);
    let ix = fixture.ide.read().active().unwrap();
    let close = |id: &ThreadId, cx: &mut TestAppContext| {
        cx.update_window(fixture.window, |_, window, cx| window.hover(format!("thread-row-{ix}-{id}"), cx)).unwrap();
        fixture.click(format!("thread-close-{ix}-{id}"), cx);
    };
    close(&second, cx);
    fixture.until_both_show(&first, &worktree, cx);
    assert!(cx.update(|cx| fixture.shell.read(cx).chat.read(cx).is_visible()));
    close(&first, cx);
    fixture.until("the last thread closes without leaving the worktree", cx, |this, cx| {
        this.ide.read().chat_shown().is_none() && this.chat_thread(&this.app, cx).is_none() && this.shown_dir().as_ref() == Some(&worktree)
    });
}

#[gpui_kit::test]
fn only_the_hovered_project_thread_shows_a_close_button(cx: &mut TestAppContext) {
    let fixture = Fixture::start(cx);
    let (first, _, second) = fixture.two_threads(cx);
    let ix = fixture.ide.read().active().unwrap();
    let row = |id: &ThreadId| format!("thread-row-{ix}-{id}");
    let close = |id: &ThreadId| format!("thread-close-{ix}-{id}");
    for (hovered, other) in [(&second, &first), (&first, &second)] {
        cx.update_window(fixture.window, |_, window, cx| window.hover(row(hovered), cx)).unwrap();
        cx.update_window(fixture.window, |_, window, cx| {
            window.render_frame(cx);
            assert!(window.find(close(hovered)).visible());
            assert!(!window.find(close(other)).visible());
            let bounds = window.find(row(hovered)).bounds();
            let button = window.find(close(hovered)).bounds();
            assert!(button.left() > bounds.center().x && button.right() <= bounds.right());
            assert!(button.top() >= bounds.top() && button.bottom() <= bounds.bottom());
        }).unwrap();
    }
    fixture.click(close(&first), cx);
    fixture.until("the other thread closed", cx, |this, cx| {
        cx.update_window(this.window, |_, window, _| window.try_find(row(&first)).is_none()).unwrap()
    });
    fixture.until_both_show(&second, &fixture.app, cx);
    assert_eq!(fixture.thread(&first).active_at_ms, Some(0));
}

#[gpui_kit::test]
fn hovering_a_thread_shows_its_own_branch_and_changes(cx: &mut TestAppContext) {
    let fixture = Fixture::start(cx);
    let (first, worktree, second) = fixture.two_threads(cx);
    git(&worktree, &["switch", "-c", "hover-test"]);
    std::fs::write(worktree.join("sample.txt"), "changed").unwrap();
    let ix = fixture.ide.read().active().unwrap();
    let row = format!("thread-row-{ix}-{first}");
    assert!(fixture.shows(row.clone(), cx));
    cx.update_window(fixture.window, |_, window, cx| window.hover(row, cx)).unwrap();
    cx.run_until_parked();
    cx.executor().advance_clock(Duration::from_secs(1));
    fixture.until("the background thread's checkout in the tooltip", cx, |this, cx| {
        cx.update_window(this.window, |_, window, _| {
            window.try_find("thread-tooltip-git").is_some_and(|git| git.label() == Some("hover-test · 1 file changed"))
        }).unwrap()
    });
    fixture.until_both_show(&second, &fixture.app, cx);
}
