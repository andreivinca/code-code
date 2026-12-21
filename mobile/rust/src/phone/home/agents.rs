//! Which projects have coding agents at work: a client of agent-chat's host on
//! each machine connected, which hears how every thread there stands, whatever
//! its folder, as the desktop's Projects panel hears it.

use std::collections::HashMap;
use std::path::Path;

use agent_chat_ui::active::ActiveDot;
use agent_chat_ui::project_threads::ChatScope;
use agent_chat_ui::store::{AppStore, ChatDefaults};
use agent_chat_ui::windows::AppEnv;
use code_code_core::kept_chats::ChatOwner;
use code_code_core::paths::same_remote_folder;
use code_code_core::plugin::remote::RemoteProjectInfo;
use gpui_kit::{App, AppContext as _, Context, Entity, Subscription};
use loft_protocol::HarnessId;

use crate::chats::Chats;
use crate::machine::Machine;

/// The hosts watched, by the machine's profile id.
pub(in crate::phone) struct AgentWatch {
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
            let defaults = ChatDefaults { dir, harness: HarnessId(HarnessId::CLAUDE.to_owned()) };
            let store = cx.new(|cx| AppStore::new(runtime, place, defaults, ChatScope::Standalone, cx));
            store.update(cx, |store, _| store.watch_requests());
            let changed = cx.observe(&store, |_, _, cx| cx.notify());
            self.hosts.insert(id, Watched { store, _changed: changed });
        }
    }

    pub(in crate::phone) fn store(&self, machine: &str) -> Option<&Entity<AppStore>> {
        Some(&self.hosts.get(machine)?.store)
    }

    /// All active threads, before the Projects row limits its dots. In the
    /// drawer the agent status takes precedence over the last viewed thread.
    pub(in crate::phone) fn dots(&self, machine: &str, project: Option<&RemoteProjectInfo>, dir: &Path, chats: &Chats, mark_shown: bool, cx: &App) -> Vec<ActiveDot> {
        let Some(watched) = self.hosts.get(machine) else {
            return Vec::new();
        };
        let (owner, scope) = Self::scope(project);
        let store = watched.store.read(cx);
        let folder = dir.to_string_lossy();
        let shown = chats.shown(machine, &folder, &owner);
        let active = store.live_active_threads(chats.active(machine, &folder, &owner), shown.as_ref());
        store.dots_of(&scope, |project| same_remote_folder(&project.root_path, dir), &active, &[], shown.as_ref().filter(|_| mark_shown))
    }

    pub(in crate::phone) fn history(&self, machine: &str, project: Option<&RemoteProjectInfo>, dir: &Path, cx: &App) -> Vec<ActiveDot> {
        let Some(store) = self.store(machine) else {
            return Vec::new();
        };
        let (_, scope) = Self::scope(project);
        store.read(cx).history_of(&scope, |project| same_remote_folder(&project.root_path, dir), &[])
    }

    fn scope(project: Option<&RemoteProjectInfo>) -> (ChatOwner, ChatScope) {
        match project {
            Some(project) => (
                ChatOwner::Project(project.path.clone()),
                ChatScope::Project { project_path: project.path.to_string_lossy().into_owned(), kind: project.kind.clone() },
            ),
            None => (ChatOwner::Lead, ChatScope::Lead),
        }
    }
}
