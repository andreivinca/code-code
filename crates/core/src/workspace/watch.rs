//! Watching the project's folders, so edits made by other tools show up.

use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use smol::channel::{Sender, unbounded};

use super::Workspace;
use crate::events::Event;
use crate::project::Project;
use crate::runtime::{self, Task, WeakModel};

/// Folders whose changes the watcher ignores besides build output: those git
/// ignores, as the project's scans say. The explorer's scans keep it up to date.
pub(super) type IgnoredDirs = Arc<Mutex<Vec<PathBuf>>>;

/// How many file system changes the watcher saw that the workspace has not taken yet.
pub(super) type PendingFsChanges = Arc<AtomicUsize>;

pub(super) enum FsChange {
    /// Files whose contents may have changed.
    Modified(Vec<PathBuf>),
    /// Files or folders were created, removed or renamed: these ones.
    Structure(Vec<PathBuf>),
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
        let pending = self.fs_pending.clone();
        let ignored_dirs = self.ignored_dirs.clone();
        let ignored_names = project.model().ignored_dir_names();
        let watcher = notify::recommended_watcher(move |res: notify::Result<notify::Event>| {
            let Ok(event) = res else {
                return;
            };
            let ignored_dirs = ignored_dirs.lock().unwrap_or_else(|e| e.into_inner());
            let paths: Vec<PathBuf> =
                event.paths.into_iter().filter(|p| !is_ignored(p, ignored_names) && !ignored_dirs.iter().any(|dir| p.starts_with(dir))).collect();
            if paths.is_empty() {
                return;
            }
            let change = match event.kind {
                EventKind::Create(_) | EventKind::Remove(_) | EventKind::Modify(notify::event::ModifyKind::Name(_)) => FsChange::Structure(paths),
                EventKind::Modify(_) => FsChange::Modified(paths),
                _ => return,
            };
            pending.fetch_add(1, Ordering::SeqCst);
            let _ = tx.send_blocking(change);
        });
        let Ok(mut watcher) = watcher else {
            return;
        };
        let mut roots: Vec<PathBuf> = vec![project.dir().to_path_buf()];
        for dir in project.model().watch_roots() {
            if !roots.iter().any(|r| dir.starts_with(r)) {
                roots.push(dir);
            }
        }
        for root in roots {
            let _ = watcher.watch(&root, RecursiveMode::Recursive);
        }
        self.watcher = Some(watcher);
    }

    fn on_fs_changes(&mut self, changes: Vec<FsChange>) {
        self.fs_pending.fetch_sub(changes.len(), Ordering::SeqCst);
        let mut restructured: HashSet<PathBuf> = HashSet::new();
        let mut modified: HashSet<PathBuf> = HashSet::new();
        for change in changes {
            match change {
                FsChange::Structure(paths) => restructured.extend(paths),
                FsChange::Modified(paths) => modified.extend(paths),
            }
        }
        let structure = !restructured.is_empty();
        if let Some(project) = &mut self.project {
            project.model_mut().files_changed();
        }
        if structure {
            self.rescan_tree();
        }
        self.events.emit(Event::DiskChanged { workspace: self.id, structure });
        self.reload_changed_docs(structure, &modified);
        self.server_disk_changed(&modified, &restructured);
        self.changed();
    }

    /// Whether the watcher saw changes of files that the workspace has not taken
    /// yet: what it holds of those files is about to change.
    pub fn disk_changes_pending(&self) -> bool {
        self.fs_pending.load(Ordering::SeqCst) > 0
    }

    /// Scan the project's files again in the background; the explorer shows the
    /// new scan once it arrives.
    pub fn rescan_tree(&mut self) {
        let Some(project) = &self.project else {
            return;
        };
        let task = runtime::background(project.model().scanner());
        let this = self.this.clone();
        runtime::spawn(async move {
            let scan = task.await;
            let _ = this.update(|this| {
                *this.ignored_dirs.lock().unwrap_or_else(|e| e.into_inner()) = scan.ignored;
                this.explorer = Some(scan.root);
                this.explorer_revision += 1;
                this.changed();
            });
        })
        .detach();
    }
}

/// Whether `path` is in `.git` or in a folder named in `names` (build output).
fn is_ignored(path: &Path, names: &[&str]) -> bool {
    path.components().any(|c| {
        let s = c.as_os_str().to_string_lossy();
        s == ".git" || names.iter().any(|name| s.eq_ignore_ascii_case(name))
    })
}
