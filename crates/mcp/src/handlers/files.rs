//! Files: opening them, moving through the places visited, changing them on disk
//! and finding definitions.

use code_code_core::runtime::Model;
use code_code_core::{Ide, paths};
use serde_json::{Value, json};

use super::symbols::path_with_language_server;
use super::{path_and_workspace, shown_project};
use crate::ToolArgs;
use crate::reports;

pub(super) fn open_file(ide: &Model<Ide>, args: &ToolArgs) -> anyhow::Result<Value> {
    let path = args.required_path("path")?;
    anyhow::ensure!(path.is_file(), "No such file: {}", path.display());
    let (workspace, name) = ide.update(|ide| {
        let ix = ide.project_for_path(&path, args.text("project"))?;
        shown_project(ide, ix, args)
    })?;
    let line = args.count("line").unwrap_or(1);
    let column = args.count("column").unwrap_or(1);
    workspace.update(|w| w.open_at(&path, line.max(1), column.max(1)));
    Ok(json!({ "opened": path, "project": name }))
}

/// Go back to the place visited before, in a project's editor history.
pub(super) fn navigate_back(ide: &Model<Ide>, args: &ToolArgs) -> anyhow::Result<Value> {
    navigate_history(true, ide, args)
}

/// Go forward again, in a project's editor history.
pub(super) fn navigate_forward(ide: &Model<Ide>, args: &ToolArgs) -> anyhow::Result<Value> {
    navigate_history(false, ide, args)
}

fn navigate_history(backward: bool, ide: &Model<Ide>, args: &ToolArgs) -> anyhow::Result<Value> {
    let (workspace, _) = ide.update(|ide| {
        let ix = ide.project_index(args.text("project"))?;
        shown_project(ide, ix, args)
    })?;
    let moved = workspace.update(|workspace| workspace.navigate_history(backward));
    let mut result = reports::navigation_json(&workspace.read().navigation_status());
    result["moved"] = json!(moved);
    Ok(result)
}

/// Show a file (the active one by default) selected in the explorer, switching to its project.
pub(super) fn reveal_in_explorer(ide: &Model<Ide>, args: &ToolArgs) -> anyhow::Result<Value> {
    let path = args.path("path");
    let (workspace, name) = ide.update(|ide| {
        let ix = match &path {
            Some(path) => ide.project_for_path(path, args.text("project"))?,
            None => ide.project_index(args.text("project"))?,
        };
        shown_project(ide, ix, args)
    })?;
    let revealed = workspace.update(|w| w.reveal_in_explorer(path.as_deref()))?;
    Ok(json!({ "revealed": revealed, "project": name }))
}

/// Create an empty file at `path`.
pub(super) fn create_file(ide: &Model<Ide>, args: &ToolArgs) -> anyhow::Result<Value> {
    create(false, ide, args)
}

/// Create a folder at `path`.
pub(super) fn create_folder(ide: &Model<Ide>, args: &ToolArgs) -> anyhow::Result<Value> {
    create(true, ide, args)
}

/// Create an empty file, or a folder, at `path`.
fn create(folder: bool, ide: &Model<Ide>, args: &ToolArgs) -> anyhow::Result<Value> {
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
    let line = args.count("line").ok_or_else(|| anyhow::anyhow!("`line` is required"))?;
    let column = args.count("column").ok_or_else(|| anyhow::anyhow!("`column` is required"))?;
    let (path, workspace) = path_with_language_server(ide, args).await?;
    let request = workspace.read().definitions_at(&path, line, column)?;
    let links = request.await?;
    Ok(reports::definitions_json(&workspace.read().describe_definitions(&links)))
}

/// What implements a symbol, once the language server has loaded the project (or
/// the timeout passed: then it answers with what it knows).
pub(super) async fn go_to_implementation(ide: &Model<Ide>, args: &ToolArgs) -> anyhow::Result<Value> {
    let line = args.count("line").ok_or_else(|| anyhow::anyhow!("`line` is required"))?;
    let column = args.count("column").ok_or_else(|| anyhow::anyhow!("`column` is required"))?;
    let (path, workspace) = path_with_language_server(ide, args).await?;
    let request = workspace.read().implementations_at(&path, line, column)?;
    let links = request.await?;
    Ok(reports::implementations_json(&workspace.read().describe_definitions(&links)))
}

/// Where a symbol is used, once the language server has loaded the project (or the
/// timeout passed: then it answers with what it knows).
pub(super) async fn find_references(ide: &Model<Ide>, args: &ToolArgs) -> anyhow::Result<Value> {
    let line = args.count("line").ok_or_else(|| anyhow::anyhow!("`line` is required"))?;
    let column = args.count("column").ok_or_else(|| anyhow::anyhow!("`column` is required"))?;
    let (path, workspace) = path_with_language_server(ide, args).await?;
    let request = workspace.read().references_at(&path, line, column)?;
    let locations = request.await?;
    Ok(reports::references_json(&workspace.read().describe_references(&locations)))
}
