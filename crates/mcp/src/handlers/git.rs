//! The project's git repository: its changes and reverting them, its branches and
//! switching them.

use std::path::Path;

use code_code_core::Ide;
use code_code_core::ide::switch_checkout_branch;
use code_code_core::paths::same_path;
use code_code_core::runtime::{self, Model};
use code_code_core::workspace::{Command, RepoChanges, Reply, Workspace, WorkspaceState as _};
use code_code_core::git;
use serde_json::{Value, json};

use super::{AGENTS, Target};
use crate::ToolArgs;

/// The working tree's changes, as the Source Control panel lists them, with their diffs
/// and the versions to revert them by when asked.
pub(super) async fn get_git_changes(target: &Target, args: &ToolArgs) -> anyhow::Result<Value> {
    let workspace = target.workspace()?;
    if args.boolean("count_only", false)? {
        return count_of(&workspace).await;
    }
    let with_diffs = args.boolean("diff", false)?;
    let with_versions = args.boolean("include_revert_versions", false)?;
    let context = args.value("context_lines").map(|value| {
        value.as_u64().and_then(|n| u16::try_from(n).ok()).ok_or_else(|| anyhow::anyhow!("context_lines must be an integer from 0 to 65535"))
    }).transpose()?;
    changes_of(&workspace, with_diffs, with_versions, args.string("path")?, context).await
}

/// How many files of the working tree of `workspace` are changed, without the changes.
async fn count_of(workspace: &Model<Workspace>) -> anyhow::Result<Value> {
    Ok(match read_changes(workspace).await? {
        Some(repo) => json!({ "repository": repo.root, "branch": workspace.read().branch(), "changed_files": repo.changes.len() }),
        None => json!({ "repository": null }),
    })
}

/// The changes git lists in the working tree of `workspace`; `None` outside a repository.
async fn read_changes(workspace: &Model<Workspace>) -> anyhow::Result<Option<RepoChanges>> {
    let request = workspace.update(|w| w.apply(*AGENTS, Command::GitChanges));
    let Reply::Changes(changes) = request.await? else {
        anyhow::bail!("Git changes answered something else");
    };
    Ok(changes)
}

/// The working tree's changes of `workspace`, with each one's diff and the version
/// to revert it by ([`git::revert_versions`]) when asked.
async fn changes_of(workspace: &Model<Workspace>, with_diffs: bool, with_versions: bool, path: Option<&str>, context: Option<u16>) -> anyhow::Result<Value> {
    let Some(mut repo) = read_changes(workspace).await? else {
        return Ok(json!({ "repository": null }));
    };
    if let Some(path) = path {
        repo.changes.retain(|change| change.path == Path::new(path));
    }
    let diffs = match with_diffs {
        true => {
            let (root, changes) = (repo.root.clone(), repo.changes.clone());
            runtime::background(move || changes.iter().map(|change| git::diff_with_context(&root, change, context)).collect()).await
        }
        false => Vec::new(),
    };
    let versions = match with_versions {
        true => {
            let (root, changes) = (repo.root.clone(), repo.changes.clone());
            runtime::background(move || git::revert_versions(&root, &changes)).await.map_err(anyhow::Error::msg)?
        }
        false => Vec::new(),
    };
    let changes: Vec<Value> = repo
        .changes
        .iter()
        .enumerate()
        .map(|(ix, change)| {
            let mut entry = json!({ "path": change.path, "relative_path": change.rel, "kind": change.kind.name() });
            if let Some(original) = &change.original {
                entry["original_relative_path"] = json!(original);
            }
            if let Some(diff) = diffs.get(ix) {
                if let Some(lines) = context {
                    entry["context_lines"] = json!(lines);
                }
                let shown = if path.is_some() {
                    git::diff_preview(diff)
                } else {
                    diff.as_str()
                };
                entry["diff"] = json!(shown);
                if shown.len() < diff.len() {
                    entry["diff_truncated"] = json!(true);
                }
            }
            match versions.get(ix) {
                Some(Ok(version)) => entry["revert_version"] = json!(version),
                Some(Err(why)) => entry["revert_unavailable"] = json!(why),
                None => {}
            }
            entry
        })
        .collect();
    Ok(json!({ "repository": repo.root, "branch": workspace.read().branch(), "changes": changes }))
}

/// Undo the changes of the files `paths` names, as Revert in the Changes panel does,
/// or those of `reviewed_changes` as long as none changed since their versions were
/// given; returns the changes left, with their versions for `reviewed_changes`.
pub(super) async fn revert_git_changes(target: &Target, args: &ToolArgs) -> anyhow::Result<Value> {
    let workspace = target.workspace()?;
    match (args.value("paths"), args.value("reviewed_changes")) {
        (Some(paths), None) => {
            revert_paths(&workspace, text_list(paths)?).await?;
            get_git_changes(target, args).await
        }
        (None, Some(reviewed)) => {
            let reviewed = reviewed_list(reviewed)?;
            let revert = workspace.update(|w| w.revert_reviewed(reviewed));
            revert.await?;
            changes_of(&workspace, false, true, None, None).await
        }
        _ => anyhow::bail!("Give either paths or reviewed_changes"),
    }
}

/// `value` as the list of `paths` it must be: changed files, each named once.
fn text_list(value: &Value) -> anyhow::Result<Vec<String>> {
    let Some(items) = value.as_array().filter(|items| !items.is_empty()) else {
        anyhow::bail!("paths must be a list of changed files");
    };
    let mut paths: Vec<String> = Vec::new();
    for item in items {
        let path = item.as_str().ok_or_else(|| anyhow::anyhow!("paths must be a list of changed files"))?;
        anyhow::ensure!(!paths.iter().any(|seen| seen == path), "{path} is in paths twice");
        paths.push(path.to_string());
    }
    Ok(paths)
}

/// `value` as the list of `reviewed_changes` it must be: each change's
/// `relative_path` and `revert_version`, as `get_git_changes` gave them, each
/// path once.
fn reviewed_list(value: &Value) -> anyhow::Result<Vec<git::Reviewed>> {
    const SHAPE: &str = "reviewed_changes must be a list of { relative_path, revert_version }, as get_git_changes gives them with include_revert_versions";
    let Some(items) = value.as_array().filter(|items| !items.is_empty()) else {
        anyhow::bail!(SHAPE);
    };
    let mut reviewed: Vec<(String, String)> = Vec::new();
    for item in items {
        let fields = item.as_object().filter(|fields| fields.len() == 2).ok_or_else(|| anyhow::anyhow!(SHAPE))?;
        let text = |key: &str| fields.get(key).and_then(Value::as_str).filter(|text| !text.is_empty()).map(str::to_string).ok_or_else(|| anyhow::anyhow!(SHAPE));
        let (rel, version) = (text("relative_path")?, text("revert_version")?);
        anyhow::ensure!(!reviewed.iter().any(|(seen, _)| *seen == rel), "{rel} is in reviewed_changes twice");
        reviewed.push((rel, version));
    }
    Ok(reviewed.into_iter().map(|(rel, version)| git::Reviewed::Version { rel, version }).collect())
}

/// `path` as git names a file of the repository: with `/` between folders, which
/// Windows also writes `\`; elsewhere `\` is part of a file's name.
fn repository_relative(path: &str) -> String {
    if cfg!(windows) {
        path.replace('\\', "/")
    } else {
        path.to_string()
    }
}

/// Undo the changes of the files `paths` names, found among the changes as they are now.
async fn revert_paths(workspace: &Model<Workspace>, paths: Vec<String>) -> anyhow::Result<()> {
    let request = workspace.update(|w| w.apply(*AGENTS, Command::GitChanges));
    let Reply::Changes(Some(repo)) = request.await? else {
        anyhow::bail!("The project is not in a git repository");
    };
    let changes = paths
        .iter()
        .map(|path| {
            let rel = repository_relative(path);
            let mut found = repo.changes.iter().filter(|change| change.rel == rel || same_path(&change.path, Path::new(path)));
            match (found.next(), found.next()) {
                (Some(change), None) => Ok(change.clone()),
                (Some(_), Some(_)) => anyhow::bail!("{path} names more than one change: revert_git_changes with reviewed_changes names each by its version"),
                (None, _) => anyhow::bail!("{path} has no change; get_git_changes lists the changed files"),
            }
        })
        .collect::<anyhow::Result<Vec<_>>>()?;
    let revert = workspace.update(|w| w.apply(*AGENTS, Command::RevertGitChanges { changes }));
    revert.await?;
    Ok(())
}

pub(super) async fn list_branches(target: &Target) -> anyhow::Result<Value> {
    let workspace = target.workspace()?;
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
pub(super) async fn switch_branch(ide: &Model<Ide>, target: &Target, args: &ToolArgs) -> anyhow::Result<Value> {
    let workspace = target.workspace()?;
    let branch = args.required_text("branch")?.to_string();
    switch_checkout_branch(ide, &workspace, branch).await?;
    Ok(json!({ "branch": workspace.read().branch() }))
}
