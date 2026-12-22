//! The symbols of the code, from the project's language server: a file's outline,
//! the symbol at a place (hover, its definition, implementations and uses) and the
//! project's symbols by name.

use std::path::PathBuf;

use code_code_core::runtime::Model;
use code_code_core::workspace::{SymbolEdit, SymbolSpan, Workspace, find_symbol};
use serde_json::{Value, json};

use super::editing::line_feeds;
use super::{AGENTS, Target, timeout, wait_until};
use crate::ToolArgs;
use crate::reports;

/// The symbols a file declares, once the language server has loaded the project
/// (or the timeout passed: then it answers with what it knows).
pub(super) async fn get_file_outline(target: &Target, args: &ToolArgs) -> anyhow::Result<Value> {
    let (path, workspace) = path_with_language_server(target, args).await?;
    let request = workspace.read().outline_of(&path)?;
    let symbols = request.await?;
    Ok(reports::outline_json(&workspace.read().describe_outline(&path, symbols), args.count("max_depth")))
}

/// What the symbol at a place of a file is: its signature, type and documentation.
pub(super) async fn get_hover(target: &Target, args: &ToolArgs) -> anyhow::Result<Value> {
    let (line, column) = place(args)?;
    let (path, workspace) = path_with_language_server(target, args).await?;
    let request = workspace.read().hover_at(&path, line, column)?;
    Ok(json!({ "contents": request.await? }))
}

/// Where a symbol is defined, once the language server has loaded the project
/// (or the timeout passed: then it answers with what it knows).
pub(super) async fn go_to_definition(target: &Target, args: &ToolArgs) -> anyhow::Result<Value> {
    let (line, column) = place(args)?;
    let (path, workspace) = path_with_language_server(target, args).await?;
    let request = workspace.read().definitions_at(&path, line, column)?;
    let links = request.await?;
    Ok(json!({ "definitions": workspace.read().describe_definitions(&links) }))
}

/// What implements a symbol, once the language server has loaded the project (or
/// the timeout passed: then it answers with what it knows).
pub(super) async fn go_to_implementation(target: &Target, args: &ToolArgs) -> anyhow::Result<Value> {
    let (line, column) = place(args)?;
    let (path, workspace) = path_with_language_server(target, args).await?;
    let request = workspace.read().implementations_at(&path, line, column)?;
    let links = request.await?;
    let implementations = workspace.read().describe_definitions(&links);
    Ok(json!({ "count": implementations.len(), "implementations": implementations }))
}

/// Where a symbol is used, once the language server has loaded the project (or the
/// timeout passed: then it answers with what it knows).
pub(super) async fn find_references(target: &Target, args: &ToolArgs) -> anyhow::Result<Value> {
    let (line, column) = place(args)?;
    let (path, workspace) = path_with_language_server(target, args).await?;
    let request = workspace.read().references_at(&path, line, column)?;
    let locations = request.await?;
    let references = workspace.read().describe_references(&locations);
    Ok(json!({ "count": references.len(), "references": references }))
}

/// The `line` and `column` of a call about the symbol at a place.
fn place(args: &ToolArgs) -> anyhow::Result<(usize, usize)> {
    let line = args.count("line").ok_or_else(|| anyhow::anyhow!("`line` is required"))?;
    let column = args.count("column").ok_or_else(|| anyhow::anyhow!("`column` is required"))?;
    Ok((line, column))
}

/// The project's symbols whose name matches the query.
pub(super) async fn search_symbols(target: &Target, args: &ToolArgs) -> anyhow::Result<Value> {
    let query = args.required_text("query")?;
    let workspace = target.workspace()?;
    workspace.update(Workspace::start_project_language_server)?;
    wait_until(timeout(args, 120), || workspace.read().language_server_settled()).await;
    let request = workspace.read().symbols_matching(query)?;
    let mut symbols = request.await?;
    let total = symbols.len();
    let max_results = args.count("max_results").unwrap_or(50);
    symbols.truncate(max_results);
    Ok(reports::found_symbols_json(&workspace.read().describe_found_symbols(symbols), total, total > max_results))
}

/// The text of a declaration found by its name, its whole lines, body included.
pub(super) async fn get_symbol(target: &Target, args: &ToolArgs) -> anyhow::Result<Value> {
    let (path, workspace, span) = symbol_of_call(target, args).await?;
    let text = workspace.read().symbol_text(&path, &span)?;
    Ok(reports::symbol_json(&path, &span, &text))
}

/// Replace a declaration found by its name, put lines before or after it, or delete it.
pub(super) async fn edit_symbol(target: &Target, args: &ToolArgs) -> anyhow::Result<Value> {
    let (action, edit) = symbol_edit(args)?;
    let save = args.boolean("save", true)?;
    let (path, workspace, span) = symbol_of_call(target, args).await?;
    let placed = workspace.update(|w| w.edit_symbol(&path, &span, edit, save, *AGENTS))?;
    let mut answer = json!({ "path": path, "symbol": span.name, "action": action, "saved": save });
    if let Some((start_line, end_line)) = placed {
        answer["start_line"] = json!(start_line);
        answer["end_line"] = json!(end_line);
    }
    Ok(answer)
}

/// What the call's `action` does, by its name, with its `new_text`.
fn symbol_edit(args: &ToolArgs) -> anyhow::Result<(&str, SymbolEdit)> {
    let action = args.text("action").unwrap_or("replace");
    let new_text = || args.required_string("new_text").map(line_feeds);
    let edit = match action {
        "replace" => SymbolEdit::Replace(new_text()?),
        "insert_before" => SymbolEdit::InsertBefore(new_text()?),
        "insert_after" => SymbolEdit::InsertAfter(new_text()?),
        "delete" => SymbolEdit::Delete,
        other => anyhow::bail!("`action` is replace, insert_before, insert_after or delete, not `{other}`"),
    };
    Ok((action, edit))
}

/// The call's `path`, the workspace of its project and the declaration its `symbol`
/// (and `line`) names, as the language server places it in the file's text now.
async fn symbol_of_call(target: &Target, args: &ToolArgs) -> anyhow::Result<(PathBuf, Model<Workspace>, SymbolSpan)> {
    let name = args.required_text("symbol")?;
    let (path, workspace) = path_with_current_text(target, args).await?;
    let request = workspace.read().outline_of(&path)?;
    let span = find_symbol(request.await?, name, args.count("line"))?;
    Ok((path, workspace, span))
}

/// Like [`path_with_language_server`], once the server holds the file's text as the
/// editor has it now, the changes on the disk taken: the places it answers are of that text.
pub(super) async fn path_with_current_text(target: &Target, args: &ToolArgs) -> anyhow::Result<(PathBuf, Model<Workspace>)> {
    let (path, workspace) = path_with_language_server(target, args).await?;
    wait_until(timeout(args, 120), || !workspace.read().disk_changes_pending()).await;
    workspace.read().hand_current_text(&path)?;
    Ok((path, workspace))
}

/// The call's `path` and the workspace of its project, once the language server
/// that reads it has loaded the project or the timeout passed.
pub(super) async fn path_with_language_server(target: &Target, args: &ToolArgs) -> anyhow::Result<(PathBuf, Model<Workspace>)> {
    let (path, workspace) = target.file(args)?;
    workspace.update(|w| w.start_language_server_for(&path))?;
    wait_until(timeout(args, 120), || workspace.read().language_server_settled()).await;
    Ok((path, workspace))
}
