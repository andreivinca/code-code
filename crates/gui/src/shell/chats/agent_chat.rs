//! A chat with coding agents in one folder of one machine, as the Lead panel and the
//! Chat panel show it: agent-chat's view (taken from Agentloft), which starts where it
//! was left last time (its last selected thread), and its store, the client of
//! agent-chat's host on that machine. A project's chat has its project show the
//! workspace of the thread it shows ([`ShownThread`]).

use std::path::Path;
use std::rc::Rc;

use agent_chat_ui::chat::ChatView;
use agent_chat_ui::project_threads::{ChatScope, CreationState};
use agent_chat_ui::renaming::ThreadRename;
use agent_chat_ui::store::{AppStore, ChatDefaults, ProjectGit, StoreEvent};
use agent_chat_ui::windows;
use code_code_chat::bindings::{self, Proposal};
use code_code_chat::kept::KeptChat;
use code_code_chat::link::Opener;
use code_code_chat::runtime;
use code_code_chat::shown::ShownThread;
use code_code_chat::threads::DEFAULT_AGENT;
use code_code_core::Ide;
use code_code_core::ide::ProjectRef;
use code_code_core::kept_chats::ChatOwner;
use code_code_core::runtime::Model;
use code_code_touch_kit::{WithRemSize, with_rem_size};
use gpui_kit::*;
use loft_protocol::{HarnessId, ThreadId};

use super::actions::{ChatAction, ChatTarget};
use super::branches::ChatBranches;
use super::closing::ChatCloser;
use super::folders::ChatFolders;
use super::project_picker;
use super::selection::shown_thread;
use crate::shell::Shell;
use crate::theme;

/// Whose chat a chat is.
pub(super) enum ChatOf {
    /// The Lead's of a machine: this one for `None`.
    Lead(Option<String>),
    /// A project's, of `kind`.
    Project { project: ProjectRef, kind: String },
}

impl ChatOf {
    /// The machine the chat's agents work on; `None` for this one.
    fn machine(&self) -> Option<String> {
        match self {
            ChatOf::Lead(machine) => machine.clone(),
            ChatOf::Project { project, .. } => project.machine.clone(),
        }
    }

    /// Whose chat of its folder it is, as the engine keeps it.
    fn owner(&self) -> ChatOwner {
        match self {
            ChatOf::Lead(_) => ChatOwner::Lead,
            ChatOf::Project { project, .. } => ChatOwner::Project(project.path.clone()),
        }
    }

    /// Whose threads the chat lists and makes.
    fn scope(&self) -> ChatScope {
        match self {
            ChatOf::Lead(_) => ChatScope::Lead,
            ChatOf::Project { project, kind } => ChatScope::Project { project_path: project.path.to_string_lossy().into_owned(), kind: kind.clone() },
        }
    }
}

/// A chat whose agents work in a folder of a machine.
pub(in crate::shell) struct AgentChat {
    pub(in crate::shell) view: Entity<ChatView>,
    /// The chat's client of the host, which keeps its threads.
    pub(in crate::shell) store: Entity<AppStore>,
    /// Dropping or refreshing this chat cancels the previous proposal.
    proposal: Option<Task<()>>,
    _events: Subscription,
    /// Remembers the thread shown whenever it changes.
    _shown: Subscription,
}

impl AgentChat {
    /// The chat `of` a machine's Lead or a project, whose agents work in folder `dir`
    /// of its machine, shown in `window` on the thread it showed last as `ide`
    /// remembers it, else ready to start a new thread in `dir`;
    /// the files it names, those its turns changed, the turns' changes and its
    /// subagents open in the projects of that machine through `shell`. A project's chat
    /// has the project show the workspace of the thread it shows.
    pub(super) fn open<T: 'static>(opener: &Opener, shell: WeakEntity<Shell>, ide: Model<Ide>, of: ChatOf, dir: String, window: &mut Window, cx: &mut Context<T>) -> Self {
        let machine = of.machine();
        let project = match &of {
            ChatOf::Lead(_) => None,
            ChatOf::Project { project, .. } => Some(project.clone()),
        };
        let place = opener.place(machine.clone());
        let kept = KeptChat::new(ide.clone(), machine.clone(), dir.clone(), of.owner());
        let defaults = ChatDefaults { dir, harness: HarnessId(DEFAULT_AGENT.to_string()) };
        let store = cx.new(|cx| AppStore::new(runtime::handle(), place, defaults, of.scope(), cx));
        let view = cx.new(|cx| {
            let mut view = ChatView::new(store.clone(), window, cx);
            if let Some(project) = project.clone() {
                let shell = shell.clone();
                view.move_switch_to_title_bar();
                view.set_project_picker(move |id, cx| project_picker::picker(&shell, &project, id, cx));
            }
            view
        });
        store.update(cx, |store, _| {
            store.set_other_folders(Rc::new(ChatFolders { shell: shell.clone(), chat: kept.clone() }));
            store.set_agent_choices(Rc::new(kept.clone()));
            store.set_active_threads(Rc::new(kept.clone()));
            store.set_thread_closer(Rc::new(ChatCloser::new(kept.clone())));
            if let Some(project) = &project {
                store.coordinate_selection();
                store.set_thread_branches(Rc::new(ChatBranches::new(ide, project.clone())));
            }
        });
        if let Some(thread) = kept.thread() {
            view.update(cx, |view, cx| view.open_listed(thread, cx));
        }
        let shown = Self::remember_shown(&view, kept, cx);
        windows::embed(window.window_handle(), &store, cx);
        let events = cx.subscribe_in(&store, window, move |_, store, event: &StoreEvent, window, cx| {
            Self::follow(event, store, &shell, machine.as_deref(), project.as_ref(), window, cx);
        });
        Self { view, store, proposal: None, _events: events, _shown: shown }
    }

    /// A reveal from the engine is already resolved. It must not issue another request.
    pub(super) fn reveal_presented(&self, thread: String, cx: &mut App) {
        self.view.update(cx, |view, cx| view.reveal_presented(ThreadId(thread), cx));
    }

    /// Explicit parent navigation leaves a child conversation, including a pending one.
    pub(super) fn leave_own_workspace(&self, cx: &mut App) {
        let store = self.store.read(cx);
        let Some(id) = store.requested_thread() else {
            self.store.update(cx, |store, cx| store.clear_selection(cx));
            return;
        };
        match shown_thread(store, id) {
            ShownThread::Original => return,
            ShownThread::Bound(binding) if binding.shares_original() && store.selected.as_ref() == Some(id) => return,
            _ => {}
        }
        self.store.update(cx, |store, cx| store.clear_selection(cx));
    }

    /// The thread the chat shows; `None` when none is selected.
    pub(in crate::shell) fn shown_thread(&self, cx: &App) -> Option<ThreadId> {
        self.view.read(cx).shown_thread(cx)
    }

    /// Have the chat of this project make the user's new threads in the workspace its
    /// plugin proposes, read again each time its chat shows (a branch checked out since
    /// lets them move to a worktree); a remote project's plugin is asked on its machine.
    /// A new thread asked for meanwhile waits for it.
    pub(super) fn propose_new_threads(&mut self, ide: &Model<Ide>, index: usize, cx: &mut App) {
        self.store.update(cx, |store, cx| store.set_creation(CreationState::Loading, cx));
        let store = self.store.downgrade();
        let proposing = bindings::person_thread(ide, index);
        self.proposal = Some(cx.spawn(async move |cx| {
            let proposed = match proposing {
                Ok(proposing) => proposing.await,
                Err(error) => Err(error),
            };
            let new = match proposed {
                Ok(Proposal::Made(made)) => CreationState::Ready { binding: made.binding, pinned: made.pinned },
                Ok(Proposal::Asks(_)) => CreationState::Asks,
                Err(error) => CreationState::Refused(format!("{error:#}")),
            };
            let _ = store.update(cx, |store, cx| store.set_creation(new, cx));
        }));
    }

    /// Do in the window what `event` of the chat's `store` asks, through `shell`: for the
    /// chat of `project`, in the workspace the thread asking works in, as the store keeps
    /// it when asked; for a Lead's, in the projects of `machine`. Done once the chat's
    /// update is over, since showing a project updates the panels holding it.
    fn follow<T: 'static>(event: &StoreEvent, store: &Entity<AppStore>, shell: &WeakEntity<Shell>, machine: Option<&str>, project: Option<&ProjectRef>, window: &mut Window, cx: &mut Context<T>) {
        let (shell, machine, project) = (shell.clone(), machine.map(str::to_string), project.cloned());
        match (event, project) {
            (StoreEvent::ActiveThreadClosed { thread_id }, Some(project)) => {
                let _ = shell.update(cx, |shell, cx| shell.after_thread_closed(&project, thread_id, store, cx));
            }
            (StoreEvent::ThreadStaysOpen { thread_id }, Some(project)) => {
                let thread = thread_id.clone();
                cx.defer(move |cx| {
                    let _ = shell.update(cx, |shell, cx| shell.threads.update(cx, |threads, cx| threads.show_again(&project, &thread, cx)));
                });
            }
            (StoreEvent::SelectWorkspace { thread_id }, Some(project)) => {
                let (thread, store) = (thread_id.clone(), store.downgrade());
                window.defer(cx, move |window, cx| {
                    let _ = shell.update(cx, |shell, cx| shell.select_chat_thread(project, thread, store, window, cx));
                });
            }
            (StoreEvent::ConfigureThread { request }, Some(project)) => {
                let (store, request) = (store.downgrade(), request.clone());
                window.defer(cx, move |window, cx| {
                    let _ = shell.update(cx, |shell, cx| shell.configure_chat_thread(project, store, request, window, cx));
                });
            }
            (StoreEvent::RenameThread { thread_id }, _) => {
                let rename = ThreadRename::new(store.clone(), thread_id.clone());
                window.defer(cx, move |window, cx| {
                    let _ = shell.update(cx, |shell, cx| shell.ask_to_rename(rename, window, cx));
                });
            }
            (StoreEvent::OpenArtifact { thread_id, title }, _) => {
                let (thread, title) = (thread_id.to_string(), title.clone());
                window.defer(cx, move |_, cx| {
                    let _ = shell.update(cx, |shell, cx| shell.open_chat_artifact(machine.as_deref(), &thread, &title, cx));
                });
            }
            (StoreEvent::OpenThread { thread_id, project_path }, _) => {
                let (thread, project) = (thread_id.to_string(), ProjectRef { path: project_path.into(), machine });
                window.defer(cx, move |_, cx| {
                    let _ = shell.update(cx, |shell, cx| shell.show_chat_thread(&project, thread, cx));
                });
            }
            (event, project) => {
                let Some((thread, action)) = ChatAction::asked(event, store, cx) else {
                    return;
                };
                if let Some(project) = project {
                    let target = ChatTarget::of(project, &thread, store, cx);
                    window.defer(cx, move |window, cx| {
                        let _ = shell.update(cx, |shell, cx| shell.chat_action(target, action, window, cx));
                    });
                } else if let Some(cwd) = store.read(cx).thread_cwd(&thread, cx) {
                    window.defer(cx, move |window, cx| {
                        let _ = shell.update(cx, |shell, cx| shell.lead_action(machine.as_deref(), Path::new(&cwd), action, window, cx));
                    });
                }
            }
        }
    }

    /// Keep the thread `view` shows as the last one of `kept`, its chat, each time it
    /// changes.
    fn remember_shown<T: 'static>(view: &Entity<ChatView>, kept: KeptChat, cx: &mut Context<T>) -> Subscription {
        let mut remembered = view.read(cx).shown_thread(cx);
        cx.observe(view, move |_, view, cx| {
            let shown = view.read(cx).shown_thread(cx);
            if shown != remembered {
                kept.set_thread(shown.as_ref());
                remembered = shown;
            }
        })
    }

    /// The chat as the panels show it, at the chats' size.
    pub(super) fn element(&self) -> WithRemSize {
        with_rem_size(theme::CHAT_REM_SIZE, self.view.clone())
    }

    /// Give the keyboard to the message being written.
    pub(super) fn focus_message(&self, window: &mut Window, cx: &mut App) {
        self.view.update(cx, |view, cx| view.focus_composer(window, cx));
    }

    /// Start a new thread and show it.
    pub(super) fn start_new_thread(&self, cx: &mut App) {
        self.view.update(cx, |view, cx| view.start_new(cx));
    }

    /// The project of the chat's folder is on the branch and has changed the files
    /// `git` tells (`None` outside git): its Artifacts menu lists them.
    pub(super) fn set_git(&self, git: Option<ProjectGit>, cx: &mut App) {
        self.store.update(cx, |store, cx| store.set_git(git, cx));
    }

    /// Open the thread `thread` of its folder, leaving the list.
    pub(super) fn open_thread(&self, thread: String, cx: &mut App) {
        self.view.update(cx, |view, cx| view.open_listed(ThreadId(thread), cx));
    }
}
