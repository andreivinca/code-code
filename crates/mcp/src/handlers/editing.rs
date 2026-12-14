//! The text of files: reading it, changing it as an editor does, saving and
//! closing its tab. Every window shows an agent's change as it happens.

use code_code_core::runtime::Model;
use code_code_core::workspace::{MarkdownView, WorkspaceState as _};
use code_code_core::Ide;
use serde_json::{Value, json};

use super::{AGENTS, path_and_workspace, resolve};
use crate::ToolArgs;

/// Lines `read_file` returns when the call does not say.
const DEFAULT_LINE_COUNT: usize = 2000;

pub(super) fn read_file(ide: &Model<Ide>, args: &ToolArgs) -> anyhow::Result<Value> {
    let (path, workspace) = path_and_workspace(ide, args)?;
    let (text, unsaved) = workspace.read().file_text(&path)?;
    let lines: Vec<&str> = text.lines().collect();
    let start = args.count("start_line").unwrap_or(1).max(1);
    let count = args.count("line_count").unwrap_or(DEFAULT_LINE_COUNT);
    let shown: Vec<&str> = lines.iter().skip(start - 1).take(count).copied().collect();
    Ok(json!({
        "path": path,
        "total_lines": lines.len(),
        "start_line": start,
        "line_count": shown.len(),
        "unsaved": unsaved,
        "text": shown.join("\n"),
    }))
}

/// Replace `old_text` with `new_text` in a file: its only occurrence, or every one.
pub(super) fn edit_file(ide: &Model<Ide>, args: &ToolArgs) -> anyhow::Result<Value> {
    let (path, workspace) = path_and_workspace(ide, args)?;
    let old = line_feeds(args.required_string("old_text")?);
    let new = line_feeds(args.required_string("new_text")?);
    anyhow::ensure!(!old.is_empty(), "`old_text` must not be empty");
    let replace_all = args.boolean("replace_all", false)?;
    let save = args.boolean("save", true)?;
    let (text, _) = workspace.read().file_text(&path)?;
    let found = text.matches(old.as_str()).count();
    anyhow::ensure!(found > 0, "`old_text` is not in {}", path.display());
    anyhow::ensure!(
        replace_all || found == 1,
        "`old_text` is in {} {found} times: give more of the text around it, or set replace_all",
        path.display()
    );
    let (edited, replaced) = match replace_all {
        true => (text.replace(old.as_str(), &new), found),
        false => (text.replacen(old.as_str(), &new, 1), 1),
    };
    workspace.update(|w| w.write_file(&path, edited, save, *AGENTS))?;
    Ok(json!({ "path": path, "replacements": replaced, "saved": save }))
}

/// Give a file all of its text, creating it when it does not exist.
pub(super) fn write_file(ide: &Model<Ide>, args: &ToolArgs) -> anyhow::Result<Value> {
    let (path, workspace) = path_and_workspace(ide, args)?;
    let text = line_feeds(args.required_string("text")?);
    let save = args.boolean("save", true)?;
    let created = workspace.update(|w| w.write_file(&path, text, save, *AGENTS))?;
    Ok(json!({ "path": path, "created": created, "saved": save }))
}

pub(super) fn save_file(ide: &Model<Ide>, args: &ToolArgs) -> anyhow::Result<Value> {
    let (path, workspace) = path_and_workspace(ide, args)?;
    workspace.update(|w| {
        let ix = w.file_document(&path).ok_or_else(|| anyhow::anyhow!("{} is not open in the editor", path.display()))?;
        w.save_document(ix).map_err(|error| anyhow::anyhow!("Could not save {}: {error}", path.display()))
    })?;
    Ok(json!({ "saved": path }))
}

pub(super) fn save_all(ide: &Model<Ide>, args: &ToolArgs) -> anyhow::Result<Value> {
    let workspace = resolve(ide, args)?;
    let unsaved = workspace.read().dirty_count();
    workspace.update(|w| w.save_all());
    let left = workspace.read().dirty_count();
    Ok(json!({ "saved": unsaved - left, "unsaved_left": left }))
}

/// Close a file's tab; one with unsaved changes only when the call says to discard them.
pub(super) fn close_file(ide: &Model<Ide>, args: &ToolArgs) -> anyhow::Result<Value> {
    let (path, workspace) = path_and_workspace(ide, args)?;
    let discard = args.boolean("discard", false)?;
    workspace.update(|w| {
        let ix = w.file_document(&path).ok_or_else(|| anyhow::anyhow!("{} is not open in the editor", path.display()))?;
        anyhow::ensure!(
            discard || !w.docs()[ix].is_dirty(),
            "{} has unsaved changes: save_file it first, or set discard",
            path.display()
        );
        w.close_document(ix);
        anyhow::Ok(())
    })?;
    Ok(json!({ "closed": path }))
}

pub(super) fn move_file_tab(ide: &Model<Ide>, args: &ToolArgs) -> anyhow::Result<Value> {
    let (path, workspace) = path_and_workspace(ide, args)?;
    let to = args.required_index("to", "tab index")?;
    workspace.update(|w| {
        let ix = w.file_document(&path).ok_or_else(|| anyhow::anyhow!("{} is not open in the editor", path.display()))?;
        let count = w.docs().len();
        anyhow::ensure!(to < count, "No tab index {to}; there are {count} tabs");
        w.move_document(ix, to);
        anyhow::Ok(())
    })?;
    let open: Vec<_> = workspace.read().docs().iter().map(|doc| doc.path.clone()).collect();
    Ok(json!({ "moved": path, "to": to, "open_files": open }))
}

/// Show an open Markdown file's tab as its source or rendered.
pub(super) fn set_markdown_view(ide: &Model<Ide>, args: &ToolArgs) -> anyhow::Result<Value> {
    let (path, workspace) = path_and_workspace(ide, args)?;
    let name = args.required_string("view")?;
    let view = match name {
        "source" => MarkdownView::Source,
        "preview" => MarkdownView::Preview,
        other => anyhow::bail!("Unknown view '{other}': source or preview"),
    };
    workspace.update(|w| {
        let ix = w.file_document(&path).ok_or_else(|| anyhow::anyhow!("{} is not open in the editor", path.display()))?;
        let id = w.docs()[ix].id();
        w.set_markdown_view(id, view)
    })?;
    Ok(json!({ "path": path, "view": name }))
}

/// `text` with `\n` line ends, as the engine holds every document's text.
fn line_feeds(text: &str) -> String {
    text.replace("\r\n", "\n")
}
