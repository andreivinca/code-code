//! The Git checkouts of the workspaces loaded here. A branch switch of a checkout changes
//! the files of every workspace in it (the solutions of one folder, the threads sharing
//! the project's checkout), so it waits until none of them has unsaved documents, and
//! each of them reads its branch and files again once it is done, whoever switched: the
//! IDE, or a chat thread through the chat's host. Git run by another program is seen
//! only by each workspace's own watch of its branch.

use std::path::{Path, PathBuf};

use super::Ide;
use crate::runtime::{self, Model};
use crate::workspace::{Workspace, WorkspaceState as _};
use crate::{git, paths};

impl Ide {
    /// The workspaces loaded here whose project is in the Git checkout whose top folder
    /// is `root` (canonical).
    pub fn workspaces_of_checkout(&self, root: &Path) -> Vec<Model<Workspace>> {
        self.loaded_here()
            .into_iter()
            .filter(|workspace| {
                let dir = workspace.read().project().map(|project| paths::canonical_or_normalized(project.dir()));
                dir.is_some_and(|dir| dir.starts_with(root))
            })
            .collect()
    }

    /// Fail, naming them, when a workspace loaded here of the Git checkout whose top
    /// folder is `root` has unsaved documents, which a branch switch would change the
    /// files of.
    pub fn ensure_checkout_saved(&self, root: &Path) -> anyhow::Result<()> {
        let unsaved: Vec<String> = self
            .workspaces_of_checkout(root)
            .iter()
            .filter_map(|workspace| {
                let workspace = workspace.read();
                let dirty = workspace.dirty_count();
                (dirty > 0).then(|| format!("{} ({dirty})", workspace.project().map_or_else(String::new, |project| project.name().to_string())))
            })
            .collect();
        anyhow::ensure!(unsaved.is_empty(), "Save or discard the unsaved files of {} before switching the branch of {}", unsaved.join(", "), root.display());
        Ok(())
    }
}

/// The top folder of the Git checkout holding `folder`, canonical; `None` outside Git.
/// Git runs off the engine's thread.
pub async fn checkout_root(folder: PathBuf) -> Option<PathBuf> {
    runtime::background(move || git::repo_root(&folder).map(|root| paths::canonical_or_normalized(&root))).await
}

/// Have every workspace loaded in `ide` of the Git checkout whose top folder is `root`
/// read its branch and files again, after its branch was switched, but `switched`,
/// which switched it and read them already.
pub async fn checkout_switched(ide: &Model<Ide>, root: PathBuf, switched: Option<&Model<Workspace>>) {
    let dir = root.clone();
    let branch = runtime::background(move || git::current_branch(&dir)).await;
    let workspaces = ide.read().workspaces_of_checkout(&root);
    for workspace in workspaces {
        if Some(&workspace) != switched {
            workspace.update(|workspace| workspace.branch_switched(branch.clone()));
        }
    }
}

/// Switch the Git checkout of the project of `workspace`, loaded in `ide`, to `branch`,
/// as `git switch` does, once no workspace of that checkout has unsaved documents; each
/// of them reads its branch and files again.
pub async fn switch_checkout_branch(ide: &Model<Ide>, workspace: &Model<Workspace>, branch: String) -> anyhow::Result<()> {
    let dir = workspace.read().project().map(|project| project.dir().to_path_buf()).ok_or_else(|| anyhow::anyhow!("No project is open"))?;
    let root = checkout_root(dir).await.ok_or_else(|| anyhow::anyhow!("Not a git repository"))?;
    ide.read().ensure_checkout_saved(&root)?;
    let switching = workspace.update(|workspace| workspace.switch_branch(branch));
    switching.await?;
    checkout_switched(ide, root, Some(workspace)).await;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::switch_checkout_branch;
    use crate::ide::Ide;
    use crate::ide::thread_workspaces::tests::{edit, opened};
    use crate::plugin::Plugins;
    use crate::runtime;
    use crate::testing::{Scratch, git};
    use crate::workspace::WorkspaceState as _;

    #[test]
    fn a_checkout_switches_once_none_of_its_workspaces_has_unsaved_documents_and_all_follow() {
        let scratch = Scratch::new("checkout-switch");
        let repo = scratch.0.join("repo");
        for folder in ["app", "web"] {
            std::fs::create_dir_all(repo.join(folder)).unwrap();
            std::fs::write(repo.join(folder).join("lib.rs"), "fn main() {}\n").unwrap();
        }
        git(&repo, &["init", "-q", "-b", "main"]);
        git(&repo, &["add", "-A"]);
        git(&repo, &["commit", "-q", "-m", "first"]);
        git(&repo, &["branch", "release"]);
        let ide = Ide::in_memory(Plugins::new(Vec::new(), Vec::new()));
        let (app, _) = opened(&ide, &repo.join("app"));
        let (web, _) = opened(&ide, &repo.join("web"));
        let app = ide.update(|ide| ide.loaded_workspace(app)).unwrap();
        let web = ide.update(|ide| ide.loaded_workspace(web)).unwrap();

        runtime::block_on(switch_checkout_branch(&ide, &web, "release".into())).unwrap();
        assert_eq!(app.read().branch(), Some("release"), "the sibling read its branch again");
        assert_eq!(web.read().branch(), Some("release"));

        edit(&app, &repo.join("app").join("lib.rs"));
        let refused = runtime::block_on(switch_checkout_branch(&ide, &web, "main".into())).unwrap_err();
        assert!(format!("{refused:#}").contains("app (1)"), "{refused:#}");
        assert_eq!(web.read().branch(), Some("release"), "nothing switched");
    }
}
