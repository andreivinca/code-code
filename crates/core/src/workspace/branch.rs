//! The project's git branch: keeping it current, and switching.

use std::path::PathBuf;
use std::time::Duration;

use super::{Workspace, WorkspaceState as _};
use crate::events::Event;
use crate::runtime::{self, Task};

impl Workspace {
    /// `git switch` in the background; the watcher then reloads the files that changed.
    /// The task fails with git's message when the switch did not happen, and without
    /// switching while documents have unsaved changes. Only this workspace's documents
    /// are checked: [`switch_checkout_branch`](crate::ide::switch_checkout_branch) checks
    /// every workspace of the checkout.
    pub fn switch_branch(&mut self, branch: String) -> Task<anyhow::Result<()>> {
        let Some(dir) = self.project.as_ref().map(|p| p.dir().to_path_buf()) else {
            return runtime::spawn(async { Err(anyhow::anyhow!("No project is open")) });
        };
        let dirty = self.dirty_count();
        if dirty > 0 {
            let error = format!("Save or discard your changes ({dirty} unsaved file(s)) before switching branches");
            self.report_error(error.clone());
            return runtime::spawn(async move { Err(anyhow::anyhow!(error)) });
        }
        self.set_status(format!("Switching to {branch}..."));
        let target = branch.clone();
        let task = runtime::background(move || {
            let root = crate::git::repo_root(&dir).ok_or_else(|| "Not a git repository".to_string())?;
            crate::git::switch(&root, &target)
        });
        let this = self.this.clone();
        runtime::spawn(async move {
            let result = task.await;
            let _ = this.update(|this| {
                match &result {
                    Ok(()) => {
                        this.status = format!("Switched to {branch}");
                        this.branch_switched(Some(branch.clone()));
                    }
                    Err(error) => {
                        this.report_error(format!("Could not switch to {branch}: {error}"));
                        this.changed();
                    }
                }
            });
            result.map_err(anyhow::Error::msg)
        })
    }

    /// The checkout's branch was switched to `branch` (`None`: a detached head): read
    /// the files again, which the switch changed.
    pub fn branch_switched(&mut self, branch: Option<String>) {
        self.branch = branch;
        self.rescan_tree();
        self.events.emit(Event::DiskChanged { workspace: self.id, structure: true });
        self.changed();
    }

    /// Keep [`Self::branch`] current. `.git` is often outside the watched folders and
    /// ignored by the watcher, so poll HEAD instead (two tiny reads every two seconds).
    pub(super) fn watch_branch(&mut self, dir: PathBuf) {
        let this = self.this.clone();
        self.branch_poll = Some(runtime::spawn(async move {
            loop {
                let dir = dir.clone();
                let branch = runtime::background(move || crate::git::current_branch(&dir)).await;
                let Ok(()) = this.update(|this| {
                    if this.branch != branch {
                        this.branch = branch;
                        this.changed();
                    }
                }) else {
                    return;
                };
                runtime::sleep(Duration::from_secs(2)).await;
            }
        }));
    }
}
