//! Replacing an open project with its counterpart in a registered Git worktree.

use std::path::{Path, PathBuf};

use gpui_kit::{Context, Window};

use super::{Project, Shell};
use crate::paths;
use crate::workspace::RunState;
use crate::{git, project};

pub(super) struct WorktreeSwitch {
    pub(super) index: usize,
    pub(super) previous_path: PathBuf,
    pub(super) worktree: PathBuf,
    pub(super) changed: bool,
    pub(super) reused_existing: bool,
}

struct Target {
    path: PathBuf,
    worktree: PathBuf,
}

/// Only registered worktrees of the source repository qualify; the project keeps its relative location.
fn target(source: &Path, worktree: &Path) -> anyhow::Result<Target> {
    let dir = if source.is_dir() { source } else { source.parent().unwrap_or(source) };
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

impl Shell {
    /// Replace the source row, or merge into an already-open target, after validating everything.
    pub(super) fn switch_project_worktree(&mut self, source: usize, worktree: &Path, window: &mut Window, cx: &mut Context<Self>) -> anyhow::Result<WorktreeSwitch> {
        let previous_path = self.projects[source].path.clone();
        let target = target(&previous_path, worktree)?;
        if paths::same_path(&previous_path, &target.path) {
            self.loaded_workspace(source, window, cx)?;
            self.activate(source, window, cx);
            return Ok(WorktreeSwitch { index: source, previous_path, worktree: target.worktree, changed: false, reused_existing: true });
        }
        if let Some(workspace) = &self.projects[source].workspace {
            let workspace = workspace.read(cx);
            anyhow::ensure!(workspace.dirty_count() == 0, "Save or discard this project's unsaved files before switching worktrees");
            anyhow::ensure!(workspace.run_state() == RunState::Idle, "Stop this project's build or running apps before switching worktrees");
        }
        let existing = self.projects.iter().position(|project| paths::same_path(&project.path, &target.path));
        let index = if let Some(existing) = existing {
            self.loaded_workspace(existing, window, cx)?;
            let old = self.projects.remove(source);
            if let Some(workspace) = old.workspace {
                workspace.update(cx, |workspace, cx| workspace.shutdown(cx));
            }
            self.active = self.active.and_then(|active| {
                if active == source {
                    None
                } else {
                    Some(active - usize::from(active > source))
                }
            });
            existing - usize::from(existing > source)
        } else {
            let kind = self.projects[source].kind;
            let opened = project::Project::open(&target.path, kind)?;
            let replacement = Project::new(opened.path().to_path_buf(), kind);
            let old = std::mem::replace(&mut self.projects[source], replacement);
            if let Some(workspace) = old.workspace {
                workspace.update(cx, |workspace, cx| workspace.shutdown(cx));
            }
            self.attach(source, opened, window, cx);
            source
        };
        self.activate(index, window, cx);
        Ok(WorktreeSwitch { index, previous_path, worktree: target.worktree, changed: true, reused_existing: existing.is_some() })
    }
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::path::{Path, PathBuf};
    use std::process::Command;

    use super::target;
    use crate::paths;

    struct Repository {
        base: PathBuf,
        main: PathBuf,
        feature: PathBuf,
    }

    fn run(dir: &Path, args: &[&str]) {
        let output = Command::new("git").arg("-C").arg(dir).args(args).output().unwrap();
        assert!(output.status.success(), "git {args:?}: {}", String::from_utf8_lossy(&output.stderr));
    }

    impl Repository {
        fn new() -> Self {
            let nonce = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos();
            let base = std::env::temp_dir().join(format!("code-code-switch-worktree-{}-{nonce}", std::process::id()));
            let main = base.join("main");
            let feature = base.join("feature");
            fs::create_dir_all(main.join("src")).unwrap();
            fs::write(main.join("src").join("App.slnx"), "<Solution />").unwrap();
            run(&main, &["init", "-q", "-b", "main"]);
            run(&main, &["add", "."]);
            run(&main, &["-c", "user.name=test", "-c", "user.email=test@example.invalid", "commit", "-q", "-m", "fixture"]);
            run(&main, &["worktree", "add", "-q", "-b", "feature", feature.to_str().unwrap()]);
            Self {
                base: paths::canonical(&base).unwrap(),
                main: paths::canonical(&main).unwrap(),
                feature: paths::canonical(&feature).unwrap(),
            }
        }
    }

    impl Drop for Repository {
        fn drop(&mut self) {
            let temp = paths::canonical(&std::env::temp_dir()).unwrap();
            assert!(self.base.starts_with(&temp) && self.base != temp);
            let _ = fs::remove_dir_all(&self.base);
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
        let foreign = repo.base.join("foreign");
        fs::create_dir_all(&foreign).unwrap();
        assert!(target(&source, &foreign).is_err());
        assert!(target(&source, &repo.feature.join("src")).is_err());
        fs::remove_file(repo.feature.join("src").join("App.slnx")).unwrap();
        assert!(target(&source, &repo.feature).is_err());
        assert_eq!(fs::read_to_string(source).unwrap(), "<Solution />");
    }
}
