//! Watching the project's folders, so edits made by other tools show up.

use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use smol::channel::{Sender, unbounded};

use super::Workspace;
use crate::events::Event;
use crate::explorer;
use crate::git;
use crate::project::Project;
use crate::runtime::{self, Task, WeakModel};

/// Folders whose changes the watcher ignores besides build output: those git
/// ignores in a folder project. The explorer's scans keep it up to date.
pub(super) type IgnoredDirs = Arc<Mutex<Vec<PathBuf>>>;

pub(super) enum FsChange {
    /// Files whose contents may have changed.
    Modified(Vec<PathBuf>),
    /// Files or folders were created, removed or renamed.
    Structure,
}

impl Workspace {
    /// File system changes (debounced), so edits made by other tools show up.
    /// Returns where the watcher sends them, and the task that hears them.
    pub(super) fn listen_for_fs_changes(this: WeakModel<Workspace>) -> (Sender<FsChange>, Task<()>) {
        let (fs_events, fs_rx) = unbounded::<FsChange>();
        let task = runtime::spawn(async move {
            while let Ok(first) = fs_rx.recv().await {
                runtime::sleep(Duration::from_millis(250)).await;
                let mut changes = vec![first];
                while let Ok(more) = fs_rx.try_recv() {
                    changes.push(more);
                }
                if this.update(|this| this.on_fs_changes(changes)).is_err() {
                    break;
                }
            }
        });
        (fs_events, task)
    }

    pub(super) fn watch(&mut self, project: &Project) {
        use notify::{EventKind, RecursiveMode, Watcher as _};
        let tx = self.fs_events.clone();
        let ignored_dirs = self.ignored_dirs.clone();
        let watcher = notify::recommended_watcher(move |res: notify::Result<notify::Event>| {
            let Ok(event) = res else { return };
            let ignored_dirs = ignored_dirs.lock().unwrap_or_else(|e| e.into_inner());
            let paths: Vec<PathBuf> = event.paths.into_iter().filter(|p| !is_ignored(p) && !ignored_dirs.iter().any(|dir| p.starts_with(dir))).collect();
            if paths.is_empty() {
                return;
            }
            let change = match event.kind {
                EventKind::Create(_) | EventKind::Remove(_) | EventKind::Modify(notify::event::ModifyKind::Name(_)) => FsChange::Structure,
                EventKind::Modify(_) => FsChange::Modified(paths),
                _ => return,
            };
            let _ = tx.send_blocking(change);
        });
        let Ok(mut watcher) = watcher else { return };
        let mut roots: Vec<PathBuf> = vec![project.dir().to_path_buf()];
        for p in project.solution().map(|s| s.projects.as_slice()).unwrap_or_default() {
            if !roots.iter().any(|r| p.dir.starts_with(r)) {
                roots.push(p.dir.clone());
            }
        }
        for root in roots {
            let _ = watcher.watch(&root, RecursiveMode::Recursive);
        }
        self.watcher = Some(watcher);
    }

    fn on_fs_changes(&mut self, changes: Vec<FsChange>) {
        let mut structure = false;
        let mut modified: HashSet<PathBuf> = HashSet::new();
        for change in changes {
            match change {
                FsChange::Structure => structure = true,
                FsChange::Modified(paths) => modified.extend(paths),
            }
        }
        if structure {
            self.rescan_tree();
        }
        self.events.emit(Event::DiskChanged { workspace: self.id, structure });
        self.reload_changed_docs(structure, &modified);
        self.changed();
    }

    /// Scan the project's files again in the background; the explorer shows the
    /// new scan once it arrives.
    pub fn rescan_tree(&mut self) {
        let task = match &self.project {
            Some(Project::DotNet(solution)) => {
                let snapshot = (**solution).clone();
                runtime::background(move || (explorer::scan(&snapshot), Vec::new()))
            }
            Some(Project::Folder { path, .. }) => {
                let dir = path.clone();
                runtime::background(move || {
                    let ignored = git::ignored_dirs(&dir);
                    (explorer::scan_folder(&dir, &ignored.iter().cloned().collect()), ignored)
                })
            }
            None => return,
        };
        let this = self.this.clone();
        runtime::spawn(async move {
            let (root, ignored) = task.await;
            let _ = this.update(|this| {
                *this.ignored_dirs.lock().unwrap_or_else(|e| e.into_inner()) = ignored;
                this.explorer = Some(root);
                this.explorer_revision += 1;
                this.changed();
            });
        })
        .detach();
    }
}

fn is_ignored(path: &Path) -> bool {
    path.components().any(|c| {
        let s = c.as_os_str().to_string_lossy();
        s.eq_ignore_ascii_case("bin") || s.eq_ignore_ascii_case("obj") || s == ".git" || s == ".vs" || s == "node_modules"
    })
}
