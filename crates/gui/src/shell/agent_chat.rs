//! A chat with coding agents in one folder of one machine, as the Lead panel and the
//! Chat panel show it: agent-chat's view (taken from Agentloft), which starts where it
//! was left last time (its list of threads, or a thread), and its store, the client of
//! agent-chat's host on that machine. A project's chat has its project show the
//! workspace of the thread it shows ([`ShownThread`]).

use std::path::Path;
use std::rc::Rc;

use agent_chat_ui::chat::{ChatView, Reveal, TitleSwitch};
use agent_chat_ui::project_threads::NewThreads;
use agent_chat_ui::panel::agent::AgentView;
use agent_chat_ui::store::{AppStore, Open, ProjectGit, StoreEvent};
use agent_chat_ui::windows;
use code_code_chat::link::Opener;
use code_code_chat::runtime;
use code_code_chat::threads::DEFAULT_AGENT;
use code_code_core::Ide;
use code_code_core::runtime::Model;
use code_code_core::state::{ChatProject, SharedState};
use code_code_touch_kit::{WithRemSize, with_rem_size};
use gpui_kit::*;
use loft_protocol::{HarnessId, ThreadId, TurnId};

use super::Shell;
use super::chat_active::ChatActiveThreads;
use super::chat_choice::ChatAgentChoices;
use super::chat_folders::ChatFolders;
use super::thread_selection::ShownThread;
use crate::theme;

/// Whose chat a chat is.
pub(super) enum ChatOf {
    /// The Lead's of a machine: this one for `None`.
    Lead(Option<String>),
    Project(ChatProject),
}

impl ChatOf {
    /// The machine the chat's agents work on; `None` for this one.
    fn machine(&self) -> Option<String> {
        match self {
            ChatOf::Lead(machine) => machine.clone(),
            ChatOf::Project(project) => project.machine.clone(),
        }
    }
}

/// A chat whose agents work in a folder of a machine.
pub(super) struct AgentChat {
    view: Entity<ChatView>,
    /// The chat's client of the host, which keeps its threads.
    store: Entity<AppStore>,
    _events: Subscription,
    /// Remembers the thread shown whenever it changes.
    _shown: Subscription,
    /// Has a project's chat's project show the workspace of the thread shown, whenever
    /// that changes; `None` for the Lead's chat.
    _follow: Option<Subscription>,
    /// The thread's title and the thread switch, when the window's title bar shows them
    /// rather than the chat's header (a project's chat).
    title: Option<Entity<TitleSwitch>>,
}

impl AgentChat {
    /// The chat `of` a machine's Lead or a project, whose agents work in folder `dir`
    /// of its machine, shown in `window` on the thread it showed last as `ide`
    /// remembers it, else on its list of threads, where a new thread starts in `dir`;
    /// the files it names, those its turns changed, the turns' changes and its
    /// subagents open in the projects of that machine through `shell`. A project's chat
    /// has the project show the workspace of the thread it shows.
    pub(super) fn open<T: 'static>(opener: &Opener, shell: WeakEntity<Shell>, ide: Model<Ide>, of: ChatOf, dir: String, window: &mut Window, cx: &mut Context<T>) -> Self {
        let machine = of.machine();
        let state = ide.read().state().clone();
        let place = opener.place(machine.clone());
        let last = state.borrow().chat_thread(machine.as_deref(), &dir);
        let open = Open::List { dir: dir.clone(), harness: HarnessId(DEFAULT_AGENT.to_string()) };
        let store = cx.new(|cx| AppStore::new(runtime::handle(), place, open, cx));
        let view = cx.new(|cx| ChatView::new(store.clone(), true, window, cx));
        let folders = ChatFolders::new(shell.clone(), ide.clone(), machine.clone(), dir.clone());
        store.update(cx, |store, _| store.set_other_folders(Rc::new(folders)));
        let choices = ChatAgentChoices::new(ide.clone(), machine.clone(), dir.clone());
        store.update(cx, |store, _| store.set_agent_choices(Rc::new(choices)));
        let active = ChatActiveThreads::new(ide, machine.clone(), dir.clone());
        store.update(cx, |store, _| store.set_active_threads(Rc::new(active)));
        if let Some(thread) = last {
            view.update(cx, |view, cx| view.open_listed(ThreadId(thread), cx));
        }
        let shown = Self::remember_shown(&view, state, machine.clone(), dir, cx);
        let follow = match of {
            ChatOf::Lead(_) => None,
            ChatOf::Project(project) => Some(Self::follow_shown(&view, &store, project, shell.clone(), window, cx)),
        };
        windows::embed(window.window_handle(), &store, cx);
        let events = cx.subscribe_in(&store, window, move |_, store, event: &StoreEvent, window, cx| {
            Self::follow(event, store, &shell, machine.as_deref(), window, cx);
        });
        Self { view, store, _events: events, _shown: shown, _follow: follow, title: None }
    }

    /// Have `shell` show `project` with the workspace of the thread `view` shows, from
    /// `store`, each time it changes: when the view shows another thread, and when the
    /// host says the thread's workspace changed (its worktree was made). While the view
    /// shows its list, the project goes on showing the last one's. Done once the chat's
    /// update is over, since showing a project updates the panels holding it.
    fn follow_shown<T: 'static>(view: &Entity<ChatView>, store: &Entity<AppStore>, project: ChatProject, shell: WeakEntity<Shell>, window: &mut Window, cx: &mut Context<T>) -> Subscription {
        let view = view.clone();
        let mut followed: Option<ShownThread> = None;
        cx.observe_in(store, window, move |_, store, window, cx| {
            let Some(id) = view.read(cx).shown_thread(cx) else {
                return;
            };
            let shown = ShownThread::of(store.read(cx).workspace.threads.iter().find(|thread| thread.id == id));
            if followed.as_ref() == Some(&shown) {
                return;
            }
            followed = Some(shown.clone());
            let notice = shown.notice(&store);
            let (shell, project) = (shell.clone(), project.clone());
            window.defer(cx, move |_, cx| {
                let _ = shell.update(cx, |shell, cx| shell.follow_chat_thread(&project, shown, notice, cx));
            });
        })
    }

    /// The user's new threads are made as `new` says from now on.
    pub(super) fn set_new_threads(&self, new: Option<NewThreads>, cx: &mut App) {
        self.store.update(cx, |store, _| store.set_new_threads(new));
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
            StoreEvent::ShowChanges { thread_id } => {
                let Some(cwd) = store.read(cx).thread_cwd(thread_id, cx) else {
                    return;
                };
                window.defer(cx, move |window, cx| {
                    let _ = shell.update(cx, |shell, cx| shell.show_chat_changes(machine.as_deref(), Path::new(&cwd), None, window, cx));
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
        let mut remembered = view.read(cx).shown_thread(cx);
        cx.observe(view, move |_, view, cx| {
            let shown = view.read(cx).shown_thread(cx);
            if shown != remembered {
                state.borrow_mut().set_chat_thread(machine.as_deref(), &dir, shown.as_ref().map(|thread| thread.0.clone()));
                remembered = shown;
            }
        })
    }

    /// The chat as the panels show it, at the chats' size.
    pub(super) fn element(&self) -> WithRemSize {
        with_rem_size(theme::CHAT_REM_SIZE, self.view.clone())
    }

    /// Show the thread's title and the thread switch in the window's title bar from now
    /// on, not in the chat's header, saying `owner` while no thread is selected; `reveal`
    /// shows the chat before a new thread or the list shows.
    pub(super) fn move_switch_to_title_bar(&mut self, owner: String, reveal: Reveal, cx: &mut App) {
        let view = self.view.clone();
        self.title = Some(cx.new(|cx| TitleSwitch::new(view, owner, reveal, cx)));
    }

    /// The thread's title and the thread switch as the title bar shows them, at the
    /// chats' size; `None` while the chat's header shows them.
    pub(super) fn title_switch(&self) -> Option<WithRemSize> {
        self.title.clone().map(|title| with_rem_size(theme::CHAT_REM_SIZE, title))
    }

    /// Start a new thread and show it.
    pub(super) fn start_new_thread(&self, cx: &mut App) {
        self.view.update(cx, |view, cx| view.start_new(cx));
    }

    /// Show the list of threads.
    pub(super) fn show_threads(&self, cx: &mut App) {
        self.view.update(cx, |view, cx| view.show_threads(cx));
    }

    /// The project of the chat's folder is on the branch and has changed the files
    /// `git` tells (`None` outside git): its Artifacts menu lists them.
    pub(super) fn set_git(&self, git: Option<ProjectGit>, cx: &mut App) {
        self.store.update(cx, |store, cx| store.set_git(git, cx));
    }

    /// Put what `end` makes at the end of the chat's top row, beside the thread's title.
    pub(super) fn set_header_end(&self, cx: &mut App, end: impl Fn(&mut App) -> AnyElement + 'static) {
        self.view.update(cx, |view, _| view.set_header_end(end));
    }

    /// Open the thread `thread` of its folder, leaving the list.
    pub(super) fn open_thread(&self, thread: String, cx: &mut App) {
        self.view.update(cx, |view, cx| view.open_listed(ThreadId(thread), cx));
    }
}
