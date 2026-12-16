//! Which projects have coding agents at work: a client of agent-chat's host on
//! each machine connected, which hears how every thread there stands, whatever
//! its folder, as the desktop's Projects panel hears it.

use std::collections::HashMap;
use std::path::Path;

use agent_chat_ui::active::{ActiveDot, ActiveThread};
use agent_chat_ui::store::{AppStore, Open};
use agent_chat_ui::windows::AppEnv;
use code_code_core::paths::same_path;
use gpui_kit::{App, AppContext as _, Context, Entity, Subscription};
use loft_protocol::{HarnessId, Thread, ThreadId, ThreadStatus};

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
            let store = cx.new(|cx| AppStore::new(runtime, place, open, cx));
            let changed = cx.observe(&store, |_, _, cx| cx.notify());
            self.hosts.insert(id, Watched { store, _changed: changed });
        }
    }

    /// The dots of the chat of folder `dir` of `machine`, which shows `shown`:
    /// one for each of its `active` threads, in their order, then one for each
    /// other thread at work in `dir`.
    pub(super) fn dots(&self, machine: &str, dir: &Path, active: &[ActiveThread], shown: Option<&ThreadId>, cx: &App) -> Vec<ActiveDot> {
        let Some(watched) = self.hosts.get(machine) else {
            return Vec::new();
        };
        let workspace = &watched.store.read(cx).workspace;
        let thread = |id: &ThreadId| workspace.threads.iter().find(|thread| &thread.id == id && thread.status != ThreadStatus::Archived);
        let in_dir = |thread: &Thread| workspace.projects.iter().any(|project| project.id == thread.project_id && same_path(Path::new(&project.root_path), dir));
        let held = active.iter().filter_map(|active| Some(ActiveDot::of(active, thread(&active.id)?, shown)));
        let at_work = workspace
            .threads
            .iter()
            .filter(|thread| is_working(&thread.status) && !active.iter().any(|active| active.id == thread.id))
            .filter(|thread| in_dir(thread))
            .map(|thread| ActiveDot::of(&ActiveThread { id: thread.id.clone(), unread: false, touched_at_ms: thread.updated_at_ms }, thread, shown));
        held.chain(at_work).collect()
    }
}

/// Whether a thread in `status` has its agent at work: in a turn, or waiting on an approval.
fn is_working(status: &ThreadStatus) -> bool {
    matches!(status, ThreadStatus::Running | ThreadStatus::WaitingApproval)
}
