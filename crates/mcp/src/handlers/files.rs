//! Files: opening them, moving through the places visited, changing them on disk
//! and finding definitions.

use std::path::{Path, PathBuf};

use code_code_core::runtime::Model;
use code_code_core::workspace::Workspace;
use code_code_core::{Ide, paths};
use serde_json::{Value, json};

use super::{timeout, wait_until};
use crate::ToolArgs;
use crate::reports;

pub(super) fn open_file(ide: &Model<Ide>, args: &ToolArgs) -> anyhow::Result<Value> {
    let path = args.required_path("path")?;
    anyhow::ensure!(path.is_file(), "No such file: {}", path.display());
    let (workspace, name) = ide.update(|ide| {
        let ix = ide.project_for_path(&path, args.text("project"))?;
        ide.activate(ix)?;
        anyhow::Ok((ide.loaded_workspace(ix)?, ide.projects()[ix].name().to_string()))
    })?;
    let line = args.number("line").unwrap_or(1) as usize;
    let column = args.number("column").unwrap_or(1) as usize;
    workspace.update(|w| w.open_at(&path, line.max(1), column.max(1)));
    Ok(json!({ "opened": path, "project": name }))
}

pub(super) fn navigate_history(backward: bool, ide: &Model<Ide>, args: &ToolArgs) -> anyhow::Result<Value> {
    let workspace = ide.update(|ide| {
        let ix = ide.project_index(args.text("project"))?;
        ide.activate(ix)?;
        ide.loaded_workspace(ix)
    })?;
    let moved = workspace.update(|workspace| workspace.navigate_history(backward));
    let mut result = reports::navigation_json(&workspace.read().navigation_status());
    result["moved"] = json!(moved);
    Ok(result)
}

/// Show a file (the active one by default) selected in the explorer, switching to its project.
pub(super) fn reveal_in_explorer(ide: &Model<Ide>, args: &ToolArgs) -> anyhow::Result<Value> {
    let path = args.text("path").map(|path| paths::normalize(Path::new(path)));
    let (workspace, name) = ide.update(|ide| {
        let ix = match &path {
            Some(path) => ide.project_for_path(path, args.text("project"))?,
            None => ide.project_index(args.text("project"))?,
        };
        ide.activate(ix)?;
        anyhow::Ok((ide.loaded_workspace(ix)?, ide.projects()[ix].name().to_string()))
    })?;
    let revealed = workspace.update(|w| w.reveal_in_explorer(path.as_deref()))?;
    Ok(json!({ "revealed": revealed, "project": name }))
}

/// Create an empty file, or a folder, at `path`.
pub(super) fn create(folder: bool, ide: &Model<Ide>, args: &ToolArgs) -> anyhow::Result<Value> {
    let (path, workspace) = path_and_workspace(ide, args)?;
    let dir = path.parent().ok_or_else(|| anyhow::anyhow!("{} has no folder", path.display()))?.to_path_buf();
    let name = paths::file_name(&path);
    let created = workspace.update(|w| w.create_path(&dir, &name, folder))?;
    Ok(json!({ "path": created }))
}

pub(super) fn rename(ide: &Model<Ide>, args: &ToolArgs) -> anyhow::Result<Value> {
    let (path, workspace) = path_and_workspace(ide, args)?;
    let name = args.required_text("new_name")?;
    let renamed = workspace.update(|w| w.rename_path(&path, name))?;
    Ok(json!({ "path": renamed }))
}

pub(super) fn move_path(ide: &Model<Ide>, args: &ToolArgs) -> anyhow::Result<Value> {
    let (path, workspace) = path_and_workspace(ide, args)?;
    let folder = args.required_path("to_folder")?;
    let moved = workspace.update(|w| w.move_path(&path, &folder))?;
    Ok(json!({ "path": moved }))
}

pub(super) fn copy_file(ide: &Model<Ide>, args: &ToolArgs) -> anyhow::Result<Value> {
    let (path, workspace) = path_and_workspace(ide, args)?;
    let folder = args.required_path("to_folder")?;
    let copy = workspace.update(|w| w.copy_path(&path, &folder))?;
    Ok(json!({ "path": copy }))
}

pub(super) fn delete(ide: &Model<Ide>, args: &ToolArgs) -> anyhow::Result<Value> {
    let (path, workspace) = path_and_workspace(ide, args)?;
    workspace.update(|w| w.delete_path(&path))?;
    Ok(json!({ "deleted": path }))
}

/// Where a symbol is defined, once the language server has loaded the project
/// (or the timeout passed: then it answers with what it knows).
pub(super) async fn go_to_definition(ide: &Model<Ide>, args: &ToolArgs) -> anyhow::Result<Value> {
    let (path, workspace) = path_and_workspace(ide, args)?;
    let line = args.number("line").ok_or_else(|| anyhow::anyhow!("`line` is required"))? as usize;
    let column = args.number("column").ok_or_else(|| anyhow::anyhow!("`column` is required"))? as usize;
    workspace.update(|w| w.start_language_server_for(&path))?;
    wait_until(timeout(args, 120), || workspace.read().language_server_settled()).await;
    let request = workspace.read().definitions_at(&path, line, column)?;
    let links = request.await?;
    Ok(reports::definitions_json(&workspace.read().describe_definitions(&links)))
}

/// The `path` a file tool acts on, and the project it acts in: the one named, else
/// the one whose folder holds the path.
pub(super) fn path_and_workspace(ide: &Model<Ide>, args: &ToolArgs) -> anyhow::Result<(PathBuf, Model<Workspace>)> {
    let path = args.required_path("path")?;
    anyhow::ensure!(path.is_absolute(), "`path` must be absolute: {}", path.display());
    let workspace = ide.update(|ide| {
        let ix = ide.project_for_path(&path, args.text("project"))?;
        ide.loaded_workspace(ix)
    })?;
    Ok((path, workspace))
}
