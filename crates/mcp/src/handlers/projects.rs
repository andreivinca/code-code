//! The projects open in code-code: listing, opening, closing and switching worktrees.

use code_code_core::runtime::Model;
use code_code_core::state::{ChangesLayout, ProjectsFilter};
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

/// Show or hide the window's right panel.
pub(super) fn set_right_panel_visibility(ide: &Model<Ide>, args: &ToolArgs) -> anyhow::Result<Value> {
    let visible = args.required_boolean("visible")?;
    ide.update(|ide| ide.set_right_panel_visible(visible));
    Ok(json!({ "visible": ide.read().right_panel_visible() }))
}

/// Lay out the window's Changes panel as a tree or a list.
pub(super) fn set_changes_layout(ide: &Model<Ide>, args: &ToolArgs) -> anyhow::Result<Value> {
    let layout = match args.required_text("layout")?.trim() {
        "tree" => ChangesLayout::Tree,
        "list" => ChangesLayout::List,
        other => anyhow::bail!("Unknown layout {other}; use tree or list"),
    };
    ide.update(|ide| ide.set_changes_layout(layout));
    Ok(json!({ "layout": ide.read().changes_layout() }))
}

pub(super) fn set_projects_view(ide: &Model<Ide>, args: &ToolArgs) -> anyhow::Result<Value> {
    ide.update(|ide| {
        let mut view = ide.projects_view();
        if let Some(filter) = args.string("filter")? {
            view.filter = match filter.trim() {
                "all" => None,
                "this_machine" => Some(ProjectsFilter::ThisMachine),
                machine => {
                    let listed = ide.projects().iter().any(|p| p.remote().is_some_and(|remote| remote.location() == machine));
                    anyhow::ensure!(listed, "No project of {machine} is listed; use all, this_machine or a host of list_projects");
                    Some(ProjectsFilter::Machine(machine.to_string()))
                }
            };
        }
        if args.value("grouped").is_some() {
            view.grouped = args.boolean("grouped", view.grouped)?;
        }
        if let Some(search) = args.string("search")? {
            view.search = search.to_string();
        }
        ide.set_projects_view(view.clone());
        let shown: Vec<_> = ide
            .projects()
            .iter()
            .filter(|p| view.shows(p.name(), p.path(), p.detail(), p.remote().map(|remote| remote.location()).as_deref()))
            .map(|p| json!({ "name": p.name(), "path": p.path(), "host": p.remote().map(|remote| remote.location()) }))
            .collect();
        let filter = match &view.filter {
            None => "all".to_string(),
            Some(ProjectsFilter::ThisMachine) => "this_machine".to_string(),
            Some(ProjectsFilter::Machine(machine)) => machine.clone(),
        };
        Ok(json!({ "filter": filter, "grouped": view.grouped, "search": view.search, "shown": shown }))
    })
}

/// A remote plugin's tool; the projects it finds join the list, and the first is shown.
pub(super) async fn remote_plugin_tool(kind: &str, name: &str, ide: &Model<Ide>, args: &ToolArgs) -> anyhow::Result<Value> {
    let call = {
        let ide = ide.read();
        let plugin = ide.plugins().remotes().by_kind(kind).ok_or_else(|| anyhow::anyhow!("No remote plugin {kind}"))?;
        plugin.call_agent_tool(name, args.all().clone(), ide.events())
    };
    let reply = call.await?;
    ide.update(|ide| ide.add_remote_projects(kind, reply.add))?;
    Ok(reply.value)
}
