//! Changes to the code that the language server works out: a symbol renamed
//! wherever it is used, and the code actions it offers (quick fixes, refactorings).

use std::path::PathBuf;

use code_code_core::runtime::Model;
use code_code_core::workspace::Workspace;
use lsp_types::CodeAction;
use serde_json::{Value, json};

use super::{AGENTS, Target};
use super::symbols::path_with_current_text;
use crate::ToolArgs;
use crate::reports;

/// Rename the symbol at a place wherever it is used, in every file.
pub(super) async fn rename_symbol(target: &Target, args: &ToolArgs) -> anyhow::Result<Value> {
    let (line, column) = place_of_call(args)?;
    let new_name = args.required_text("new_name")?;
    let save = args.boolean("save", true)?;
    let (path, workspace) = path_with_current_text(target, args).await?;
    let request = workspace.read().rename_at(&path, line, column, new_name)?;
    let edit = request.await?.ok_or_else(|| anyhow::anyhow!("There is no symbol to rename at line {line}, column {column} of {}", path.display()))?;
    let edited = workspace.update(|w| w.apply_workspace_edit(edit, |path| target.ensure_names(path), save, *AGENTS))?;
    let mut answer = reports::edited_files_json(&edited, save);
    answer["renamed_to"] = json!(new_name);
    Ok(answer)
}

/// The code actions the language server offers at a place or for a range.
pub(super) async fn get_code_actions(target: &Target, args: &ToolArgs) -> anyhow::Result<Value> {
    let (_, _, actions) = code_actions_of_call(target, args).await?;
    Ok(reports::code_actions_json(&actions))
}

/// Apply the code action of a place or range that the call's `title` names.
pub(super) async fn apply_code_action(target: &Target, args: &ToolArgs) -> anyhow::Result<Value> {
    let title = args.required_text("title")?;
    let save = args.boolean("save", true)?;
    let (path, workspace, actions) = code_actions_of_call(target, args).await?;
    let Some(action) = actions.into_iter().find(|action| action.title == title) else {
        anyhow::bail!("No code action `{title}` at that place of {}; get_code_actions lists them", path.display());
    };
    let request = workspace.read().resolve_code_action(action)?;
    let resolved = request.await?;
    let edit = resolved.edit.ok_or_else(|| anyhow::anyhow!("`{title}` changes no text by itself: it runs a command of the language server, which code-code does not run"))?;
    let edited = workspace.update(|w| w.apply_workspace_edit(edit, |path| target.ensure_names(path), save, *AGENTS))?;
    let mut answer = reports::edited_files_json(&edited, save);
    answer["applied"] = json!(title);
    Ok(answer)
}

/// The call's `line` and `column`, both required.
fn place_of_call(args: &ToolArgs) -> anyhow::Result<(usize, usize)> {
    let line = args.count("line").ok_or_else(|| anyhow::anyhow!("`line` is required"))?;
    let column = args.count("column").ok_or_else(|| anyhow::anyhow!("`column` is required"))?;
    Ok((line, column))
}

/// The call's `path`, the workspace of its project and the code actions offered from
/// its `line` and `column` to its `end_line` and `end_column` (the same place when not
/// given). The server is first asked for the file's problems, which its quick fixes fix.
async fn code_actions_of_call(target: &Target, args: &ToolArgs) -> anyhow::Result<(PathBuf, Model<Workspace>, Vec<CodeAction>)> {
    let start = place_of_call(args)?;
    let end = (args.count("end_line").unwrap_or(start.0), args.count("end_column").unwrap_or(start.1));
    let (path, workspace) = path_with_current_text(target, args).await?;
    let answers = workspace.update(|w| w.refresh_live_diagnostics(Some(&path)))?;
    let answered = answers.await;
    workspace.update(|w| w.live_diagnostics_answered(answered));
    let request = workspace.read().code_actions_at(&path, start, end)?;
    let actions = request.await?;
    Ok((path, workspace, actions))
}
