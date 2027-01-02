//! Which chats have coding agents at work: a client of agent-chat's host on
//! each machine online, which hears how every thread there stands, whatever
//! its folder, as the desktop's Projects panel hears it. The projects' dots, the
//! drawer of threads and the notices of requests all go by it.

use std::collections::{HashMap, HashSet};
use std::path::PathBuf;

use agent_chat_ui::active::ActiveDot;
use agent_chat_ui::project_threads::ChatScope;
use agent_chat_ui::store::{AppStore, ChatDefaults};
use agent_chat_ui::windows::AppEnv;
use code_code_core::machine_name::through_all;
use gpui_kit::{App, AppContext as _, Context, Entity, Subscription};
use loft_protocol::{HarnessId, Project, Thread, ThreadId};

use crate::chats::ChatKey;
use crate::fleet::Fleet;
use crate::machine::Machine;
use crate::profiles::Place;

/// The hosts of the machines online. It changes when one of them says something,
/// and when the fleet does.
pub(super) struct AgentWatch {
    fleet: Entity<Fleet>,
    /// By the machine's id.
    hosts: HashMap<String, Watched>,
}

/// A machine's host, as its client hears it.
struct Watched {
    store: Entity<AppStore>,
    _changed: Subscription,
}

/// A chat of a machine online: a project's, or its Lead's.
pub(super) struct MachineChat {
    /// What it is called among the chats of every machine: `code-code · Work PC`.
    pub title: String,
    /// What the user calls its machine.
    pub machine: String,
    pub place: Place,
    pub key: ChatKey,
}

impl MachineChat {
    /// The chats of `machine`: its projects', in its order, then its Lead's. A copy tests
    /// run on has none.
    pub fn all(machine: &Machine) -> Vec<Self> {
        let (id, name) = (machine.id(), machine.name());
        let projects = machine.connection().projects().iter().filter(|project| project.tests_of.is_none()).map(|project| Self {
            title: format!("{} · {}", project.name, name),
            machine: name.to_owned(),
            place: Place::Project { machine: id.to_owned(), project: project.clone() },
            key: ChatKey::project(id, project),
        });
        let lead = machine.connection().lead_home().map(|home| Self {
            title: format!("Lead · {name}"),
            machine: name.to_owned(),
            place: Place::Lead { machine: id.to_owned(), home: home.clone() },
            key: ChatKey::lead(id, home),
        });
        projects.chain(lead).collect()
    }

    /// The project whose chat it is, as it was opened there; `None` for a Lead's.
    pub fn project(&self) -> Option<PathBuf> {
        match &self.place {
            Place::Project { project, .. } => Some(project.path.clone()),
            Place::Machine { .. } | Place::Lead { .. } => None,
        }
    }

    /// The chat of `machine` that lists `thread`, one of `folder` there.
    pub fn of_thread(machine: &Machine, thread: &Thread, folder: &Project) -> Option<Self> {
        Self::all(machine).into_iter().find(|chat| chat.key.scope.holds(thread) && chat.key.in_folder(folder))
    }

    /// Thread `id` as `store`, the host of `machine`, has it, and the chat that lists it.
    pub fn of_id<'a>(machine: &Machine, store: &'a AppStore, id: &ThreadId) -> Option<(&'a Thread, Self)> {
        let thread = store.workspace.thread(id)?;
        let folder = store.workspace.projects.iter().find(|folder| folder.id == thread.project_id)?;
        Some((thread, Self::of_thread(machine, thread, folder)?))
    }
}

impl AgentWatch {
    pub fn new(fleet: Entity<Fleet>, cx: &mut Context<Self>) -> Self {
        cx.observe(&fleet, |agents, _, cx| {
            agents.watch_online(cx);
            cx.notify();
        })
        .detach();
        let mut agents = Self { fleet, hosts: HashMap::new() };
        agents.watch_online(cx);
        agents
    }

    /// Watch the host of each machine online, its client opened in the machine's home
    /// folder or else in one of its projects', and stop watching the others.
    fn watch_online(&mut self, cx: &mut Context<Self>) {
        let mut online = HashSet::new();
        let mut new = Vec::new();
        for machine in self.fleet.read(cx).online(cx) {
            let (id, connection) = (machine.id(), machine.connection());
            let first_project = || Some(connection.projects().first()?.dir.to_string_lossy().into_owned());
            let Some(dir) = connection.lead_home().or_else(first_project) else {
                continue;
            };
            online.insert(id.to_owned());
            if !self.hosts.contains_key(id) {
                new.push((id.to_owned(), machine.place(), dir));
            }
        }
        self.hosts.retain(|machine, _| online.contains(machine));
        for (id, place, dir) in new {
            let runtime = cx.global::<AppEnv>().runtime.clone();
            let defaults = ChatDefaults { dir, harness: HarnessId(HarnessId::CLAUDE.to_owned()) };
            let store = cx.new(|cx| AppStore::new(runtime, place, defaults, ChatScope::Standalone, cx));
            store.update(cx, |store, _| store.watch_requests());
            let changed = cx.observe(&store, |_, _, cx| cx.notify());
            self.hosts.insert(id, Watched { store, _changed: changed });
        }
    }

    /// What the host of `machine` says, while it is watched.
    pub fn store(&self, machine: &str) -> Option<&Entity<AppStore>> {
        Some(&self.hosts.get(machine)?.store)
    }

    /// The machines online that are watched, with what their hosts say, those reached the
    /// shortest way first.
    pub fn nearest<'a>(&'a self, cx: &'a App) -> Vec<(&'a Machine, &'a AppStore)> {
        let online = self.fleet.read(cx).online(cx);
        let mut watched: Vec<_> = online.filter_map(|machine| Some((machine, self.store(machine.id())?.read(cx)))).collect();
        watched.sort_by_key(|(machine, _)| through_all(machine.id()).count());
        watched
    }

    /// The chat that lists `thread`, on the machine reached the shortest way that has it.
    pub fn chat_of(&self, thread: &ThreadId, cx: &App) -> Option<MachineChat> {
        self.nearest(cx).into_iter().find_map(|(machine, store)| MachineChat::of_id(machine, store, thread)).map(|(_, chat)| chat)
    }

    /// The names of the machines the phone knows whose threads it does not: not connected,
    /// or yet to say which they have. One reached another way too, by its name, is left out.
    pub fn unheard(&self, cx: &App) -> Vec<String> {
        let known = self.fleet.read(cx).known(cx);
        let (heard, unheard): (Vec<_>, Vec<_>) = known.into_iter().partition(|(id, _)| self.store(id).is_some_and(|store| store.read(cx).knows_threads()));
        let mut named: HashSet<String> = heard.into_iter().map(|(_, name)| name.to_lowercase()).collect();
        unheard.into_iter().map(|(_, name)| name).filter(|name| named.insert(name.to_lowercase())).collect()
    }

    /// The machines whose threads are to come: being reached, or online with a host that
    /// has not said yet which it has.
    pub fn loading<'a>(&'a self, cx: &'a App) -> impl Iterator<Item = &'a Machine> {
        self.fleet.read(cx).listed(cx).filter(|machine| match self.store(machine.id()) {
            Some(store) => !store.read(cx).knows_threads(),
            None => machine.connection().is_being_reached(),
        })
    }

    /// The dots of the active threads of `chat`, none marked as the one shown: how the
    /// agent stands comes before what was seen last.
    pub fn active(&self, chat: &ChatKey, cx: &App) -> Vec<ActiveDot> {
        self.dots(chat, false, cx)
    }

    /// The dots of the active threads of `chat`, the one it shows marked.
    pub fn active_and_shown(&self, chat: &ChatKey, cx: &App) -> Vec<ActiveDot> {
        self.dots(chat, true, cx)
    }

    /// The active thread of `chat` used last: the one it showed last on this phone, else the
    /// one that worked last; `None` when none is active. Until the host says which are, the
    /// one it showed last.
    pub fn last_used(&self, chat: &ChatKey, cx: &App) -> Option<ThreadId> {
        let last = self.fleet.read(cx).chats().borrow().last_thread(chat);
        if !self.store(&chat.machine).is_some_and(|store| store.read(cx).knows_threads()) {
            return last;
        }
        let used = self.active(chat, cx).into_iter().max_by_key(|dot| (last.as_ref() == Some(&dot.id), dot.touched_at_ms));
        used.map(|dot| dot.id)
    }

    fn dots(&self, chat: &ChatKey, mark_shown: bool, cx: &App) -> Vec<ActiveDot> {
        let Some(store) = self.store(&chat.machine) else {
            return Vec::new();
        };
        let store = store.read(cx);
        let chats = self.fleet.read(cx).chats().borrow();
        let shown = chats.shown(chat);
        let active = store.live_active_threads(chats.active(chat), shown.as_ref());
        let dots = store.dots_of(&chat.scope, |folder| chat.in_folder(folder), &active, &[], shown.as_ref().filter(|_| mark_shown));
        self.with_lead(dots, chat, cx)
    }

    /// The threads of `chat` that are active no longer.
    pub fn history(&self, chat: &ChatKey, cx: &App) -> Vec<ActiveDot> {
        match self.store(&chat.machine) {
            Some(store) => self.with_lead(store.read(cx).history_of(&chat.scope, |folder| chat.in_folder(folder), &[]), chat, cx),
            None => Vec::new(),
        }
    }

    /// `dots`, the threads of `chat`, as its machine's Lead looks when it is that one's.
    fn with_lead(&self, dots: Vec<ActiveDot>, chat: &ChatKey, cx: &App) -> Vec<ActiveDot> {
        let of = self.fleet.read(cx).lead_of(&chat.machine, cx);
        dots.into_iter().map(|dot| dot.with_lead(of)).collect()
    }
}
