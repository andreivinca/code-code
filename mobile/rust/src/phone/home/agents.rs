//! Which projects have coding agents at work: a client of agent-chat's host on
//! each machine connected, which hears how every thread there stands, whatever
//! its folder, as the desktop's Projects panel hears it.

use std::collections::HashMap;
use std::path::Path;

use agent_chat_ui::active::{ActiveDot, ActiveThread};
use agent_chat_ui::project_threads::ChatScope;
use agent_chat_ui::store::{AppStore, Open};
use agent_chat_ui::windows::AppEnv;
use code_code_core::paths::same_path;
use gpui_kit::{App, AppContext as _, Context, Entity, Subscription};
use loft_protocol::{HarnessId, ThreadId};

use crate::machine::Machine;

/// The hosts watched, by the machine's profile id.
pub(super) struct AgentWatch {
    hosts: HashMap<String, Watched>,
}

/// A machine's host, as its client hears it, and the screen drawing again when
/// it says something.
struct Watched {
    store: Entity<AppStore>,
    _changed: Subscription,
}

impl AgentWatch {
    pub(super) fn new() -> Self {
        Self { hosts: HashMap::new() }
    }

    /// Watch the hosts of the machines of `folders`, by profile id, each client
    /// opened in the folder given for its machine, and stop watching the others.
    pub(super) fn watch<T: 'static>(&mut self, folders: HashMap<String, (Entity<Machine>, String)>, cx: &mut Context<T>) {
        self.hosts.retain(|machine, _| folders.contains_key(machine));
        for (id, (machine, dir)) in folders {
            if self.hosts.contains_key(&id) {
                continue;
            }
            let runtime = cx.global::<AppEnv>().runtime.clone();
            let place = machine.read(cx).place();
            let open = Open::List { dir, harness: HarnessId(HarnessId::CLAUDE.to_owned()) };
            let store = cx.new(|cx| AppStore::new(runtime, place, open, ChatScope::Standalone, cx));
            let changed = cx.observe(&store, |_, _, cx| cx.notify());
            self.hosts.insert(id, Watched { store, _changed: changed });
        }
    }

    /// The dots of the chat of project `scope`, of folder `dir` of `machine`,
    /// which shows `shown`: one for each of its `active` threads, in their
    /// order, then one for each other thread at work of `dir` that it holds.
    pub(super) fn dots(&self, machine: &str, scope: &ChatScope, dir: &Path, active: &[ActiveThread], shown: Option<&ThreadId>, cx: &App) -> Vec<ActiveDot> {
        let Some(watched) = self.hosts.get(machine) else {
            return Vec::new();
        };
        watched.store.read(cx).dots_of(scope, |project| same_path(Path::new(&project.root_path), dir), active, &[], shown)
    }
}
