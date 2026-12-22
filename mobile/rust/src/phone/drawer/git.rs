//! The branch of each active thread's workspace and how many files it has changed, read
//! while the drawer shows.

use std::collections::{BTreeMap, HashMap};
use std::time::Duration;

use agent_chat_ui::store::AppStore;
use gpui_kit::{App, Context, Entity, Task};
use loft_protocol::{Request, Response, ThreadId, ThreadWorkspace};

use super::Row;
use crate::phone::Phone;
use crate::profiles::Place;

/// How often a machine is asked again.
const POLL: Duration = Duration::from_secs(5);

/// One batch per host. Replacing the task cancels reads for the old workspaces.
pub(super) struct GitWatch {
    store: Entity<AppStore>,
    /// The threads asked about, and how many times each has changed workspace.
    revisions: BTreeMap<ThreadId, u64>,
    files: BTreeMap<ThreadId, u32>,
    branches: BTreeMap<ThreadId, String>,
    _poll: Task<()>,
}

impl GitWatch {
    /// How many files the workspace of thread `id` has changed, once read.
    pub fn changed_files(&self, id: &ThreadId) -> Option<u32> {
        self.files.get(id).copied()
    }

    /// The branch of the workspace of thread `id` of the chat of `place`, once read.
    pub fn branch<'a>(&'a self, place: &'a Place, id: &ThreadId, cx: &'a App) -> Option<&'a str> {
        if let Some(branch) = self.branches.get(id) {
            return Some(branch);
        }
        // Older hosts send only counts. A zero count still identifies a Git checkout.
        self.files.get(id)?;
        let thread = self.store.read(cx).workspace.threads.iter().find(|thread| &thread.id == id)?;
        match (&thread.workspace, place) {
            (ThreadWorkspace::Local, Place::Project { project, .. }) if !project.detail.is_empty() => Some(&project.detail),
            (ThreadWorkspace::Local, _) => thread.seen_branch.as_deref(),
            (workspace, _) => workspace.branch(),
        }
    }

    #[cfg(test)]
    pub fn omit_branches(&mut self) {
        self.branches.clear();
    }

    fn poll(machine: String, cx: &mut Context<Phone>) -> Task<()> {
        cx.spawn(async move |phone, cx| {
            loop {
                let Ok(request) = phone.update(cx, |phone, cx| {
                    let watch = phone.drawer.git.get(&machine)?;
                    let client = watch.store.read(cx).client()?;
                    let thread_ids = watch.revisions.keys().cloned().collect();
                    Some((client, Request::CountThreadChanges { thread_ids }))
                }) else {
                    return;
                };
                if let Some((client, request)) = request
                    && let Ok(Response::ThreadChanges { changed_files, branches }) = client.request(request).await
                {
                    let _ = phone.update(cx, |phone, cx| {
                        if let Some(watch) = phone.drawer.git.get_mut(&machine) {
                            watch.files = changed_files;
                            watch.branches = branches;
                            cx.notify();
                        }
                    });
                }
                cx.background_executor().timer(POLL).await;
            }
        })
    }
}

impl Phone {
    /// Watch the workspaces of the threads of `active`, and no others.
    pub(super) fn watch_git(&mut self, active: &[Row], cx: &mut Context<Self>) {
        let mut threads: HashMap<&str, BTreeMap<ThreadId, u64>> = HashMap::new();
        for row in active {
            threads.entry(row.machine()).or_default().insert(row.thread.id.clone(), row.thread.workspace_revision);
        }
        self.drawer.git.retain(|machine, _| threads.contains_key(machine.as_str()));
        for (machine, revisions) in threads {
            let Some(store) = self.agents.read(cx).store(machine).cloned() else {
                continue;
            };
            if self.drawer.git.get(machine).is_some_and(|watch| watch.store == store && watch.revisions == revisions) {
                continue;
            }
            let poll = GitWatch::poll(machine.to_owned(), cx);
            self.drawer.git.insert(machine.to_owned(), GitWatch { store, revisions, files: BTreeMap::new(), branches: BTreeMap::new(), _poll: poll });
        }
    }
}
