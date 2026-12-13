//! The symbols of the code, from the project's language server: a file's outline,
//! what the symbol at a place is (hover) and the project's symbols by name.

use std::path::PathBuf;

use code_code_core::Ide;
use code_code_core::runtime::Model;
use code_code_core::workspace::Workspace;
use serde_json::{Value, json};

use super::{path_and_workspace, resolve, timeout, wait_until};
use crate::ToolArgs;
use crate::reports;

/// The symbols a file declares, once the language server has loaded the project
/// (or the timeout passed: then it answers with what it knows).
pub(super) async fn get_file_outline(ide: &Model<Ide>, args: &ToolArgs) -> anyhow::Result<Value> {
    let (path, workspace) = path_with_language_server(ide, args).await?;
    let request = workspace.read().outline_of(&path)?;
    let symbols = request.await?;
    Ok(reports::outline_json(&workspace.read().describe_outline(&path, symbols), args.count("max_depth")))
}

/// What the symbol at a place of a file is: its signature, type and documentation.
pub(super) async fn get_hover(ide: &Model<Ide>, args: &ToolArgs) -> anyhow::Result<Value> {
    let line = args.count("line").ok_or_else(|| anyhow::anyhow!("`line` is required"))?;
    let column = args.count("column").ok_or_else(|| anyhow::anyhow!("`column` is required"))?;
    let (path, workspace) = path_with_language_server(ide, args).await?;
    let request = workspace.read().hover_at(&path, line, column)?;
    Ok(json!({ "contents": request.await? }))
}

/// The project's symbols whose name matches the query.
pub(super) async fn search_symbols(ide: &Model<Ide>, args: &ToolArgs) -> anyhow::Result<Value> {
    let query = args.required_text("query")?;
    let workspace = resolve(ide, args)?;
    workspace.update(Workspace::start_project_language_server)?;
    wait_until(timeout(args, 120), || workspace.read().language_server_settled()).await;
    let request = workspace.read().symbols_matching(query)?;
    let mut symbols = request.await?;
    let total = symbols.len();
    let max_results = args.count("max_results").unwrap_or(50);
    symbols.truncate(max_results);
    Ok(reports::found_symbols_json(&workspace.read().describe_found_symbols(symbols), total, total > max_results))
}

/// The call's `path` and the workspace of its project, once the language server
/// that reads it has loaded the project or the timeout passed.
pub(super) async fn path_with_language_server(ide: &Model<Ide>, args: &ToolArgs) -> anyhow::Result<(PathBuf, Model<Workspace>)> {
    let (path, workspace) = path_and_workspace(ide, args)?;
    workspace.update(|w| w.start_language_server_for(&path))?;
    wait_until(timeout(args, 120), || workspace.read().language_server_settled()).await;
    Ok((path, workspace))
}
