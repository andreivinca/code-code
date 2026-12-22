//! Replacing an open project with its counterpart in a registered Git worktree.

use std::path::{Path, PathBuf};

use super::{Ide, ProjectEntry};
use crate::paths;
use crate::workspace::{RunState, WorkspaceState as _};
use crate::git;

pub struct WorktreeSwitch {
    pub index: usize,
    pub previous_path: PathBuf,
    pub worktree: PathBuf,
    pub changed: bool,
    pub reused_existing: bool,
}

struct Target {
    path: PathBuf,
    worktree: PathBuf,
}

/// Only registered worktrees of the source repository qualify; the project keeps its relative location.
fn target(source: &Path, worktree: &Path) -> anyhow::Result<Target> {
    let dir = paths::folder_of(source);
    let root = git::repo_root(dir).ok_or_else(|| anyhow::anyhow!("{} is not in a Git repository", dir.display()))?;
    let worktree = paths::canonical(worktree).filter(|path| path.is_dir())
        .ok_or_else(|| anyhow::anyhow!("No worktree directory: {}", worktree.display()))?;
    anyhow::ensure!(
        git::worktrees(&root).iter().any(|registered| paths::same_path(&registered.path, &worktree)),
        "{} is not a registered worktree of this project's repository; use list_worktrees", worktree.display()
    );
    let path = git::same_file_in_worktree(source, &worktree)
        .and_then(|path| paths::canonical(&path))
        .ok_or_else(|| anyhow::anyhow!("The counterpart of {} does not exist in {}", source.display(), worktree.display()))?;
    Ok(Target { path, worktree })
}

/// The counterpart of the project at `source` in `worktree`, a registered worktree of
/// its repository.
pub(super) fn counterpart(source: &Path, worktree: &Path) -> anyhow::Result<PathBuf> {
    Ok(target(source, worktree)?.path)
}

impl Ide {
    /// Replace the source row, or merge into an already-open target, after validating everything.
    pub fn switch_project_worktree(&mut self, source: usize, worktree: &Path) -> anyhow::Result<WorktreeSwitch> {
        anyhow::ensure!(source < self.projects.len(), "No project {source}");
        anyhow::ensure!(
            self.projects[source].registry.is_empty(),
            "Threads of {} work in workspaces of their own: switching its worktree would leave them without their project",
            self.projects[source].name
        );
        let previous_path = self.projects[source].path.clone();
        let target = target(&previous_path, worktree)?;
        if let Some(owner) = self.checkout_owner(&target.path) {
            anyhow::bail!("{} is open as a thread's workspace of {owner}: one file has one writer", target.path.display());
        }
        if paths::same_path(&previous_path, &target.path) {
            self.activate(source)?;
            return Ok(WorktreeSwitch { index: source, previous_path, worktree: target.worktree, changed: false, reused_existing: true });
        }
        if let Some(workspace) = &self.projects[source].workspace {
            let workspace = workspace.read();
            anyhow::ensure!(workspace.dirty_count() == 0, "Save or discard this project's unsaved files before switching worktrees");
            anyhow::ensure!(workspace.run_state() == RunState::Idle, "Stop this project's build or running apps before switching worktrees");
        }
        let existing = self.index_here(&target.path);
        let index = if let Some(existing) = existing {
            self.loaded_workspace(existing)?;
            self.detach_project(source);
            existing - usize::from(existing > source)
        } else {
            let kind = self.projects[source].kind.clone();
            let opened = self.plugins.open(&target.path, &kind)?;
            let replacement = ProjectEntry::new(opened.path().to_path_buf(), &kind, self.plugins.works_in_files(&kind));
            std::mem::replace(&mut self.projects[source], replacement).shutdown();
            self.attach(source, opened);
            source
        };
        self.activate(index)?;
        Ok(WorktreeSwitch { index, previous_path, worktree: target.worktree, changed: true, reused_existing: existing.is_some() })
    }
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::path::{Path, PathBuf};

    use super::target;
    use crate::ide::Ide;
    use crate::paths;
    use crate::plugin::Plugins;
    use crate::testing::{RemoteStub, Scratch, git};

    struct Repository {
        base: Scratch,
        main: PathBuf,
        feature: PathBuf,
    }

    impl Repository {
        fn new() -> Self {
            let base = Scratch::new("switch-worktree");
            let (main, feature) = (base.0.join("main"), base.0.join("feature"));
            fs::create_dir_all(main.join("src")).unwrap();
            fs::write(main.join("src").join("App.slnx"), "<Solution />").unwrap();
            git(&main, &["init", "-q", "-b", "main"]);
            git(&main, &["add", "."]);
            git(&main, &["commit", "-q", "-m", "fixture"]);
            git(&main, &["worktree", "add", "-q", "-b", "feature", feature.to_str().unwrap()]);
            Self { base, main, feature }
        }
    }

    #[test]
    fn maps_the_same_solution_or_folder_in_a_registered_worktree() {
        let repo = Repository::new();
        let source = repo.main.join("src").join("App.slnx");
        let slashes = repo.feature.to_string_lossy().replace('\\', "/");
        let mapped = target(&source, Path::new(&slashes)).unwrap();
        assert!(paths::same_path(&mapped.path, &repo.feature.join("src").join("App.slnx")));
        assert!(paths::same_path(&mapped.worktree, &repo.feature));
        let mapped = target(&repo.main.join("src"), &repo.feature).unwrap();
        assert!(paths::same_path(&mapped.path, &repo.feature.join("src")));
        let unchanged = target(&source, &repo.main).unwrap();
        assert!(paths::same_path(&unchanged.path, &source));
    }

    #[test]
    fn rejects_foreign_directories_and_missing_counterparts_without_modifying_the_source() {
        let repo = Repository::new();
        let source = repo.main.join("src").join("App.slnx");
        let foreign = repo.base.0.join("foreign");
        fs::create_dir_all(&foreign).unwrap();
        assert!(target(&source, &foreign).is_err());
        assert!(target(&source, &repo.feature.join("src")).is_err());
        fs::remove_file(repo.feature.join("src").join("App.slnx")).unwrap();
        assert!(target(&source, &repo.feature).is_err());
        assert_eq!(fs::read_to_string(source).unwrap(), "<Solution />");
    }

    #[test]
    fn a_project_of_another_machine_at_the_same_path_is_not_the_worktree_to_show() {
        let repo = Repository::new();
        let ide = Ide::in_memory(Plugins::new(Vec::new(), Vec::new()));
        let feature = repo.feature.join("src");
        ide.update(|ide| {
            ide.open_project(repo.main.join("src")).unwrap();
            ide.add_remote_projects("remote", vec![RemoteStub::project("workpc", &feature.to_string_lossy())]).unwrap();
            let switch = ide.switch_project_worktree(0, &repo.feature).unwrap();
            assert_eq!((switch.index, switch.changed, switch.reused_existing), (0, true, false));
            assert!(ide.projects()[0].is(None, &feature) && ide.projects()[1].is(Some("workpc"), &feature));
        });
    }
}
