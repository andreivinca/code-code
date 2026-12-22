//! Reconcile small structural changes in a filesystem Explorer. A plugin
//! with a logical tree (e.g. a solution) still owns its entire scan.
use std::collections::HashSet;
use std::path::{Path, PathBuf};

use super::Workspace;
use crate::explorer::{self, Node, NodeKind, kind_of};
use crate::plugin::discovery::{Catalog, Markers, excluded};
use crate::{git, paths, runtime};

struct Change {
    path: PathBuf,
    entry: Option<Node>,
    catalog: Catalog,
}

impl Workspace {
    pub(super) fn refresh_paths(&mut self, paths: &[&Path]) {
        let Some(project) = &self.project else {
            return;
        };
        let root = project.dir().to_owned();
        // Never supersede a pending scan with a patch that assumes its results.
        if self.scanning || paths.len() > 128 || self.explorer.as_ref().is_none_or(|tree| tree.id != explorer::dir_id(&root))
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
        let skip = self.ignored_dirs.lock().unwrap_or_else(|e| e.into_inner()).clone();
        let dir = root.clone();
        let index = markers.clone();
        let task = runtime::background(move || {
            let (ignored, files) = git::ignored_under(&dir, &changed);
            let skip = skip.into_iter().chain(ignored.iter().cloned()).collect();
            let changes: Vec<_> = changed.into_iter().map(|path| Change::read(path, &dir, &skip, &index, &files)).collect();
            (changes, ignored, files)
        });
        self.scanning = true;
        self.scans_asked += 1;
        let number = self.scans_asked;
        let this = self.this.clone();
        runtime::spawn(async move {
            let (changes, ignored, files) = task.await;
            let _ = this.update(|w| {
                if number != w.scans_asked {
                    return;
                }
                w.scanning = false;
                let Some(tree) = w.explorer.as_mut() else {
                    return;
                };
                w.ignored_files.retain(|p| !changes.iter().any(|change| p.starts_with(&change.path)));
                w.ignored_files.extend(files);
                for change in changes {
                    if !change.apply(tree, &root, &markers, &mut w.catalog, &w.ignored_files) {
                        w.rescan_tree();
                        return;
                    }
                }
                let mut skip = w.ignored_dirs.lock().unwrap_or_else(|e| e.into_inner());
                for path in ignored {
                    if !skip.contains(&path) {
                        skip.push(path);
                    }
                }
                drop(skip);
                w.rows_revision += 1;
                w.explorer_revision += 1;
                w.changed();
            });
        }).detach();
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
    use crate::workspace::test_support::{scratch_dir, workspace};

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
            while ws.read().scanning {
                assert!(start.elapsed() < Duration::from_secs(5));
                runtime::sleep(Duration::from_millis(5)).await;
            }
        });
        ws.update(|w| {
            w.project = Some(project);
            w.rescan_tree();
        });
        wait();
        assert_eq!(ws.read().catalog.len(), 2);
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
        assert_eq!(ws.read().catalog.len(), 2);
        assert!(ws.read().row_info(&explorer::dir_id(&api)).projects.is_empty());
        assert_eq!(ws.read().row_info(&explorer::dir_id(&moved)).projects.len(), 2);

        let file = web.join("package.json");
        fs::remove_file(&file).unwrap();
        ws.update(|w| w.refresh_paths(&[&file]));
        wait();
        assert_eq!(ws.read().catalog.len(), 1);
        fs::write(&file, "{}").unwrap();
        ws.update(|w| w.refresh_paths(&[&file]));
        wait();
        assert_eq!(ws.read().catalog.len(), 2);
        ws.update(|w| w.rescan_tree());
        wait();
        assert_eq!(ws.read().catalog.len(), 3);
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
            while ws.read().explorer.is_none() || ws.read().scanning || ws.read().catalog.len() != count {
                assert!(start.elapsed() < Duration::from_secs(5), "wanted {count} projects, got {:?}", ws.read().catalog);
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
