//! Which projects have coding agents at work: a client of agent-chat's host on each
//! machine with projects listed, which hears how every thread there stands, whatever
//! its folder.

use std::collections::HashMap;
use std::path::Path;

use agent_chat_ui::store::{AppStore, Open};
use code_code_chat::link::Opener;
use code_code_chat::runtime;
use code_code_chat::threads::DEFAULT_AGENT;
use code_code_core::paths::same_path;
use gpui_kit::*;
use loft_protocol::{HarnessId, Thread, ThreadStatus};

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
            let open = Open::List { dir, harness: HarnessId(DEFAULT_AGENT.to_string()) };
            let store = cx.new(|cx| AppStore::new(runtime::handle(), place, open, cx));
            let changed = cx.observe(&store, |_, _, cx| cx.notify());
            self.hosts.insert(machine, Watched { store, _changed: changed });
        }
    }

    /// How many agents work now, on all the machines watched: in a turn, or waiting on an
    /// approval.
    pub(super) fn working(&self, cx: &App) -> usize {
        self.hosts.values().map(|watched| watched.store.read(cx).workspace.threads.iter().filter(|thread| is_working(&thread.status)).count()).sum()
    }

    /// What the agents of the chat of folder `dir` of `machine` (this one for `None`) do,
    /// those in `dir` and those it started `elsewhere` (the ids of its threads in other
    /// folders): one waits for the user (an approval, an answer), else one works in a turn;
    /// `None` when none is at work.
    pub(super) fn activity(&self, machine: Option<&str>, dir: &Path, elsewhere: &[String], cx: &App) -> Option<AgentActivity> {
        let watched = self.hosts.get(&machine.map(str::to_string))?;
        let workspace = &watched.store.read(cx).workspace;
        let in_dir = |thread: &Thread| workspace.projects.iter().any(|project| project.id == thread.project_id && same_path(Path::new(&project.root_path), dir));
        let statuses: Vec<&ThreadStatus> = workspace
            .threads
            .iter()
            .filter(|thread| in_dir(thread) || elsewhere.contains(&thread.id.0))
            .map(|thread| &thread.status)
            .collect();
        if statuses.contains(&&ThreadStatus::WaitingApproval) {
            return Some(AgentActivity::Waiting);
        }
        statuses.iter().any(|status| is_working(status)).then_some(AgentActivity::Working)
    }
}

/// What coding agents do in a project's folder.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum AgentActivity {
    /// One works in a turn.
    Working,
    /// One waits for the user: an approval, or an answer to its question.
    Waiting,
}

/// Whether a thread in `status` has its agent at work: in a turn, or waiting on an approval.
fn is_working(status: &ThreadStatus) -> bool {
    matches!(status, ThreadStatus::Running | ThreadStatus::WaitingApproval)
}
