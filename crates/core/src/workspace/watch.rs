//! Watching the project's folders, so edits made by other tools show up.

use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use smol::channel::{Sender, unbounded};

use super::Workspace;
use crate::events::Event;
use crate::explorer;
use crate::plugin::make;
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
        let root = project.dir().to_owned();
        let watcher = notify::recommended_watcher(move |res: notify::Result<notify::Event>| {
            let Ok(event) = res else {
                return;
            };
            let ignored_dirs = ignored_dirs.lock().unwrap_or_else(|e| e.into_inner());
            let paths: Vec<PathBuf> = event
                .paths
                .into_iter()
                .filter(|p| !code_code_storage::is_partial(p) && !is_ignored(p.strip_prefix(&root).unwrap_or(p), ignored_names) && !ignored_dirs.iter().any(|dir| p.starts_with(dir)))
                .collect();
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
                FsChange::Structure(paths) => {
                    let (replaced, moved): (Vec<PathBuf>, Vec<PathBuf>) = paths.into_iter().partition(|path| self.lists_file(path));
                    modified.extend(replaced);
                    restructured.extend(moved);
                }
                FsChange::Modified(paths) => modified.extend(paths),
            }
        }
        let structure = !restructured.is_empty();
        let changed: Vec<PathBuf> = modified.iter().chain(&restructured).cloned().collect();
        self.refresh_project_model(&changed);
        if self.project.as_ref().is_some_and(|p| changed.iter().any(|path| make::matches(path) && path.parent() == Some(p.dir()))) {
            self.refresh_make();
        }
        if modified.iter().any(|p| p.file_name().is_some_and(|n| n == ".gitignore")) {
            self.rescan_tree();
        } else if structure {
            self.refresh_paths(&restructured.iter().map(PathBuf::as_path).collect::<Vec<_>>());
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

    // Separate from the language refresh: a Cargo.toml edit must not
    // supersede an in-flight Makefile edit in the same directory.
    pub(super) fn refresh_make(&mut self) {
        let Some(project) = self.project.as_mut() else {
            return;
        };
        if !project.model().has_terminals() {
            return;
        }
        project.make.revision += 1;
        let revision = project.make.revision;
        let dir = project.dir().to_owned();
        let this = self.this.clone();
        runtime::spawn(async move {
            let targets = runtime::background(move || make::load(&dir)).await;
            let _ = this.update(|this| {
                if let Some(project) = this.project.as_mut()
                    && project.make.revision == revision
                    && project.make.targets != targets
                {
                    project.make.targets = targets;
                    this.changed();
                }
            });
        })
        .detach();
    }

    /// Bring the project's model up to date after the `changed` files changed, off the
    /// engine's thread; of several refreshes under way, only the last one asked for is taken.
    fn refresh_project_model(&mut self, changed: &[PathBuf]) {
        let Some(refresh) = self.project.as_mut().and_then(|project| project.model_mut().refresh(changed)) else {
            return;
        };
        self.refreshes_asked += 1;
        let refresh_number = self.refreshes_asked;
        let this = self.this.clone();
        runtime::spawn(async move {
            let found = runtime::background(refresh).await;
            let _ = this.update(|this| {
                if refresh_number != this.refreshes_asked {
                    return;
                }
                if let Some(model) = this.project_model_mut() {
                    model.take_refresh(found);
                }
                this.changed();
            });
        })
        .detach();
    }

    /// Whether `path` is a file the explorer lists and that is still there: a change
    /// of its name is one of its contents, as when a save replaces the file.
    fn lists_file(&self, path: &Path) -> bool {
        path.is_file() && self.explorer.as_ref().is_some_and(|root| explorer::ancestors_of(root, &explorer::file_id(path), &mut Vec::new()))
    }

    /// Scan the project's files again in the background; the explorer shows the
    /// new scan once it arrives, unless a newer one was asked for meanwhile.
    pub fn rescan_tree(&mut self) {
        let Some(project) = &self.project else {
            return;
        };
        let scanner = project.model().scanner();
        let markers = project.markers.clone();
        let task = runtime::background(move || {
            let scan = scanner();
            let mut catalog = crate::plugin::discovery::Catalog::new();
            markers.collect(&scan.root, &mut catalog, &scan.ignored_files);
            (scan, catalog)
        });
        self.scanning = true;
        self.scans_asked += 1;
        let scan_number = self.scans_asked;
        let this = self.this.clone();
        runtime::spawn(async move {
            let (scan, catalog) = task.await;
            let _ = this.update(|this| {
                if scan_number != this.scans_asked {
                    return;
                }
                *this.ignored_dirs.lock().unwrap_or_else(|e| e.into_inner()) = scan.ignored;
                this.rows_revision += 1;
                this.scanning = false;
                this.catalog = catalog;
                this.ignored_files = scan.ignored_files;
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
        s == ".git" || s == "node_modules" || names.iter().any(|name| s.eq_ignore_ascii_case(name))
    })
}

#[cfg(test)]
mod tests {
    use std::time::{Duration, Instant};

    use crate::project::Project;
    use crate::runtime;
    use crate::workspace::WorkspaceState as _;
    use crate::workspace::test_support::{SampleProject, scratch_dir, workspace};

    #[test]
    fn a_scan_that_arrives_late_does_not_replace_a_newer_one() {
        let dir = scratch_dir("late-scan");
        let (release, held) = std::sync::mpsc::channel();
        let workspace = workspace();
        workspace.update(|w| {
            w.project = Some(Project::new("sample", Box::new(SampleProject::new(&dir, Some(held)))));
            w.rescan_tree();
            w.rescan_tree();
        });
        runtime::block_on(async {
            let started = Instant::now();
            while workspace.read().explorer().is_none() {
                assert!(started.elapsed() < Duration::from_secs(4), "the newer scan did not arrive");
                runtime::sleep(Duration::from_millis(1)).await;
            }
            assert_eq!(workspace.read().explorer().unwrap().label, "new");
            release.send(()).unwrap();
            runtime::sleep(Duration::from_millis(100)).await;
            assert_eq!(workspace.read().explorer().unwrap().label, "new");
        });
    }
}
