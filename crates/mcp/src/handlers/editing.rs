//! The text of files: reading it, changing it as an editor does, saving and
//! closing its tab. Every window shows an agent's change as it happens.

use std::path::Path;

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD as BASE64;
use code_code_core::events::DocumentId;
use code_code_core::{document, runtime};
use code_code_core::workspace::{FileView, SaveError, SaveFailure, Unsaved, Workspace, WorkspaceState as _};
use serde_json::{Value, json};

use super::{AGENTS, Target};
use crate::ToolArgs;

/// Lines `read_file` returns when the call does not say.
const DEFAULT_LINE_COUNT: usize = 2000;

pub(super) async fn read_file(target: &Target, args: &ToolArgs) -> anyhow::Result<Value> {
    let (path, workspace) = target.file(args)?;
    if args.boolean("binary", false)? {
        return runtime::background(move || {
            let bytes = document::read_bytes(&path)?;
            Ok(json!({ "path": path, "bytes_base64": BASE64.encode(bytes) }))
        }).await;
    }
    if args.boolean("image", false)? {
        return runtime::background(move || {
            let bytes = document::read_image(&path)?;
            Ok(json!({ "path": path, "image_base64": BASE64.encode(bytes) }))
        }).await;
    }
    let (text, unsaved) = workspace.read().file_text(&path)?;
    let lines: Vec<&str> = text.lines().collect();
    let start = args.count("start_line").unwrap_or(1).max(1);
    let count = args.count("line_count").unwrap_or(DEFAULT_LINE_COUNT);
    let shown: Vec<&str> = lines.iter().skip(start - 1).take(count).copied().collect();
    Ok(json!({
        "path": path,
        "total_lines": lines.len(),
        "final_newline": text.ends_with('\n'),
        "start_line": start,
        "line_count": shown.len(),
        "unsaved": unsaved,
        "text": shown.join("\n"),
    }))
}

/// Replace `old_text` with `new_text` in a file: its only occurrence, or every one.
pub(super) fn edit_file(target: &Target, args: &ToolArgs) -> anyhow::Result<Value> {
    let (path, workspace) = target.file(args)?;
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
    target.editors(&workspace, |w| w.write_file(&path, edited, save, *AGENTS))?;
    Ok(json!({ "path": path, "replacements": replaced, "saved": save }))
}

/// Give a file all of its text, creating it when it does not exist.
pub(super) fn write_file(target: &Target, args: &ToolArgs) -> anyhow::Result<Value> {
    let (path, workspace) = target.file(args)?;
    let text = line_feeds(args.required_string("text")?);
    let save = args.boolean("save", true)?;
    let created = target.editors(&workspace, |w| w.write_file(&path, text, save, *AGENTS))?;
    Ok(json!({ "path": path, "created": created, "saved": save }))
}

/// Save an open file; over what something else wrote to it meanwhile only when the
/// call says to overwrite.
pub(super) fn save_file(target: &Target, args: &ToolArgs) -> anyhow::Result<Value> {
    let (path, workspace) = target.file(args)?;
    let overwrite = args.boolean("overwrite", false)?;
    target.editors(&workspace, |w| {
        let id = open_document(w, &path)?;
        w.save_document(id, overwrite).map_err(|error| match error {
            SaveError::ChangedOnDisk => anyhow::anyhow!(
                "changed_on_disk: {} was written by something else since the editor read it, and was not saved. Read it with read_file, then reload_file to take the disk's text, or save_file with overwrite=true to replace it",
                path.display()
            ),
            SaveError::Failed(why) => anyhow::anyhow!("Could not save {}: {why}", path.display()),
        })
    })?;
    Ok(json!({ "saved": path }))
}

pub(super) fn save_all(target: &Target) -> anyhow::Result<Value> {
    let workspace = target.workspace()?;
    let unsaved = workspace.read().dirty_count();
    let failures = target.editors(&workspace, |w| w.save_all()).err().unwrap_or_default();
    let not_saved: Vec<Value> = failures.iter().map(failure_json).collect();
    Ok(json!({ "saved": unsaved - failures.len(), "unsaved_left": failures.len(), "not_saved": not_saved }))
}

/// A file Save All did not save, and why, for an agent.
fn failure_json(failure: &SaveFailure) -> Value {
    let reason = match &failure.error {
        SaveError::ChangedOnDisk => "changed_on_disk".to_string(),
        SaveError::Failed(why) => why.clone(),
    };
    json!({ "path": failure.path, "reason": reason })
}

/// Close a file's tab; one with unsaved changes only when the call says to discard them.
pub(super) fn close_file(target: &Target, args: &ToolArgs) -> anyhow::Result<Value> {
    let (path, workspace) = target.file(args)?;
    let discard = args.boolean("discard", false)?;
    target.editors(&workspace, |w| {
        let id = open_document(w, &path)?;
        let unsaved = match discard {
            true => Unsaved::Discard { version: w.docs().iter().find(|doc| doc.id() == id).map_or(0, |doc| doc.changes().version()) },
            false => Unsaved::Keep,
        };
        w.close_document(id, unsaved, *AGENTS)
            .map_err(|error| anyhow::anyhow!("{error:#}: save_file it first, or set discard"))
    })?;
    Ok(json!({ "closed": path }))
}

/// Read an open file again from disk, throwing its unsaved changes away.
pub(super) fn reload_file(target: &Target, args: &ToolArgs) -> anyhow::Result<Value> {
    let (path, workspace) = target.file(args)?;
    target.editors(&workspace, |w| {
        let id = open_document(w, &path)?;
        w.reload_document(id)
    })?;
    Ok(json!({ "reloaded": path }))
}

/// The document of the file `path`, which is to be open in the editor.
fn open_document(workspace: &Workspace, path: &Path) -> anyhow::Result<DocumentId> {
    let ix = workspace.file_document(path).ok_or_else(|| anyhow::anyhow!("{} is not open in the editor", path.display()))?;
    Ok(workspace.docs()[ix].id())
}

pub(super) fn move_file_tab(target: &Target, args: &ToolArgs) -> anyhow::Result<Value> {
    let (path, workspace) = target.file(args)?;
    let to = args.required_index("to", "tab index")?;
    target.editors(&workspace, |w| {
        let ix = w.file_document(&path).ok_or_else(|| anyhow::anyhow!("{} is not open in the editor", path.display()))?;
        let count = w.docs().len();
        anyhow::ensure!(to < count, "No tab index {to}; there are {count} tabs");
        w.move_document(ix, to);
        anyhow::Ok(())
    })?;
    let open: Vec<_> = target.editors(&workspace, |w| w.docs().iter().map(|doc| doc.path.clone()).collect());
    Ok(json!({ "moved": path, "to": to, "open_files": open }))
}

/// Show an open Markdown or SVG file's tab as its source or rendered.
pub(super) fn set_file_view(target: &Target, args: &ToolArgs) -> anyhow::Result<Value> {
    let (path, workspace) = target.file(args)?;
    let name = args.required_string("view")?;
    let view = match name {
        "source" => FileView::Source,
        "preview" => FileView::Preview,
        other => anyhow::bail!("Unknown view '{other}': source or preview"),
    };
    target.editors(&workspace, |w| {
        let id = open_document(w, &path)?;
        w.set_file_view(id, view)
    })?;
    Ok(json!({ "path": path, "view": name }))
}

/// `text` with `\n` line ends, as the engine holds every document's text.
pub(super) fn line_feeds(text: &str) -> String {
    text.replace("\r\n", "\n")
}
