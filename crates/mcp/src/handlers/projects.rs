//! The projects open in code-code: listing, opening, closing and switching worktrees.

use code_code_core::runtime::Model;
use code_code_core::workspace::WorkspaceState as _;
use code_code_core::{Ide, git, paths};
use serde_json::{Value, json};

use super::resolve;
use crate::ToolArgs;
use crate::reports;

pub(super) fn list_projects(ide: &Model<Ide>) -> Value {
    reports::projects_json(&ide.read())
}

pub(super) fn get_status(ide: &Model<Ide>, args: &ToolArgs) -> anyhow::Result<Value> {
    let workspace = resolve(ide, args)?;
    Ok(reports::status_json(&workspace.read()))
}

pub(super) fn open_project(ide: &Model<Ide>, args: &ToolArgs) -> anyhow::Result<Value> {
    let path = args.required_path("path")?;
    anyhow::ensure!(path.exists(), "No such file or folder: {}", path.display());
    ide.update(|ide| {
        let count = ide.projects().len();
        let ix = ide.open_project(path)?;
        let project = &ide.projects()[ix];
        Ok(json!({
            "project": project.name(),
            "path": project.path(),
            "branch": project.detail(),
            "action": if ide.projects().len() > count { "added" } else { "activated" },
            "hint": "Pass this path as `project` to build, start and the other tools.",
        }))
    })
}

pub(super) fn list_worktrees(ide: &Model<Ide>, args: &ToolArgs) -> anyhow::Result<Value> {
    let ide = ide.read();
    let ix = ide.project_index(args.text("project"))?;
    let dir = ide.projects()[ix].dir().to_path_buf();
    let root = git::repo_root(&dir).ok_or_else(|| anyhow::anyhow!("{} is not in a git repository", dir.display()))?;
    let worktrees: Vec<_> = git::worktrees(&root)
        .into_iter()
        .map(|w| {
            let open = ide.projects().iter().find(|p| paths::relative_to(p.path(), &w.path).is_some()).map(|p| p.path().to_path_buf());
            json!({
                "path": w.path,
                "branch": w.branch,
                "head": w.head,
                "open_as_project": open,
            })
        })
        .collect();
    Ok(json!({ "worktrees": worktrees }))
}

pub(super) fn switch_worktree(ide: &Model<Ide>, args: &ToolArgs) -> anyhow::Result<Value> {
    ide.update(|ide| {
        let source = ide.project_index(args.text("project"))?;
        let worktree = args.required_path("worktree")?;
        let switched = ide.switch_project_worktree(source, &worktree)?;
        let project = &ide.projects()[switched.index];
        Ok(json!({
            "mode": "replace",
            "changed": switched.changed,
            "reused_existing": switched.reused_existing,
            "previous_path": switched.previous_path,
            "worktree": switched.worktree,
            "project": project.name(),
            "path": project.path(),
            "branch": project.detail(),
            "hint": "Pass path as project in subsequent MCP calls.",
        }))
    })
}

/// Take a project out of the list, as its close button does; one with unsaved changes
/// only when the call says to discard them. A remote project goes on where it runs.
pub(super) fn close_project(ide: &Model<Ide>, args: &ToolArgs) -> anyhow::Result<Value> {
    let discard = args.boolean("discard", false)?;
    ide.update(|ide| {
        let ix = ide.project_index(args.text("project"))?;
        let project = &ide.projects()[ix];
        let path = project.path().to_path_buf();
        let unsaved = project.workspace().map_or(0, |w| w.read().dirty_count());
        anyhow::ensure!(discard || unsaved == 0, "{unsaved} file(s) have unsaved changes: save them first, or set discard");
        ide.close_project(ix)?;
        Ok(json!({ "closed": path, "projects": reports::projects_json(ide) }))
    })
}

/// Move a project to another place in the list, as dragging its row does.
pub(super) fn move_project(ide: &Model<Ide>, args: &ToolArgs) -> anyhow::Result<Value> {
    let to = args.number("to").and_then(|to| usize::try_from(to).ok()).ok_or_else(|| anyhow::anyhow!("`to` is required: a zero-based index in the list"))?;
    ide.update(|ide| {
        let ix = ide.project_index(args.text("project"))?;
        let count = ide.projects().len();
        anyhow::ensure!(to < count, "No index {to}; there are {count} projects");
        ide.move_project(ix, to);
        Ok(json!({ "moved": ide.projects()[to].path(), "to": to, "projects": reports::projects_json(ide) }))
    })
}

/// A remote plugin's tool; the machine or projects it finds join the list and show.
pub(super) async fn remote_plugin_tool(kind: &str, name: &str, ide: &Model<Ide>, args: &ToolArgs) -> anyhow::Result<Value> {
    let call = {
        let ide = ide.read();
        let plugin = ide.plugins().remotes().by_kind(kind).ok_or_else(|| anyhow::anyhow!("No remote plugin {kind}"))?;
        plugin.call_agent_tool(name, args.all().clone(), ide.events())
    };
    let reply = call.await?;
    if let Some(found) = reply.found {
        ide.update(|ide| ide.add_found(kind, found))?;
    }
    Ok(reply.value)
}

pub(super) fn list_machines(ide: &Model<Ide>) -> Value {
    reports::machines_json(&ide.read())
}

pub(super) fn remove_machine(ide: &Model<Ide>, args: &ToolArgs) -> anyhow::Result<Value> {
    let host = args.required_text("host")?;
    ide.update(|ide| ide.remove_machine(host))?;
    Ok(reports::machines_json(&ide.read()))
}
