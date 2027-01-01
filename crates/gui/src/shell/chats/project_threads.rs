//! The threads of the chats of every project listed, and of the Leads of their machines,
//! wherever the window shows them: the title bar's switch, the palette that switches
//! between them (Ctrl+Tab) and, a project's, the rows of the Projects panel, even while
//! that panel is hidden or filtered.

use std::cmp::Reverse;
use std::collections::{HashMap, HashSet};
use std::path::Path;
use std::rc::Rc;

use agent_chat_ui::active::{ActiveDot, ActiveThreads as _, DotState, ThreadSet};
use agent_chat_ui::chat::{ChatView, SwitchRow};
use agent_chat_ui::closing::{ThreadClose, close_idle, closing_as_idle};
use agent_chat_ui::project_threads::ChatScope;
use agent_chat_ui::renaming::ThreadRename;
use agent_chat_ui::store::AppStore;
use code_code_chat::kept::KeptChat;
use code_code_chat::link::Opener;
use code_code_core::Ide;
use code_code_core::ide::{ProjectEntry, ProjectRef};
use code_code_core::kept_chats::ChatOwner;
use code_code_core::plugin::remote::Connection;
use code_code_core::runtime::Model;
use code_code_core::state::RightPanelTab;
use gpui_kit::*;
use loft_protocol::{Project, ThreadId};

use super::agent_watch::AgentWatch;
use super::closing::ChatCloser;
use crate::shell::{ChatPanel, LeadPanel, Shell};

/// Whose chat lists a thread.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ThreadOwner {
    Project(ProjectRef),
    /// The Lead of a machine: this one for `None`.
    Lead(Option<String>),
}

impl ThreadOwner {
    /// The machine the thread's agent works on; `None` for this one.
    fn machine(&self) -> &Option<String> {
        match self {
            ThreadOwner::Project(project) => &project.machine,
            ThreadOwner::Lead(machine) => machine,
        }
    }
}

/// The project shown and the thread it shows, as the user left them for a Lead's thread.
#[derive(PartialEq, Eq)]
struct LeftProject {
    project: Option<ProjectRef>,
    thread: Option<String>,
}

/// What the window shows in place of the thread `closing` of the chat of `project`, which it
/// showed, while that one closes.
struct StandIn {
    project: ProjectRef,
    closing: ThreadId,
    /// `None` when no chat shows.
    shown: Option<(ThreadOwner, ThreadId)>,
}

/// The threads of the projects' and the Leads' chats, as the hosts of their machines
/// report them.
pub struct ProjectThreads {
    shell: WeakEntity<Shell>,
    ide: Model<Ide>,
    /// The chats opened in this window, through which their own threads are changed.
    chats: Entity<ChatPanel>,
    leads: Entity<LeadPanel>,
    agents: AgentWatch,
    /// What the project shown was when the user chose a Lead's thread, the one used last
    /// until they show another project or thread.
    left: Option<LeftProject>,
    stand_in: Option<StandIn>,
}

impl ProjectThreads {
    pub(in crate::shell) fn new(shell: WeakEntity<Shell>, ide: Model<Ide>, chats: Entity<ChatPanel>, leads: Entity<LeadPanel>, opener: Opener) -> Self {
        Self { shell, ide, chats, leads, agents: AgentWatch::new(opener), left: None, stand_in: None }
    }

    /// Watch for agents at work on this machine and on each one added, for its projects'
    /// chats and its Lead's.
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
            for machine in Self::lead_machines(&ide) {
                if let (false, Ok(home)) = (folders.contains_key(&machine), ide.lead_dir(machine.as_deref())) {
                    folders.insert(machine, home.to_string_lossy().into_owned());
                }
            }
        }
        self.agents.watch(folders, cx);
        cx.notify();
    }

    /// The machines whose Leads can be reached: this one, and those added while connected.
    fn lead_machines(ide: &Ide) -> Vec<Option<String>> {
        let online = ide.machines().iter().filter(|entry| entry.machine().connection() == Connection::Online).map(|entry| Some(entry.name()));
        std::iter::once(None).chain(online).collect()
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

    /// The dots of the active threads of every project and Lead, for the title bar; `None`
    /// while no project is shown.
    pub fn switch_dots(&self, cx: &App) -> Option<Vec<DotState>> {
        self.ide.read().active()?;
        Some(self.rows(ThreadSet::Active, cx).into_iter().map(|row| row.dot.state).collect())
    }

    /// The threads of `set` of the chat of `project`. The active ones come first, followed
    /// by others at work, including those the project started in other folders. None is
    /// marked as shown: each place marks the one it shows its own way.
    pub(in crate::shell) fn of_project(&self, project: &ProjectEntry, set: ThreadSet, cx: &App) -> Vec<ActiveDot> {
        let kept = KeptChat::of_project(self.ide.clone(), project);
        let scope = ChatScope::Project { project_path: project.path().to_string_lossy().into_owned() };
        self.of_chat(&kept, &scope, self.shown_thread(&project.reference(), cx), set, cx)
    }

    /// The threads of `set` of the chat of the Lead of `machine`, as
    /// [`of_project`](Self::of_project) gives a project's.
    fn of_lead(&self, machine: &Option<String>, set: ThreadSet, cx: &App) -> Vec<ActiveDot> {
        let Ok(home) = self.ide.read().lead_dir(machine.as_deref()) else {
            return Vec::new();
        };
        self.of_chat(&self.kept_lead(machine, &home), &ChatScope::Lead, self.shown_by_lead(machine, cx), set, cx)
    }

    /// How the active threads of the Lead of `machine` stand, as the one that tells the most
    /// does; `None` when none has anything to tell.
    pub(in crate::shell) fn lead_state(&self, machine: &Option<String>, cx: &App) -> Option<DotState> {
        DotState::most_telling(self.of_lead(machine, ThreadSet::Active, cx).into_iter().map(|dot| dot.state))
    }

    /// The threads of `set` of the chat `kept`, which lists those of `scope` and shows
    /// `shown`.
    fn of_chat(&self, kept: &KeptChat, scope: &ChatScope, shown: Option<ThreadId>, set: ThreadSet, cx: &App) -> Vec<ActiveDot> {
        let Some(store) = self.agents.store(kept.machine()) else {
            return Vec::new();
        };
        let store = store.read(cx);
        let in_folder = |folder: &Project| kept.is_in(folder);
        match set {
            ThreadSet::Active => store.dots_of(scope, in_folder, &store.live_active_threads(kept.list(), shown.as_ref()), &kept.elsewhere(), None),
            ThreadSet::History => store.history_of(scope, in_folder, &kept.elsewhere()),
        }
    }

    /// The chat of the Lead of `machine`, in its home folder `home`, as the engine
    /// remembers it.
    fn kept_lead(&self, machine: &Option<String>, home: &Path) -> KeptChat {
        KeptChat::new(self.ide.clone(), machine.clone(), home.to_string_lossy().into_owned(), ChatOwner::Lead)
    }

    /// The thread the chat of `project` shows, when it opened in this window.
    fn shown_thread(&self, project: &ProjectRef, cx: &App) -> Option<ThreadId> {
        self.chats.read(cx).chats.get(project).and_then(|chat| chat.shown_thread(cx))
    }

    /// The thread the chat of the Lead of `machine` shows, when it opened in this window.
    fn shown_by_lead(&self, machine: &Option<String>, cx: &App) -> Option<ThreadId> {
        self.leads.read(cx).chats.get(machine).and_then(|chat| chat.shown_thread(cx))
    }

    /// The thread the user used last, and whose it is: the one the project shown shows, or
    /// the one the Lead panel shows, chosen since.
    pub fn current(&self, cx: &App) -> Option<(ThreadOwner, ThreadId)> {
        let owner = match &self.left {
            Some(left) if self.is_beside(left) => ThreadOwner::Lead(self.lead_shown()),
            _ => {
                let ide = self.ide.read();
                ThreadOwner::Project(ide.projects()[ide.active()?].reference())
            }
        };
        let thread = match &owner {
            ThreadOwner::Project(project) => self.shown_thread(project, cx),
            ThreadOwner::Lead(machine) => self.shown_by_lead(machine, cx),
        };
        thread.map(|thread| (owner, thread))
    }

    /// The machine whose Lead the Lead panel shows; `None` for this one.
    fn lead_shown(&self) -> Option<String> {
        self.ide.read().lead_machine().map(|machine| machine.name())
    }

    fn project_shown(&self) -> LeftProject {
        let ide = self.ide.read();
        LeftProject { project: ide.active().map(|ix| ide.projects()[ix].reference()), thread: ide.selected_thread().map(str::to_owned) }
    }

    /// Whether the project shown is still as `left`; one that showed no thread yet may
    /// have come to show its last one.
    fn is_beside(&self, left: &LeftProject) -> bool {
        let now = self.project_shown();
        now.project == left.project && (left.thread.is_none() || now.thread == left.thread)
    }

    /// The threads of `set` of every project and of the Leads, for a switch between them:
    /// of the active ones, the one used last first, then the ones touched last.
    pub fn rows(&self, set: ThreadSet, cx: &App) -> Vec<SwitchRow<ThreadOwner>> {
        let mut rows = Vec::new();
        let mut seen = HashSet::new();
        for (owner, name, shown, dots) in self.chats_of(set, cx) {
            for mut dot in dots {
                let machine = owner.machine();
                // Older threads in a shared directory may belong to two projects.
                if !seen.insert((machine.clone(), dot.id.clone())) {
                    continue;
                }
                dot.state.shown = set == ThreadSet::Active && shown.as_ref() == Some(&dot.id);
                let key = match machine {
                    Some(machine) => format!("{machine}/{}", dot.id),
                    None => dot.id.0.clone(),
                };
                rows.push(SwitchRow { owner: owner.clone(), project: Some(name.clone()), key, dot });
            }
        }
        // Returning to a project can reuse its selection without updating its timestamp.
        if set == ThreadSet::Active {
            let current = self.current(cx);
            let is_current = |row: &SwitchRow<ThreadOwner>| current.as_ref().is_some_and(|(owner, thread)| row.owner == *owner && row.dot.id == *thread);
            rows.sort_by_key(|row| (!is_current(row), Reverse(row.dot.touched_at_ms)));
        }
        rows
    }

    /// The chat of every project, then of the Leads: whose it is, what it is called, the
    /// thread the window shows of it, and its threads of `set`.
    fn chats_of(&self, set: ThreadSet, cx: &App) -> Vec<(ThreadOwner, String, Option<ThreadId>, Vec<ActiveDot>)> {
        let ide = self.ide.read();
        let mut chats = Vec::new();
        for (ix, project) in ide.projects().iter().enumerate() {
            let owner = project.reference();
            let shown = (ide.active() == Some(ix)).then(|| self.shown_thread(&owner, cx)).flatten();
            let name = match &owner.machine {
                Some(machine) => format!("{} · {machine}", project.name()),
                None => project.name().to_owned(),
            };
            chats.push((ThreadOwner::Project(owner), name, shown, self.of_project(project, set, cx)));
        }
        let lead_shown = self.lead_shown();
        for machine in Self::lead_machines(&ide) {
            let shown = (machine == lead_shown).then(|| self.shown_by_lead(&machine, cx)).flatten();
            let name = match &machine {
                Some(machine) => format!("Lead · {machine}"),
                None => "Lead".to_owned(),
            };
            let dots = self.of_lead(&machine, set, cx);
            chats.push((ThreadOwner::Lead(machine), name, shown, dots));
        }
        chats
    }

    /// Show the thread `id` of the chat of `owner`: with its project, or in the Lead panel.
    pub fn select(&mut self, owner: &ThreadOwner, id: ThreadId, cx: &mut Context<Self>) {
        self.left = None;
        let shown = match owner {
            ThreadOwner::Project(project) => self.select_of_project(project, id, cx),
            ThreadOwner::Lead(machine) => self.select_of_lead(machine, id, cx),
        };
        if let Err(error) = shown {
            let _ = self.shell.update(cx, |shell, cx| shell.show_error("Could not show the thread", &format!("{error:#}"), cx));
        }
        cx.notify();
    }

    /// A closed thread has only its conversation to show: the Chat panel comes with it.
    fn select_of_project(&mut self, owner: &ProjectRef, id: ThreadId, cx: &mut Context<Self>) -> anyhow::Result<()> {
        let (ix, active) = {
            let ide = self.ide.read();
            let Ok(ix) = ide.index_of(owner) else {
                return Ok(());
            };
            (ix, ide.active())
        };
        self.show_tests_of(owner, &id, cx);
        if self.agents.store(&owner.machine).is_some_and(|store| store.read(cx).is_closed(&id)) {
            return self.ide.update(|ide| ide.show_chat(Some(ix), Some(id.0)));
        }
        let shown = self.chats.read(cx).chats.get(owner).filter(|_| active == Some(ix)).map(|chat| chat.view.clone());
        if let Some(view) = shown {
            view.update(cx, |view, cx| view.open_listed(id, cx));
            return Ok(());
        }
        self.ide.update(|ide| ide.switch_chat_thread(ix, id.0))
    }

    /// Show the Tests tab beside the thread `id` of `owner` when it is for test runs.
    pub(super) fn show_tests_of(&self, owner: &ProjectRef, id: &ThreadId, cx: &App) {
        let store = self.agents.store(&owner.machine);
        let is_for_tests = store.is_some_and(|store| store.read(cx).workspace.threads.iter().any(|thread| thread.id == *id && thread.tests.is_some()));
        if is_for_tests {
            self.ide.update(|ide| ide.change_window(|window| window.show_right_panel_tab(RightPanelTab::Tests)));
        }
    }

    /// A chat the Lead panel has yet to open starts on the thread it is remembered by.
    fn select_of_lead(&mut self, machine: &Option<String>, id: ThreadId, cx: &mut Context<Self>) -> anyhow::Result<()> {
        let open = self.leads.read(cx).chats.get(machine).map(|chat| chat.view.clone());
        match open {
            Some(view) => view.update(cx, |view, cx| view.open_listed(id, cx)),
            None => {
                let home = self.ide.read().lead_dir(machine.as_deref())?;
                self.kept_lead(machine, &home).set_thread(Some(&id));
            }
        }
        self.ide.update(|ide| ide.show_lead(machine.as_deref()))?;
        self.left = Some(self.project_shown());
        Ok(())
    }

    /// Show the first active thread of all the projects besides `closed` of `owner` and those
    /// that closed with it, as its chat's `store` heard: its host may still list them as
    /// active here. Hide the Chat panel when there is none.
    pub(super) fn show_after(&mut self, owner: &ProjectRef, closed: &ThreadId, store: &Entity<AppStore>, cx: &mut Context<Self>) {
        let store = store.read(cx);
        let next = self.rows(ThreadSet::Active, cx).into_iter().find(|row| {
            matches!(row.owner, ThreadOwner::Project(_)) && (*row.owner.machine() != owner.machine || (row.dot.id != *closed && !store.is_closed(&row.dot.id)))
        });
        let shown = next.as_ref().map(|next| (next.owner.clone(), next.dot.id.clone()));
        self.stand_in = Some(StandIn { project: owner.clone(), closing: closed.clone(), shown });
        match next {
            Some(next) => self.select(&next.owner, next.dot.id, cx),
            None => {
                let _ = self.shell.update(cx, |shell, cx| shell.show_chat(None, cx));
            }
        }
    }

    /// The thread `id` of the chat of `project`, in whose place [`Self::show_after`] had
    /// another shown, stays open: show it again, unless the user went elsewhere since.
    pub(super) fn show_again(&mut self, project: &ProjectRef, id: &ThreadId, cx: &mut Context<Self>) {
        let Some(stand_in) = self.stand_in.take_if(|stand_in| stand_in.project == *project && stand_in.closing == *id) else {
            return;
        };
        let (shows_chat, active) = {
            let ide = self.ide.read();
            (ide.chat_shown().is_some(), ide.active().map(|ix| ide.projects()[ix].reference()))
        };
        let is_still_shown = match &stand_in.shown {
            // The chat of the other project may still be opening.
            Some((owner, thread)) => active.clone().map(ThreadOwner::Project).as_ref() == Some(owner)
                && active.and_then(|project| self.shown_thread(&project, cx)).is_none_or(|shown| shown == *thread),
            None => !shows_chat && active.as_ref() == Some(project),
        };
        if !is_still_shown {
            return;
        }
        let shown = self.ide.update(|ide| ide.index_of(project).and_then(|ix| ide.show_chat(Some(ix), Some(id.0.clone()))));
        if let Err(error) = shown {
            let _ = self.shell.update(cx, |shell, cx| shell.show_error("Could not show the thread", &format!("{error:#}"), cx));
        }
        cx.notify();
    }

    /// Close the thread `id` of the chat of `owner` with everything it started, asking in
    /// `window` first when something of it still runs.
    pub fn close(&mut self, owner: &ThreadOwner, id: &ThreadId, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(view) = self.view_showing(owner, id, cx) {
            view.update(cx, |view, cx| view.close_active(id, window, cx));
        } else if let Some(close) = self.closing(owner, id, cx) {
            close.ask(window, cx);
        }
        cx.notify();
    }

    /// The chat of `owner`, when closing its thread `id` has it show another. Closing in a
    /// background project must not open another thread there.
    fn view_showing(&self, owner: &ThreadOwner, id: &ThreadId, cx: &App) -> Option<Entity<ChatView>> {
        let chats = self.chats.read(cx);
        match owner {
            ThreadOwner::Project(project) => chats.chats.get(project).filter(|_| chats.shows_thread(project, id, cx)).map(|chat| chat.view.clone()),
            ThreadOwner::Lead(machine) => self.leads.read(cx).chats.get(machine).map(|chat| chat.view.clone()),
        }
    }

    /// Closing the thread `id` of the chat of `owner`, which need not be open in this
    /// window: its host is watched.
    fn closing(&self, owner: &ThreadOwner, id: &ThreadId, cx: &App) -> Option<ThreadClose> {
        let open = match owner {
            ThreadOwner::Project(project) => self.chats.read(cx).chats.get(project),
            ThreadOwner::Lead(machine) => self.leads.read(cx).chats.get(machine),
        };
        if let Some(chat) = open {
            return Some(ThreadClose::of_chat(chat.store.clone(), id.clone(), cx));
        }
        let kept = match owner {
            ThreadOwner::Project(project) => {
                let ide = self.ide.read();
                KeptChat::of_project(self.ide.clone(), &ide.projects()[ide.index_of(project).ok()?])
            }
            ThreadOwner::Lead(machine) => {
                let home = self.ide.read().lead_dir(machine.as_deref()).ok()?;
                self.kept_lead(machine, &home)
            }
        };
        let store = self.agents.store(kept.machine())?.clone();
        Some(ThreadClose::new(store, Rc::new(ChatCloser::new(kept)), id.clone()))
    }

    /// Close every active thread neither shown nor at work, but those something of which
    /// still runs.
    pub fn close_idle(&mut self, cx: &mut Context<Self>) {
        let idle = closing_as_idle(self.rows(ThreadSet::Active, cx), |row| (&row.dot.id, row.dot.started_by.as_ref()), |row| row.dot.state.can_close_as_idle());
        let threads = idle.into_iter().filter_map(|row| self.closing(&row.owner, &row.dot.id, cx)).collect();
        close_idle(threads, cx);
    }

    /// Ask in `window` for a new title of the thread `id` of the chat of `owner`, open in this
    /// window or not: its host is watched.
    pub fn rename(&mut self, owner: &ThreadOwner, id: &ThreadId, window: &mut Window, cx: &mut Context<Self>) {
        let Some(store) = self.agents.store(owner.machine()) else {
            return;
        };
        let (shell, rename) = (self.shell.clone(), ThreadRename::new(store.clone(), id.clone()));
        window.defer(cx, move |window, cx| {
            let _ = shell.update(cx, |shell, cx| shell.ask_to_rename(rename, window, cx));
        });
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
