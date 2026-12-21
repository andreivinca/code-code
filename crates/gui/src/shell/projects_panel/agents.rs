//! Which projects have coding agents at work: a client of agent-chat's host on each
//! machine with projects listed, which hears how every thread there stands, whatever
//! its folder.

use std::collections::HashMap;
use std::path::Path;

use agent_chat_ui::active::{ActiveDot, ActiveThread, ThreadSet, is_working};
use agent_chat_ui::project_threads::ChatScope;
use agent_chat_ui::store::{AppStore, ChatDefaults};
use code_code_chat::link::Opener;
use code_code_chat::runtime;
use code_code_chat::threads::DEFAULT_AGENT;
use code_code_core::ide::ProjectEntry;
use code_code_core::paths::{same_path, same_remote_folder};
use gpui_kit::*;
use loft_protocol::HarnessId;

/// The hosts watched, one per machine (this one under `None`).
pub(super) struct AgentWatch {
    /// How the clients reach the host of each machine: through the engine.
    opener: Opener,
    hosts: HashMap<Option<String>, Watched>,
}

/// A machine's host, as its client hears it, and the panel drawing again when it
/// says something.
struct Watched {
    store: Entity<AppStore>,
    _changed: Subscription,
}

impl AgentWatch {
    pub(super) fn new(opener: Opener) -> Self {
        Self { opener, hosts: HashMap::new() }
    }

    /// Watch the hosts of the machines of `folders`, each client opened in the folder
    /// given for its machine, and stop watching the others.
    pub(super) fn watch<T: 'static>(&mut self, folders: HashMap<Option<String>, String>, cx: &mut Context<T>) {
        self.hosts.retain(|machine, _| folders.contains_key(machine));
        for (machine, dir) in folders {
            if self.hosts.contains_key(&machine) {
                continue;
            }
            let place = self.opener.place(machine.clone());
            let defaults = ChatDefaults { dir, harness: HarnessId(DEFAULT_AGENT.to_string()) };
            let store = cx.new(|cx| AppStore::new(runtime::handle(), place, defaults, ChatScope::Standalone, cx));
            let changed = cx.observe(&store, |_, _, cx| cx.notify());
            self.hosts.insert(machine, Watched { store, _changed: changed });
        }
    }

    pub(super) fn store(&self, machine: &Option<String>) -> Option<&Entity<AppStore>> {
        self.hosts.get(machine).map(|watch| &watch.store)
    }

    /// How many agents work now, on all the machines watched: in a turn, or waiting on an
    /// approval.
    pub(super) fn working(&self, cx: &App) -> usize {
        self.hosts.values().map(|watched| watched.store.read(cx).workspace.threads.iter().filter(|thread| is_working(thread.status)).count()).sum()
    }

    /// The row highlights the selected thread, so every dot shows agent status.
    /// Active threads come first, followed by others at work, including those
    /// the project started in other folders.
    pub(super) fn dots(&self, project: &ProjectEntry, set: ThreadSet, active: &[ActiveThread], elsewhere: &[String], cx: &App) -> Vec<ActiveDot> {
        let Some(watched) = self.hosts.get(&project.machine()) else {
            return Vec::new();
        };
        let scope = ChatScope::Project { project_path: project.path().to_string_lossy().into_owned(), kind: project.kind().to_string() };
        let in_folder = |listed: &loft_protocol::Project| {
            if project.is_remote() {
                same_remote_folder(&listed.root_path, project.dir())
            } else {
                same_path(Path::new(&listed.root_path), project.dir())
            }
        };
        let store = watched.store.read(cx);
        match set {
            ThreadSet::Active => store.dots_of(&scope, in_folder, active, elsewhere, None),
            ThreadSet::History => store.history_of(&scope, in_folder, elsewhere),
        }
    }
}
