//! The project's git branch: keeping it current, and switching.

use std::path::PathBuf;
use std::time::Duration;

use super::{Workspace, WorkspaceState as _};
use crate::events::Event;
use crate::runtime::{self, Task};

impl Workspace {
    /// `git switch` in the background; the watcher then reloads the files that changed.
    /// The task fails with git's message when the switch did not happen.
    pub fn switch_branch(&mut self, branch: String) -> Task<anyhow::Result<()>> {
        let Some(dir) = self.project.as_ref().map(|p| p.dir().to_path_buf()) else {
            return runtime::spawn(async { Err(anyhow::anyhow!("No project is open")) });
        };
        let dirty = self.dirty_count();
        if dirty > 0 {
            self.report_error(format!("Save or discard your changes ({dirty} unsaved file(s)) before switching branches"));
            return runtime::spawn(async { Ok(()) });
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
                        this.branch = Some(branch.clone());
                        this.status = format!("Switched to {branch}");
                        this.rescan_tree();
                        this.events.emit(Event::DiskChanged { workspace: this.id, structure: true });
                    }
                    Err(error) => this.report_error(format!("Could not switch to {branch}: {error}")),
                }
                this.changed();
            });
            result.map_err(anyhow::Error::msg)
        })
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
