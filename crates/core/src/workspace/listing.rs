//! The project's files as the explorer lists them: scanned as a whole, or a small
//! structural change of a folder's reconciled. A plugin with a logical tree (e.g. a
//! solution) owns its entire scan.

use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use super::Workspace;
use crate::explorer::{self, Node, NodeKind, kind_of};
use crate::plugin::Scan;
use crate::plugin::discovery::{Catalog, Markers, excluded};
use crate::{git, paths, runtime};

/// Folders whose changes the watcher ignores besides build output: those git
/// ignores, as the project's scans say. The explorer's scans keep it up to date.
pub(super) type IgnoredDirs = Arc<Mutex<Vec<PathBuf>>>;

/// The last scan of the project's files, and the one under way.
#[derive(Default)]
pub(super) struct Listing {
    /// `None` until the first scan arrives.
    pub(super) tree: Option<Node>,
    /// The projects found in the folders of the tree.
    pub(super) catalog: Catalog,
    /// Files listed but excluded from discovery by Git.
    ignored_files: HashSet<PathBuf>,
    /// What the watcher ignores besides build output.
    pub(super) ignored_dirs: IgnoredDirs,
    /// How many times the tree changed.
    pub(super) revision: u64,
    /// Whether a scan was asked for that has not arrived.
    scanning: bool,
    /// How many scans were asked for: only the last one asked shows, however late the
    /// earlier ones arrive.
    asked: u64,
}

impl Listing {
    /// Whether `path` is a file of the tree.
    pub(super) fn lists(&self, path: &Path) -> bool {
        self.tree.as_ref().is_some_and(|root| explorer::ancestors_of(root, &explorer::file_id(path), &mut Vec::new()))
    }

    /// A scan starts; returns its number, for [`Self::arrives`].
    fn ask(&mut self) -> u64 {
        self.scanning = true;
        self.asked += 1;
        self.asked
    }

    /// Scan `number` arrived; whether it is the last one asked for, to be taken.
    fn arrives(&mut self, number: u64) -> bool {
        if number != self.asked {
            return false;
        }
        self.scanning = false;
        true
    }

    /// Show `scan`, with the projects `catalog` found in it.
    fn replace(&mut self, scan: Scan, catalog: Catalog) {
        *self.ignored_dirs.lock().unwrap_or_else(|e| e.into_inner()) = scan.ignored;
        self.catalog = catalog;
        self.ignored_files = scan.ignored_files;
        self.tree = Some(scan.root);
        self.revision += 1;
    }

    /// Bring the paths of `changes` in the folder `root` up to date; `false` when the
    /// tree cannot take one of them, and has to be scanned again.
    fn reconcile(&mut self, changes: Vec<Change>, found: Ignored, root: &Path, markers: &Markers) -> bool {
        let Some(tree) = self.tree.as_mut() else {
            return false;
        };
        self.ignored_files.retain(|p| !changes.iter().any(|change| p.starts_with(&change.path)));
        self.ignored_files.extend(found.files);
        for change in changes {
            if !change.apply(tree, root, markers, &mut self.catalog, &self.ignored_files) {
                return false;
            }
        }
        let mut skip = self.ignored_dirs.lock().unwrap_or_else(|e| e.into_inner());
        for path in found.dirs {
            if !skip.contains(&path) {
                skip.push(path);
            }
        }
        self.revision += 1;
        true
    }
}

/// What git ignores among the paths that changed.
struct Ignored {
    dirs: Vec<PathBuf>,
    files: HashSet<PathBuf>,
}

/// One of the paths that changed, as it is on the disk now.
struct Change {
    path: PathBuf,
    entry: Option<Node>,
    catalog: Catalog,
}

impl Workspace {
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
            let mut catalog = Catalog::new();
            markers.collect(&scan.root, &mut catalog, &scan.ignored_files);
            (scan, catalog)
        });
        let number = self.listing.ask();
        let this = self.this.clone();
        runtime::spawn(async move {
            let (scan, catalog) = task.await;
            let _ = this.update(|this| {
                if this.listing.arrives(number) {
                    this.listing.replace(scan, catalog);
                    this.rows_revision += 1;
                    this.changed();
                }
            });
        })
        .detach();
    }

    /// List `paths`, which were created, removed or renamed, as they are now.
    pub(super) fn refresh_paths(&mut self, paths: &[&Path]) {
        let Some(project) = &self.project else {
            return;
        };
        let root = project.dir().to_owned();
        // Never supersede a pending scan with a patch that assumes its results.
        if self.listing.scanning || paths.len() > 128 || self.listing.tree.as_ref().is_none_or(|tree| tree.id != explorer::dir_id(&root))
            || paths.iter().any(|p| p.file_name().is_none_or(|n| n == ".gitignore") || !p.starts_with(&root) || *p == root)
        {
            self.rescan_tree();
            return;
        }

        let mut changed = Vec::<PathBuf>::new();
        let mut sorted = paths.to_vec();
        sorted.sort_unstable();
        for path in sorted {
            if changed.last().is_none_or(|parent| !path.starts_with(parent)) {
                changed.push(path.to_owned());
            }
        }
        let markers = project.markers.clone();
        let skip = self.listing.ignored_dirs.lock().unwrap_or_else(|e| e.into_inner()).clone();
        let dir = root.clone();
        let index = markers.clone();
        let task = runtime::background(move || {
            let (dirs, files) = git::ignored_under(&dir, &changed);
            let skip = skip.into_iter().chain(dirs.iter().cloned()).collect();
            let changes: Vec<_> = changed.into_iter().map(|path| Change::read(path, &dir, &skip, &index, &files)).collect();
            (changes, Ignored { dirs, files })
        });
        let number = self.listing.ask();
        let this = self.this.clone();
        runtime::spawn(async move {
            let (changes, ignored) = task.await;
            let _ = this.update(|this| {
                if !this.listing.arrives(number) {
                    return;
                }
                if !this.listing.reconcile(changes, ignored, &root, &markers) {
                    this.rescan_tree();
                    return;
                }
                this.rows_revision += 1;
                this.changed();
            });
        })
        .detach();
    }
}

impl Change {
    fn read(path: PathBuf, root: &Path, skip: &HashSet<PathBuf>, markers: &Markers, files: &HashSet<PathBuf>) -> Self {
        let mut catalog = Catalog::default();
        let label = paths::file_name(&path);
        let entry = if skip.iter().any(|p| path.starts_with(p)) {
            None
        } else {
            path.symlink_metadata().ok().and_then(|meta| {
                if !meta.is_dir() {
                    return Some(Node { id: explorer::file_id(&path), label, children: Vec::new() });
                }
                if label == ".git" || label == "node_modules" {
                    return None;
                }
                let node = explorer::scan_folder(&path, skip);
                if discoverable(root, &path) {
                    markers.collect(&node, &mut catalog, files);
                }
                Some(node)
            })
        };
        Self { path, entry, catalog }
    }

    fn apply(self, tree: &mut Node, root: &Path, markers: &Markers, catalog: &mut Catalog, files: &HashSet<PathBuf>) -> bool {
        let parent = self.path.parent().unwrap();
        let mut dir = tree;
        for part in parent.strip_prefix(root).unwrap() {
            let Some(child) = dir.children.iter_mut().find(|n| n.label == part.to_string_lossy() && kind_of(&n.id) == NodeKind::Folder) else {
                return false;
            };
            dir = child;
        }
        let name = paths::file_name(&self.path);
        if let Some(ix) = dir.children.iter().position(|n| n.label == name) {
            let old = dir.children.remove(ix);
            if kind_of(&old.id) == NodeKind::Folder {
                catalog.retain(|id, _| !explorer::folder_of(id).is_some_and(|path| path.starts_with(&self.path)));
            }
        }
        if let Some(entry) = self.entry {
            let key = |n: &Node| (kind_of(&n.id) == NodeKind::File, n.label.to_lowercase());
            let wanted = key(&entry);
            let ix = dir.children.partition_point(|n| key(n) < wanted);
            dir.children.insert(ix, entry);
            catalog.extend(self.catalog);
        }
        if discoverable(root, parent) {
            markers.update(dir, catalog, files);
        }
        true
    }
}

fn discoverable(root: &Path, path: &Path) -> bool {
    !path.strip_prefix(root).unwrap().iter().any(|part| excluded(&part.to_string_lossy()))
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::time::{Duration, Instant};

    use super::*;
    use crate::plugin::{FOLDER_KIND, FolderProject, Marker};
    use crate::project::Project;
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

    #[test]
    fn a_folder_discovers_nested_projects_and_reconciles_only_changed_paths() {
        let root = crate::paths::canonical(&scratch_dir("catalog")).unwrap();
        let web = root.join("web");
        let api = web.join("api");
        fs::create_dir_all(&api).unwrap();
        for path in ["web/package.json", "web/api/Test.SLNX", "web/api/go.mod", "web/api/go.work"] {
            fs::write(root.join(path), "not parsed").unwrap();
        }
        for path in ["web/node_modules/lib", "web/target/tmp", "web/vendor/lib"] {
            fs::create_dir_all(root.join(path)).unwrap();
            fs::write(root.join(path).join("package.json"), "{}").unwrap();
        }
        let mut markers = Markers::default();
        markers.register("nodejs", &[Marker::Name("package.json")]);
        markers.register("dotnet", &[Marker::Extension("slnx")]);
        markers.register("go", &[Marker::Name("go.mod"), Marker::Name("go.work")]);
        let mut project = Project::new(FOLDER_KIND, Box::new(FolderProject::open(&root).unwrap()));
        project.markers = markers.into();
        let ws = workspace();
        let wait = || runtime::block_on(async {
            let start = Instant::now();
            while ws.read().listing.scanning {
                assert!(start.elapsed() < Duration::from_secs(5));
                runtime::sleep(Duration::from_millis(5)).await;
            }
        });
        ws.update(|w| {
            w.project = Some(project);
            w.rescan_tree();
        });
        wait();
        assert_eq!(ws.read().listing.catalog.len(), 2);
        let info = ws.read().row_info(&explorer::dir_id(&api));
        assert_eq!(info.projects.len(), 2);
        assert!(info.projects.iter().any(|p| p.kind == "dotnet" && p.open_file));
        assert_eq!(info.actions.len(), 2);

        // No watcher here. An unrelated change must stay invisible until Refresh.
        fs::write(root.join("go.mod"), "").unwrap();
        let moved = root.join("moved");
        fs::rename(&api, &moved).unwrap();
        ws.update(|w| w.refresh_paths(&[&api, &moved, &moved.join("go.mod")]));
        wait();
        assert_eq!(ws.read().listing.catalog.len(), 2);
        assert!(ws.read().row_info(&explorer::dir_id(&api)).projects.is_empty());
        assert_eq!(ws.read().row_info(&explorer::dir_id(&moved)).projects.len(), 2);

        let file = web.join("package.json");
        fs::remove_file(&file).unwrap();
        ws.update(|w| w.refresh_paths(&[&file]));
        wait();
        assert_eq!(ws.read().listing.catalog.len(), 1);
        fs::write(&file, "{}").unwrap();
        ws.update(|w| w.refresh_paths(&[&file]));
        wait();
        assert_eq!(ws.read().listing.catalog.len(), 2);
        ws.update(|w| w.rescan_tree());
        wait();
        assert_eq!(ws.read().listing.catalog.len(), 3);
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn registered_markers_follow_disk_changes_and_git_ignores() {
        use crate::plugin::{Plugins, fixture::{KIND, MARKER, NotebookPlugin}};

        let root = crate::paths::canonical(&scratch_dir("watched-catalog")).unwrap();
        assert!(std::process::Command::new("git").args(["init", "-q"]).current_dir(&root).status().unwrap().success());
        let child = root.join("child");
        let file = child.join(MARKER);
        fs::create_dir(&child).unwrap();
        fs::write(&file, "").unwrap();
        fs::create_dir(root.join("ignored")).unwrap();
        fs::write(root.join("ignored").join(MARKER), "").unwrap();
        fs::write(root.join(".gitignore"), "ignored/\nchild/notebook.txt\n").unwrap();
        let plugins = Plugins::new(vec![Box::new(NotebookPlugin)], Vec::new());
        let project = plugins.open(&root, FOLDER_KIND).unwrap();
        let ws = workspace();
        ws.update(|w| {
            w.watch(&project);
            w.project = Some(project);
            w.rescan_tree();
        });
        let wait = |count| runtime::block_on(async {
            let start = Instant::now();
            while ws.read().listing.tree.is_none() || ws.read().listing.scanning || ws.read().listing.catalog.len() != count {
                assert!(start.elapsed() < Duration::from_secs(5), "wanted {count} projects, got {:?}", ws.read().listing.catalog);
                runtime::sleep(Duration::from_millis(10)).await;
            }
        });
        wait(0);
        fs::write(root.join(".gitignore"), "ignored/\n").unwrap();
        wait(1);
        assert_eq!(ws.read().discovered(&explorer::dir_id(&child))[0].kind, KIND);
        fs::remove_file(&file).unwrap();
        wait(0);
        fs::write(&file, "").unwrap();
        wait(1);
        drop(ws);
        fs::remove_dir_all(root).unwrap();
    }
}
