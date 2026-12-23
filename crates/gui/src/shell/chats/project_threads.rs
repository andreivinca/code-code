//! The threads of the chats of every project listed, wherever the window shows them: the
//! title bar's switch, the palette that switches between them (Ctrl+Tab) and the rows of
//! the Projects panel, even while that panel is hidden or filtered.

use std::cmp::Reverse;
use std::collections::{HashMap, HashSet};
use std::path::Path;

use agent_chat_ui::active::{ActiveDot, ActiveThreads as _, DotState, ThreadSet};
use agent_chat_ui::chat::SwitchRow;
use agent_chat_ui::project_threads::ChatScope;
use agent_chat_ui::store::AppStore;
use code_code_chat::link::Opener;
use code_code_core::Ide;
use code_code_core::ide::{ProjectEntry, ProjectRef};
use code_code_core::paths::{same_path, same_remote_folder};
use code_code_core::plugin::remote::Connection;
use code_code_core::runtime::Model;
use gpui_kit::*;
use loft_protocol::{Project, ThreadId};

use super::agent_watch::AgentWatch;
use super::kept::KeptChat;
use crate::shell::{ChatPanel, Shell};

/// The threads of the projects' chats, as the hosts of their machines report them.
pub struct ProjectThreads {
    shell: WeakEntity<Shell>,
    ide: Model<Ide>,
    /// The chats opened in this window, through which their own threads are changed.
    chats: Entity<ChatPanel>,
    agents: AgentWatch,
}

impl ProjectThreads {
    pub(in crate::shell) fn new(shell: WeakEntity<Shell>, ide: Model<Ide>, chats: Entity<ChatPanel>, opener: Opener) -> Self {
        Self { shell, ide, chats, agents: AgentWatch::new(opener) }
    }

    /// Watch for agents at work on each machine with projects listed, and on no others.
    /// Only machines connected already: hearing of their agents connects to none.
    pub(in crate::shell) fn watch_machines(&mut self, cx: &mut Context<Self>) {
        let mut folders = HashMap::new();
        {
            let ide = self.ide.read();
            let is_online = |name: &str| ide.machine(name).is_some_and(|machine| machine.connection() == Connection::Online);
            for project in ide.projects() {
                let machine = project.machine();
                if machine.as_deref().is_some_and(|name| !is_online(name)) {
                    continue;
                }
                folders.entry(machine).or_insert_with(|| project.dir().to_string_lossy().into_owned());
            }
        }
        self.agents.watch(folders, cx);
        cx.notify();
    }

    /// How many agents work now, on all the machines watched.
    pub fn working(&self, cx: &App) -> usize {
        self.agents.working(cx)
    }

    /// The client that hears of the threads on `machine` (`None` for this one), while it
    /// is watched.
    pub(in crate::shell) fn store(&self, machine: &Option<String>) -> Option<&Entity<AppStore>> {
        self.agents.store(machine)
    }

    /// The dots of the active threads of every project, for the title bar; `None` while no
    /// project is shown.
    pub fn switch_dots(&self, cx: &App) -> Option<Vec<DotState>> {
        self.ide.read().active()?;
        Some(self.rows(ThreadSet::Active, cx).into_iter().map(|row| row.dot.state).collect())
    }

    /// The threads of `set` of the chat of `project`. The active ones come first, followed
    /// by others at work, including those the project started in other folders. None is
    /// marked as shown: each place marks the one it shows its own way.
    pub(in crate::shell) fn of_project(&self, project: &ProjectEntry, set: ThreadSet, cx: &App) -> Vec<ActiveDot> {
        let Some(store) = self.agents.store(&project.machine()) else {
            return Vec::new();
        };
        let store = store.read(cx);
        let kept = KeptChat::of_project(self.ide.clone(), project);
        let scope = ChatScope::Project { project_path: project.path().to_string_lossy().into_owned(), kind: project.kind().to_string() };
        let in_folder = |listed: &Project| match project.is_remote() {
            true => same_remote_folder(&listed.root_path, project.dir()),
            false => same_path(Path::new(&listed.root_path), project.dir()),
        };
        match set {
            ThreadSet::Active => {
                let shown = self.shown_thread(&project.reference(), cx);
                store.dots_of(&scope, in_folder, &store.live_active_threads(kept.list(), shown.as_ref()), &kept.elsewhere(), None)
            }
            ThreadSet::History => store.history_of(&scope, in_folder, &kept.elsewhere()),
        }
    }

    /// The thread the chat of `project` shows, when it opened in this window.
    fn shown_thread(&self, project: &ProjectRef, cx: &App) -> Option<ThreadId> {
        self.chats.read(cx).chats.get(project).and_then(|chat| chat.shown_thread(cx))
    }

    /// The threads of `set` of every project, for a switch between them: of the active
    /// ones, the one shown first, then the ones touched last.
    pub fn rows(&self, set: ThreadSet, cx: &App) -> Vec<SwitchRow<ProjectRef>> {
        let ide = self.ide.read();
        let mut rows = Vec::new();
        let mut seen = HashSet::new();
        for (ix, project) in ide.projects().iter().enumerate() {
            let owner = project.reference();
            let shown = (set == ThreadSet::Active && ide.active() == Some(ix)).then(|| self.shown_thread(&owner, cx)).flatten();
            let name = match &owner.machine {
                Some(machine) => format!("{} · {machine}", project.name()),
                None => project.name().to_owned(),
            };
            for mut dot in self.of_project(project, set, cx) {
                // Older threads in a shared directory may belong to two projects.
                if !seen.insert((owner.machine.clone(), dot.id.clone())) {
                    continue;
                }
                if shown.as_ref() == Some(&dot.id) {
                    dot.state.shown = true;
                }
                let key = match &owner.machine {
                    Some(machine) => format!("{machine}/{}", dot.id),
                    None => dot.id.0.clone(),
                };
                rows.push(SwitchRow { owner: owner.clone(), project: Some(name.clone()), key, dot });
            }
        }
        // Returning to a project can reuse its selection without updating its timestamp.
        if set == ThreadSet::Active {
            rows.sort_by_key(|row| (!row.dot.state.shown, Reverse(row.dot.touched_at_ms)));
        }
        rows
    }

    /// Show the thread `id` of the chat of `owner`, with its project.
    pub fn select(&mut self, owner: &ProjectRef, id: ThreadId, cx: &mut Context<Self>) {
        let (ix, active) = {
            let ide = self.ide.read();
            let Ok(ix) = ide.index_of(owner) else {
                return;
            };
            (ix, ide.active())
        };
        let shown = self.chats.read(cx).chats.get(owner).filter(|_| active == Some(ix)).map(|chat| chat.view.clone());
        if let Some(view) = shown {
            view.update(cx, |view, cx| view.open_listed(id, cx));
            return;
        }
        let switched = self.ide.update(|ide| ide.switch_chat_thread(ix, id.0));
        if let Err(error) = switched {
            let _ = self.shell.update(cx, |shell, cx| shell.show_error("Could not show the thread", &format!("{error:#}"), cx));
        }
    }

    /// Show the first active thread of all the projects besides `closed` of `owner`, which its
    /// host may still list as active; hide the Chat panel when there is none.
    pub(super) fn show_after(&mut self, owner: &ProjectRef, closed: &ThreadId, cx: &mut Context<Self>) {
        let next = self.rows(ThreadSet::Active, cx).into_iter().find(|row| row.owner.machine != owner.machine || row.dot.id != *closed);
        match next {
            Some(next) => self.select(&next.owner, next.dot.id, cx),
            None => {
                let _ = self.shell.update(cx, |shell, cx| shell.show_chat(None, cx));
            }
        }
    }

    /// Close the thread `id` of the chat of `owner`: it is active no longer.
    pub fn close(&mut self, owner: &ProjectRef, id: &ThreadId, cx: &mut Context<Self>) {
        let panel = self.chats.read(cx);
        if let Some(chat) = panel.chats.get(owner) {
            if panel.shows_thread(owner, id, cx) {
                let view = chat.view.clone();
                view.update(cx, |view, cx| view.close_active(id, cx));
            } else {
                // Closing in a background project must not open another thread there.
                let store = chat.store.clone();
                store.update(cx, |store, cx| store.close_active(id, cx));
            }
        } else if let Some(store) = self.agents.store(&owner.machine) {
            // A watched project need not have an open chat in this window.
            let kept = {
                let ide = self.ide.read();
                let Ok(ix) = ide.index_of(owner) else {
                    return;
                };
                KeptChat::of_project(self.ide.clone(), &ide.projects()[ix])
            };
            kept.set(kept.list().into_iter().filter(|thread| &thread.id != id).collect());
            store.update(cx, |store, cx| store.close_active(id, cx));
        }
        cx.notify();
    }

    /// Close every active thread neither shown nor at work.
    pub fn close_idle(&mut self, cx: &mut Context<Self>) {
        for row in self.rows(ThreadSet::Active, cx) {
            if row.dot.state.can_close_as_idle() {
                self.close(&row.owner, &row.dot.id, cx);
            }
        }
    }

    /// Start a new thread in the chat shown last, else in that of the project shown.
    pub fn create(&mut self, cx: &mut Context<Self>) {
        let project = {
            let ide = self.ide.read();
            let last = self.chats.read(cx).last_project.as_ref().and_then(|owner| ide.index_of(owner).ok());
            let Some(ix) = last.or_else(|| ide.active()) else {
                return;
            };
            ide.projects()[ix].reference()
        };
        let _ = self.shell.update(cx, |shell, cx| shell.new_chat_thread(&project, cx));
    }
}
