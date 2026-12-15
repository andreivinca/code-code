//! The project's git repository: its changes and reverting them, its branches and
//! switching them.

use std::path::Path;

use code_code_core::paths::same_path;
use code_code_core::runtime::{self, Model};
use code_code_core::workspace::{Command, Reply, WorkspaceState as _};
use code_code_core::{Ide, git};
use serde_json::{Value, json};

use super::{AGENTS, resolve};
use crate::ToolArgs;
use crate::reports;

/// The working tree's changes, as the Source Control panel lists them, with their diffs when asked.
pub(super) async fn get_git_changes(ide: &Model<Ide>, args: &ToolArgs) -> anyhow::Result<Value> {
    let workspace = resolve(ide, args)?;
    let with_diffs = args.boolean("diff", false)?;
    let request = workspace.update(|w| w.apply(*AGENTS, Command::GitChanges));
    let Reply::Changes(changes) = request.await? else {
        anyhow::bail!("Git changes answered something else");
    };
    let Some(repo) = changes else {
        return Ok(json!({ "repository": null }));
    };
    let diffs = match with_diffs {
        true => {
            let (root, changes) = (repo.root.clone(), repo.changes.clone());
            runtime::background(move || changes.iter().map(|change| git::diff(&root, change)).collect()).await
        }
        false => Vec::new(),
    };
    let changes: Vec<Value> = repo
        .changes
        .iter()
        .enumerate()
        .map(|(ix, change)| {
            let mut entry = json!({ "path": change.path, "relative_path": change.rel, "kind": reports::change_kind_name(change.kind) });
            if let Some(diff) = diffs.get(ix) {
                entry["diff"] = json!(diff);
            }
            entry
        })
        .collect();
    Ok(json!({ "repository": repo.root, "changes": changes }))
}

/// Undo the changes of the files `paths` names, as Revert in the Changes panel does;
/// returns the changes left.
pub(super) async fn revert_git_changes(ide: &Model<Ide>, args: &ToolArgs) -> anyhow::Result<Value> {
    let workspace = resolve(ide, args)?;
    let paths: Vec<String> = match args.value("paths") {
        Some(Value::Array(paths)) => paths.iter().filter_map(Value::as_str).map(str::to_string).collect(),
        _ => anyhow::bail!("paths must be a list of changed files"),
    };
    let request = workspace.update(|w| w.apply(*AGENTS, Command::GitChanges));
    let Reply::Changes(Some(repo)) = request.await? else {
        anyhow::bail!("The project is not in a git repository");
    };
    let changes = paths
        .iter()
        .map(|path| {
            repo.changes
                .iter()
                .find(|change| change.rel == path.replace('\\', "/") || same_path(&change.path, Path::new(path)))
                .cloned()
                .ok_or_else(|| anyhow::anyhow!("{path} has no change; get_git_changes lists the changed files"))
        })
        .collect::<anyhow::Result<Vec<_>>>()?;
    let revert = workspace.update(|w| w.apply(*AGENTS, Command::RevertGitChanges { changes }));
    revert.await?;
    get_git_changes(ide, args).await
}

pub(super) async fn list_branches(ide: &Model<Ide>, args: &ToolArgs) -> anyhow::Result<Value> {
    let workspace = resolve(ide, args)?;
    let request = workspace.update(|w| w.apply(*AGENTS, Command::GitBranches));
    let Reply::Branches(branches) = request.await? else {
        anyhow::bail!("Git branches answered something else");
    };
    let Some(repo) = branches else {
        return Ok(json!({ "repository": null }));
    };
    let worktrees: Vec<Value> = repo.worktrees.iter().map(|w| json!({ "path": w.path, "branch": w.branch })).collect();
    Ok(json!({
        "repository": repo.root,
        "current": workspace.read().branch(),
        "branches": repo.branches,
        "worktrees": worktrees,
    }))
}

/// `git switch` the project's checkout to another branch, as the branch menu does.
pub(super) async fn switch_branch(ide: &Model<Ide>, args: &ToolArgs) -> anyhow::Result<Value> {
    let workspace = resolve(ide, args)?;
    let branch = args.required_text("branch")?.to_string();
    let unsaved = workspace.read().dirty_count();
    anyhow::ensure!(unsaved == 0, "{unsaved} file(s) have unsaved changes: save or close them before switching branches");
    let switch = workspace.update(|w| w.switch_branch(branch));
    switch.await?;
    Ok(json!({ "branch": workspace.read().branch() }))
}
