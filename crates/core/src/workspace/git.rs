//! Git, as a workspace uses it: its branch, kept current and switched, and the changes of
//! its working tree.

use std::path::PathBuf;
use std::time::Duration;

use serde::{Deserialize, Serialize};

use super::command::done;
use super::{Pending, Reply, Workspace, WorkspaceState as _};
use crate::events::Event;
use crate::git::{self, Change, Comparison, Reviewed, Worktree};
use crate::runtime::{self, Task};

/// The changes of a repository's working tree.
#[derive(Debug, Serialize, Deserialize)]
pub struct RepoChanges {
    pub root: PathBuf,
    pub changes: Vec<Change>,
}

/// A repository's worktrees and local branches.
#[derive(Debug, Serialize, Deserialize)]
pub struct RepoBranches {
    pub root: PathBuf,
    pub worktrees: Vec<Worktree>,
    pub branches: Vec<String>,
}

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
            let root = git::repo_root(&dir).ok_or_else(|| "Not a git repository".to_string())?;
            git::switch(&root, &target)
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
                let branch = runtime::background(move || git::current_branch(&dir)).await;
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

    /// The working tree's changes; the diff tabs of files no longer changed close.
    pub(super) fn git_changes(&self) -> Pending {
        let Some(dir) = self.project_info().map(|p| p.dir.clone()) else {
            return done(Ok(Reply::Changes(None)));
        };
        let this = self.this.clone();
        Box::pin(async move {
            let changes = runtime::background(move || {
                let root = git::repo_root(&dir)?;
                let changes = git::status(&root)?;
                Some(RepoChanges { root, changes })
            })
            .await;
            if let Some(repo) = &changes {
                let _ = this.update(|this| this.close_settled_diffs(&repo.root, &repo.changes));
            }
            Ok(Reply::Changes(changes))
        })
    }

    /// The files that differ in `comparison`, read with the working tree's changes.
    pub(super) fn git_compare(&self, comparison: Comparison) -> Pending {
        let local = self.git_changes();
        Box::pin(async move {
            let Reply::Changes(Some(local)) = local.await? else {
                return Ok(Reply::Changes(None));
            };
            let local_count = local.changes.len();
            let compared = runtime::background(move || {
                let changes = git::compare(&local.root, comparison, &local.changes)?;
                Ok::<_, String>(RepoChanges { root: local.root, changes })
            });
            let repo = compared.await.map_err(anyhow::Error::msg)?;
            Ok(Reply::Compared { repo, local_count })
        })
    }

    /// Undo `changes` of the working tree as they are now.
    pub(super) fn revert_git_changes(&self, changes: Vec<Change>) -> Pending {
        self.revert_reviewed(changes.into_iter().map(Reviewed::Change).collect())
    }

    /// Undo the `reviewed` changes of the working tree, once all of them are
    /// checked against the changes as they are now ([`git::revert_reviewed`]).
    pub fn revert_reviewed(&self, reviewed: Vec<Reviewed>) -> Pending {
        let Some(dir) = self.project_info().map(|p| p.dir.clone()) else {
            return done(Err(anyhow::anyhow!("No project is open")));
        };
        Box::pin(async move {
            runtime::background(move || {
                let root = git::repo_root(&dir).ok_or_else(|| "Not a git repository".to_string())?;
                git::revert_reviewed(&root, &reviewed)
            })
            .await
            .map_err(anyhow::Error::msg)?;
            Ok(Reply::Done)
        })
    }

    /// The repository's worktrees and branches.
    pub(super) fn git_branches(&self) -> Pending {
        let Some(dir) = self.project_info().map(|p| p.dir.clone()) else {
            return done(Ok(Reply::Branches(None)));
        };
        Box::pin(async move {
            let branches = runtime::background(move || {
                let root = git::repo_root(&dir)?;
                Some(RepoBranches { worktrees: git::worktrees(&root), branches: git::branches(&root), root })
            });
            Ok(Reply::Branches(branches.await))
        })
    }
}
