//! A chat with coding agents in one folder of one machine, as the Lead panel and the
//! Chat panel show it: agent-chat's view (taken from Agentloft), which starts where it
//! was left last time (its list of threads, or a thread), and its store, the client of
//! agent-chat's host on that machine.

use std::path::Path;
use std::rc::Rc;

use agent_chat_ui::chat::ChatView;
use agent_chat_ui::panel::agent::AgentView;
use agent_chat_ui::store::{AppStore, Open, StoreEvent};
use agent_chat_ui::windows;
use code_code_chat::link::Opener;
use code_code_chat::runtime;
use code_code_chat::threads::DEFAULT_AGENT;
use code_code_core::Ide;
use code_code_core::runtime::Model;
use code_code_core::state::SharedState;
use gpui_kit::*;
use loft_protocol::{HarnessId, ThreadId, TurnId};

use super::Shell;
use super::chat_folders::ChatFolders;
use super::chat_terminal::ChatTerminalThreads;
use crate::theme;
use crate::ui::rem_size::{WithRemSize, with_rem_size};

/// A chat whose agents work in a folder of a machine.
pub(super) struct AgentChat {
    view: Entity<ChatView>,
    /// What the engine remembers, the chat's terminal threads among it.
    state: SharedState,
    _events: Subscription,
    /// Remembers the thread shown whenever it changes.
    _shown: Subscription,
}

impl AgentChat {
    /// The chat of folder `dir` on `machine` (this one for `None`), shown in `window`
    /// on the thread it showed last as `ide` remembers it, else on its list of
    /// threads, where a new thread starts in `dir`; the files it names, those its turns
    /// changed, the turns' changes and its subagents open in the projects of that machine
    /// through `shell`.
    pub(super) fn open<T: 'static>(
        opener: &Opener,
        shell: WeakEntity<Shell>,
        ide: Model<Ide>,
        machine: Option<String>,
        dir: String,
        window: &mut Window,
        cx: &mut Context<T>,
    ) -> Self {
        let state = ide.read().state().clone();
        let place = opener.place(machine.clone());
        let last = state.borrow().chat_thread(machine.as_deref(), &dir);
        let open = Open::List { dir: dir.clone(), harness: HarnessId(DEFAULT_AGENT.to_string()) };
        let store = cx.new(|cx| AppStore::new(runtime::handle(), place, open, cx));
        let view = cx.new(|cx| ChatView::new(store.clone(), true, window, cx));
        let folders = ChatFolders::new(shell.clone(), ide.clone(), machine.clone(), dir.clone());
        store.update(cx, |store, _| store.set_other_folders(Rc::new(folders)));
        let terminal_threads = ChatTerminalThreads::new(shell.clone(), ide, machine.clone(), dir.clone());
        view.update(cx, |view, _| view.set_terminal_threads(Rc::new(terminal_threads)));
        if let Some(thread) = last {
            Self::open_in(&view, &state, thread, cx);
        }
        let shown = Self::remember_shown(&view, state.clone(), machine.clone(), dir, cx);
        windows::embed(window.window_handle(), &store, cx);
        let events = cx.subscribe_in(&store, window, move |_, store, event: &StoreEvent, window, cx| {
            Self::follow(event, store, &shell, machine.as_deref(), window, cx);
        });
        Self { view, state, _events: events, _shown: shown }
    }

    /// Open in `view` the thread `thread`: a terminal thread, if `state` has one of
    /// that id, else an agent's.
    fn open_in(view: &Entity<ChatView>, state: &SharedState, thread: String, cx: &mut App) {
        let is_terminal = state.borrow().terminal_thread(&thread).is_some();
        view.update(cx, |view, cx| {
            if is_terminal {
                view.open_terminal_thread(&thread, cx);
            } else {
                view.open_listed(ThreadId(thread), cx);
            }
        });
    }

    /// Do in the window what `event` of the chat's `store` asks, through `shell`: open a
    /// file, show a turn's changes, a subagent or an artifact, or run a command in a terminal, in the
    /// projects of `machine`. Done once
    /// the chat's update is over, since showing a project updates the panels holding it.
    fn follow<T: 'static>(event: &StoreEvent, store: &Entity<AppStore>, shell: &WeakEntity<Shell>, machine: Option<&str>, window: &mut Window, cx: &mut Context<T>) {
        let (shell, machine) = (shell.clone(), machine.map(str::to_string));
        match event {
            StoreEvent::OpenFile { thread_id, rel_path } | StoreEvent::OpenTurnDiff { thread_id, path: Some(rel_path), .. } => {
                let Some(cwd) = store.read(cx).thread_cwd(thread_id, cx) else {
                    return;
                };
                let path = Path::new(&cwd).join(rel_path);
                window.defer(cx, move |window, cx| {
                    let _ = shell.update(cx, |shell, cx| shell.open_chat_file(machine.as_deref(), Path::new(&cwd), path, window, cx));
                });
            }
            StoreEvent::OpenTurnDiff { thread_id, turn_id, path: None } => {
                let Some(cwd) = store.read(cx).thread_cwd(thread_id, cx) else {
                    return;
                };
                let first = Self::first_change(store, thread_id, turn_id, cx).map(|rel_path| Path::new(&cwd).join(rel_path));
                window.defer(cx, move |window, cx| {
                    let _ = shell.update(cx, |shell, cx| shell.show_chat_changes(machine.as_deref(), Path::new(&cwd), first, window, cx));
                });
            }
            StoreEvent::OpenAgent { thread_id, item_id } => {
                let Some(cwd) = store.read(cx).thread_cwd(thread_id, cx) else {
                    return;
                };
                let subagent = cx.new(|cx| AgentView::new(store.clone(), thread_id.clone(), item_id.clone(), cx));
                window.defer(cx, move |window, cx| {
                    let _ = shell.update(cx, |shell, cx| shell.open_chat_subagent(machine.as_deref(), Path::new(&cwd), subagent, window, cx));
                });
            }
            StoreEvent::OpenArtifact { thread_id, title } => {
                let (thread, title) = (thread_id.to_string(), title.clone());
                window.defer(cx, move |_, cx| {
                    let _ = shell.update(cx, |shell, cx| shell.open_chat_artifact(machine.as_deref(), &thread, &title, cx));
                });
            }
            StoreEvent::RunCommand { thread_id, title, command } => {
                let Some(cwd) = store.read(cx).thread_cwd(thread_id, cx) else {
                    return;
                };
                let (title, command) = (title.clone(), command.clone());
                window.defer(cx, move |window, cx| {
                    let _ = shell.update(cx, |shell, cx| shell.run_chat_command(machine.as_deref(), Path::new(&cwd), title, command, window, cx));
                });
            }
            _ => {}
        }
    }

    /// The first file turn `turn_id` of thread `thread_id` changed, relative to the
    /// thread's folder, as its changed-files card lists them.
    fn first_change(store: &Entity<AppStore>, thread_id: &ThreadId, turn_id: &TurnId, cx: &App) -> Option<String> {
        let thread = store.read(cx).threads.get(thread_id)?.read(cx);
        let turn = thread.model.as_ref()?.turns.iter().find(|turn| turn.id == *turn_id)?;
        Some(turn.changes.as_ref()?.first()?.path.clone())
    }

    /// Keep in `state` the thread `view` shows, the chat of folder `dir` on `machine`,
    /// each time it changes; saved with the next state write.
    fn remember_shown<T: 'static>(view: &Entity<ChatView>, state: SharedState, machine: Option<String>, dir: String, cx: &mut Context<T>) -> Subscription {
        let mut remembered = Self::shown(view, cx);
        cx.observe(view, move |_, view, cx| {
            let shown = Self::shown(&view, cx);
            if shown != remembered {
                state.borrow_mut().set_chat_thread(machine.as_deref(), &dir, shown.clone());
                remembered = shown;
            }
        })
    }

    /// The id of the thread `view` shows, an agent's or a terminal thread; `None`
    /// while it shows its list of threads.
    fn shown(view: &Entity<ChatView>, cx: &App) -> Option<String> {
        let view = view.read(cx);
        view.shown_thread(cx).map(|thread| thread.0).or_else(|| view.shown_terminal_thread())
    }

    /// The chat as the panels show it, at the chats' size.
    pub(super) fn element(&self) -> WithRemSize {
        with_rem_size(theme::CHAT_REM_SIZE, self.view.clone())
    }

    /// Put what `end` makes at the end of the chat's top row, beside the thread's title.
    pub(super) fn set_header_end(&self, cx: &mut App, end: impl Fn(&mut App) -> AnyElement + 'static) {
        self.view.update(cx, |view, _| view.set_header_end(end));
    }

    /// Open the thread `thread` of its folder, leaving the list.
    pub(super) fn open_thread(&self, thread: String, cx: &mut App) {
        Self::open_in(&self.view, &self.state, thread, cx);
    }
}
