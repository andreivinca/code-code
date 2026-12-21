//! Files: opening them, moving through the places visited, changing them on disk
//! and finding definitions.

use code_code_core::runtime::Model;
use code_code_core::workspace::Workspace;
use code_code_core::{Ide, paths};
use serde_json::{Value, json};

use super::symbols::path_with_language_server;
use super::Target;
use crate::ToolArgs;
use crate::reports;

pub(super) fn open_file(ide: &Model<Ide>, target: &Target, args: &ToolArgs) -> anyhow::Result<Value> {
    let (path, _) = target.file(args)?;
    anyhow::ensure!(path.is_file(), "No such file: {}", path.display());
    let (workspace, name) = show(ide, target)?;
    let line = args.count("line").unwrap_or(1);
    let column = args.count("column").unwrap_or(1);
    workspace.update(|w| w.open_at_for(target.editor(), &path, line.max(1), column.max(1)));
    Ok(json!({ "opened": path, "project": name }))
}

/// Go back to the place visited before, in a project's editor history.
pub(super) fn navigate_back(ide: &Model<Ide>, target: &Target) -> anyhow::Result<Value> {
    navigate_history(true, ide, target)
}

/// Go forward again, in a project's editor history.
pub(super) fn navigate_forward(ide: &Model<Ide>, target: &Target) -> anyhow::Result<Value> {
    navigate_history(false, ide, target)
}

fn navigate_history(backward: bool, ide: &Model<Ide>, target: &Target) -> anyhow::Result<Value> {
    let (workspace, _) = show(ide, target)?;
    let (moved, status) = target.editors(&workspace, |w| (w.navigate_history(backward), w.navigation_status()));
    let mut result = reports::navigation_json(&status);
    result["moved"] = json!(moved);
    Ok(result)
}

/// Show a file (the active one by default) selected in the explorer, switching to its project.
pub(super) fn reveal_in_explorer(ide: &Model<Ide>, target: &Target, args: &ToolArgs) -> anyhow::Result<Value> {
    let path = target.optional_path(args, "path")?;
    let (workspace, name) = show(ide, target)?;
    let revealed = target.editors(&workspace, |w| w.reveal_in_explorer(path.as_deref()))?;
    Ok(json!({ "revealed": revealed, "project": name }))
}

/// Show the project a call acts on, in the workspace it acts in; that workspace and the
/// project's name.
fn show(ide: &Model<Ide>, target: &Target) -> anyhow::Result<(Model<Workspace>, String)> {
    let workspace = target.workspace()?;
    let name = ide.update(|ide| {
        if target.editor().is_none() {
            target.show(ide)?;
        }
        anyhow::Ok(ide.projects()[target.index(ide)?].name().to_string())
    })?;
    Ok((workspace, name))
}

/// Create an empty file at `path`.
pub(super) fn create_file(target: &Target, args: &ToolArgs) -> anyhow::Result<Value> {
    create(false, target, args)
}

/// Create a folder at `path`.
pub(super) fn create_folder(target: &Target, args: &ToolArgs) -> anyhow::Result<Value> {
    create(true, target, args)
}

/// Create an empty file, or a folder, at `path`.
fn create(folder: bool, target: &Target, args: &ToolArgs) -> anyhow::Result<Value> {
    let (path, workspace) = target.file(args)?;
    let dir = path.parent().ok_or_else(|| anyhow::anyhow!("{} has no folder", path.display()))?.to_path_buf();
    let name = paths::file_name(&path);
    let created = target.editors(&workspace, |w| w.create_path(&dir, &name, folder))?;
    Ok(json!({ "path": created }))
}

pub(super) fn rename(target: &Target, args: &ToolArgs) -> anyhow::Result<Value> {
    let (path, workspace) = target.file(args)?;
    let name = args.required_text("new_name")?;
    let renamed = workspace.update(|w| w.rename_path(&path, name))?;
    Ok(json!({ "path": renamed }))
}

pub(super) fn move_path(target: &Target, args: &ToolArgs) -> anyhow::Result<Value> {
    let (path, workspace) = target.file(args)?;
    let folder = target.path(args, "to_folder")?;
    let moved = workspace.update(|w| w.move_path(&path, &folder))?;
    Ok(json!({ "path": moved }))
}

pub(super) fn copy_file(target: &Target, args: &ToolArgs) -> anyhow::Result<Value> {
    let (path, workspace) = target.file(args)?;
    let folder = target.path(args, "to_folder")?;
    let copy = workspace.update(|w| w.copy_path(&path, &folder))?;
    Ok(json!({ "path": copy }))
}

pub(super) fn delete(target: &Target, args: &ToolArgs) -> anyhow::Result<Value> {
    let (path, workspace) = target.file(args)?;
    workspace.update(|w| w.delete_path(&path))?;
    Ok(json!({ "deleted": path }))
}

/// Where a symbol is defined, once the language server has loaded the project
/// (or the timeout passed: then it answers with what it knows).
pub(super) async fn go_to_definition(target: &Target, args: &ToolArgs) -> anyhow::Result<Value> {
    let line = args.count("line").ok_or_else(|| anyhow::anyhow!("`line` is required"))?;
    let column = args.count("column").ok_or_else(|| anyhow::anyhow!("`column` is required"))?;
    let (path, workspace) = path_with_language_server(target, args).await?;
    let request = workspace.read().definitions_at(&path, line, column)?;
    let links = request.await?;
    Ok(reports::definitions_json(&workspace.read().describe_definitions(&links)))
}

/// What implements a symbol, once the language server has loaded the project (or
/// the timeout passed: then it answers with what it knows).
pub(super) async fn go_to_implementation(target: &Target, args: &ToolArgs) -> anyhow::Result<Value> {
    let line = args.count("line").ok_or_else(|| anyhow::anyhow!("`line` is required"))?;
    let column = args.count("column").ok_or_else(|| anyhow::anyhow!("`column` is required"))?;
    let (path, workspace) = path_with_language_server(target, args).await?;
    let request = workspace.read().implementations_at(&path, line, column)?;
    let links = request.await?;
    Ok(reports::implementations_json(&workspace.read().describe_definitions(&links)))
}

/// Where a symbol is used, once the language server has loaded the project (or the
/// timeout passed: then it answers with what it knows).
pub(super) async fn find_references(target: &Target, args: &ToolArgs) -> anyhow::Result<Value> {
    let line = args.count("line").ok_or_else(|| anyhow::anyhow!("`line` is required"))?;
    let column = args.count("column").ok_or_else(|| anyhow::anyhow!("`column` is required"))?;
    let (path, workspace) = path_with_language_server(target, args).await?;
    let request = workspace.read().references_at(&path, line, column)?;
    let locations = request.await?;
    Ok(reports::references_json(&workspace.read().describe_references(&locations)))
}
