//! MCP access to what a project's plugin shows besides files (a SQL server's): the tree in
//! place of the explorer and its items' actions, the texts it runs (queries) in a context
//! (a database), and its views (a query's results, a table's rows, its design), whose
//! grids are edited, then applied.

use std::time::Duration;

use code_code_core::Ide;
use code_code_core::events::DocumentId;
use code_code_core::plugin::export::ExportFormat;
use code_code_core::plugin::view::{Grid, ItemAction, TreeNode, View, ViewBody};
use code_code_core::runtime::Model;
use code_code_core::workspace::{GridEdit, Unsaved, ViewTarget, Workspace, WorkspaceState, result_view_id};
use serde_json::{Value, json};

use super::{AGENTS, resolve, timeout, wait_until};
use crate::{Tool, ToolArgs};

/// The rows of a grid an answer holds unless the call asks for others.
const DEFAULT_ROWS: usize = 100;

/// The children of `item` (the top items when none is named), read the first time.
pub(super) async fn get_tree(ide: &Model<Ide>, args: &ToolArgs) -> anyhow::Result<Value> {
    let workspace = resolve(ide, args)?;
    let item = args.text("item").map(str::to_string);
    if let Some(item) = &item {
        workspace.update(|w| w.expand_tree_item(item))?;
    }
    wait_for_tree(&workspace, item.as_deref(), timeout(args, 30)).await;
    tree_json(&workspace.read(), item.as_deref())
}

/// Read the children of `item` (the whole tree when none is named) again.
pub(super) async fn refresh_tree(ide: &Model<Ide>, args: &ToolArgs) -> anyhow::Result<Value> {
    let workspace = resolve(ide, args)?;
    let item = args.text("item").map(str::to_string);
    workspace.update(|w| w.refresh_tree_item(item.as_deref()));
    wait_for_tree(&workspace, item.as_deref(), timeout(args, 30)).await;
    tree_json(&workspace.read(), item.as_deref())
}

/// Do an action of a tree item, then answer what it opened once it is done.
pub(super) async fn run_tree_action(ide: &Model<Ide>, args: &ToolArgs) -> anyhow::Result<Value> {
    let workspace = resolve(ide, args)?;
    let (item, action) = (args.required_text("item")?, args.required_text("action")?);
    let before = view_targets(&workspace.read());
    workspace.update(|w| w.run_item_action(item, action))?;
    let done = wait_for_plugin(&workspace, timeout(args, 120)).await;
    let w = workspace.read();
    let opened: Vec<Value> = view_targets(&w).into_iter().filter(|target| !before.contains(target)).filter_map(|target| view_summary(&w, target)).collect();
    Ok(json!({ "done": done, "error": w.plugin_work().error, "opened": opened, "active_document": w.docs().active().map(|doc| doc.title.clone()), "status": w.status() }))
}

/// Run a query document, or `text` in `context`, and answer its results once it is done.
pub(super) async fn run_query(ide: &Model<Ide>, args: &ToolArgs) -> anyhow::Result<Value> {
    let workspace = resolve(ide, args)?;
    let source = match args.text("document") {
        Some(name) => {
            let id = document(&workspace.read(), name)?;
            if let Some(context) = args.text("context") {
                workspace.update(|w| w.set_document_context(id, Some(context.to_string())))?;
            }
            workspace.update(|w| w.run_document(id, args.text("text").map(str::to_string)))?;
            id
        }
        None => {
            let text = args.required_text("text")?.to_string();
            let (title, context) = (args.text("title").map(str::to_string), args.text("context").map(str::to_string));
            workspace.update(|w| w.open_scratch(title, None, text, context, true))?
        }
    };
    let done = wait_for_plugin(&workspace, timeout(args, 300)).await;
    let w = workspace.read();
    let (offset, limit) = (0, args.count("max_rows").unwrap_or(DEFAULT_ROWS));
    let doc = w.document(source).ok_or_else(|| anyhow::anyhow!("The query was closed"))?;
    let results: Vec<Value> = doc.results().iter().map(|result| view_json(&result.view, ViewTarget::Result(result.id), offset, limit)).collect();
    Ok(json!({ "done": done, "error": w.plugin_work().error, "document": doc.title, "results": results }))
}

/// Open a new query, in `context` or the project's default one.
pub(super) fn open_query(ide: &Model<Ide>, args: &ToolArgs) -> anyhow::Result<Value> {
    let workspace = resolve(ide, args)?;
    let text = args.text("text").unwrap_or_default().to_string();
    let id = workspace.update(|w| w.new_text(text, args.text("context").map(str::to_string), false))?;
    let w = workspace.read();
    let doc = w.document(id).ok_or_else(|| anyhow::anyhow!("The query closed at once"))?;
    Ok(json!({ "document": doc.title, "context": doc.context() }))
}

pub(super) fn cancel_query(ide: &Model<Ide>, args: &ToolArgs) -> anyhow::Result<Value> {
    let workspace = resolve(ide, args)?;
    workspace.update(Workspace::cancel_run)?;
    Ok(json!({ "cancelling": true }))
}

/// The contexts queries run in (the databases), and each open query's.
pub(super) async fn list_query_contexts(ide: &Model<Ide>, args: &ToolArgs) -> anyhow::Result<Value> {
    let workspace = resolve(ide, args)?;
    let (contexts, runner) = {
        let w = workspace.read();
        (w.contexts(), w.text_runner())
    };
    let runner = runner.ok_or_else(|| anyhow::anyhow!("This project does not run queries"))?;
    let contexts = contexts.await?;
    let w = workspace.read();
    let queries: Vec<Value> = w.docs().iter().filter(|doc| doc.is_scratch()).map(|doc| json!({ "document": doc.title, "context": doc.context() })).collect();
    Ok(json!({ "context_label": runner.context_label, "contexts": contexts, "queries": queries }))
}

pub(super) fn set_query_context(ide: &Model<Ide>, args: &ToolArgs) -> anyhow::Result<Value> {
    let workspace = resolve(ide, args)?;
    let id = document(&workspace.read(), args.required_text("document")?)?;
    let context = args.required_text("context")?.to_string();
    workspace.update(|w| w.set_document_context(id, Some(context.clone())))?;
    Ok(json!({ "document": args.required_text("document")?, "context": context }))
}

/// What may be typed at a place of a query.
pub(super) async fn get_query_completions(ide: &Model<Ide>, args: &ToolArgs) -> anyhow::Result<Value> {
    let workspace = resolve(ide, args)?;
    let completions = {
        let w = workspace.read();
        let id = document(&w, args.required_text("document")?)?;
        let length = w.document(id).and_then(|doc| doc.text()).map_or(0, str::len);
        w.completions(id, args.count("offset").unwrap_or(length))
    };
    let completions = completions.await?;
    let limit = args.count("limit").unwrap_or(DEFAULT_ROWS);
    Ok(json!({ "completions": completions.iter().take(limit).map(|c| json!({ "label": c.label, "kind": c.kind, "detail": c.detail, "insert": c.insert })).collect::<Vec<_>>(), "total": completions.len() }))
}

/// The views open: in the editor (a table's rows, its design) and the bottom panel (results).
pub(super) fn list_views(ide: &Model<Ide>, args: &ToolArgs) -> anyhow::Result<Value> {
    let workspace = resolve(ide, args)?;
    let w = workspace.read();
    let views: Vec<Value> = view_targets(&w).into_iter().filter_map(|target| view_summary(&w, target)).collect();
    Ok(json!({ "views": views }))
}

/// A view's rows (from `offset`, at most `limit`) or text.
pub(super) fn get_view(ide: &Model<Ide>, args: &ToolArgs) -> anyhow::Result<Value> {
    let workspace = resolve(ide, args)?;
    let w = workspace.read();
    let target = view_target(&*w, args.required_text("view")?)?;
    let view = w.view(target)?;
    Ok(view_json(view, target, args.count("offset").unwrap_or(0), args.count("limit").unwrap_or(DEFAULT_ROWS)))
}

/// Change cells, add and delete rows of an editable grid, or revert it; nothing is
/// applied until apply_view_changes.
pub(super) fn edit_view(ide: &Model<Ide>, args: &ToolArgs) -> anyhow::Result<Value> {
    let workspace = resolve(ide, args)?;
    let target = view_target(&*workspace.read(), args.required_text("view")?)?;
    let edits = args.value("edits").and_then(Value::as_array).ok_or_else(|| anyhow::anyhow!("`edits` is required: a list of edits"))?;
    for edit in edits {
        workspace.update(|w| apply_edit(w, target, edit))?;
    }
    let w = workspace.read();
    let grid = w.view(target)?.grid().ok_or_else(|| anyhow::anyhow!("The view shows text"))?;
    Ok(json!({ "view": view_name(&w, target), "rows": grid.rows.len(), "changed_rows": grid.change_count() }))
}

/// The statements that would apply a grid's changes.
pub(super) fn get_view_changes(ide: &Model<Ide>, args: &ToolArgs) -> anyhow::Result<Value> {
    let workspace = resolve(ide, args)?;
    let w = workspace.read();
    let target = view_target(&*w, args.required_text("view")?)?;
    Ok(json!({ "statements": w.describe_changes(target)? }))
}

/// Apply a grid's changes, all or none, and answer the view as it is read again.
pub(super) async fn apply_view_changes(ide: &Model<Ide>, args: &ToolArgs) -> anyhow::Result<Value> {
    let workspace = resolve(ide, args)?;
    let target = view_target(&*workspace.read(), args.required_text("view")?)?;
    workspace.update(|w| w.apply_changes(target))?;
    let done = wait_for_plugin(&workspace, timeout(args, 120)).await;
    let w = workspace.read();
    if let Some(error) = &w.plugin_work().error {
        anyhow::bail!("Nothing was applied: {error}");
    }
    Ok(json!({ "done": done, "status": w.status(), "view": view_summary(&w, target) }))
}

pub(super) async fn refresh_view(ide: &Model<Ide>, args: &ToolArgs) -> anyhow::Result<Value> {
    let workspace = resolve(ide, args)?;
    let target = view_target(&*workspace.read(), args.required_text("view")?)?;
    workspace.update(|w| w.refresh_view(target))?;
    let done = wait_for_plugin(&workspace, timeout(args, 120)).await;
    let w = workspace.read();
    Ok(json!({ "done": done, "error": w.plugin_work().error, "view": view_summary(&w, target) }))
}

/// Show a view: its document's tab, or a result under the query that ran.
pub(super) fn select_view(ide: &Model<Ide>, args: &ToolArgs) -> anyhow::Result<Value> {
    let workspace = resolve(ide, args)?;
    let target = view_target(&*workspace.read(), args.required_text("view")?)?;
    workspace.update(|w| match target {
        ViewTarget::Document(id) => {
            let ix = w.docs().position(|doc| doc.id() == id).ok_or_else(|| anyhow::anyhow!("The view closed"))?;
            w.activate_document(ix, true);
            Ok::<(), anyhow::Error>(())
        }
        ViewTarget::Result(id) => {
            let (doc, ix) = result_place(w, id)?;
            let doc_ix = w.docs().position(|open| open.id() == doc).ok_or_else(|| anyhow::anyhow!("The view closed"))?;
            w.activate_document(doc_ix, true);
            w.select_result(doc, ix)
        }
    })?;
    Ok(json!({ "selected": args.required_text("view")? }))
}

/// Close a view; a grid's changes not applied are lost.
pub(super) fn close_view(ide: &Model<Ide>, args: &ToolArgs) -> anyhow::Result<Value> {
    let workspace = resolve(ide, args)?;
    let target = view_target(&*workspace.read(), args.required_text("view")?)?;
    workspace.update(|w| match target {
        ViewTarget::Document(id) => w.close_document(id, Unsaved::Keep, *AGENTS),
        ViewTarget::Result(id) => w.close_results(result_place(w, id)?.0),
    })?;
    Ok(json!({ "closed": args.required_text("view")? }))
}

/// A grid written as csv, json or text in columns: to `path` when given, else returned.
/// The file is this machine's, unless `save_on` is `project`: then a remote project's
/// machine writes it. Else a remote project's grid is read from its copy here.
pub(super) async fn export_view(ide: &Model<Ide>, args: &ToolArgs) -> anyhow::Result<Value> {
    let name = args.required_text("format")?;
    let format = ExportFormat::named(name).ok_or_else(|| anyhow::anyhow!("Unknown format {name}; use csv, json or text"))?;
    let on_project_machine = match args.text("save_on").unwrap_or("local") {
        "local" => false,
        "project" => true,
        other => anyhow::bail!("Unknown save_on {other}; use local or project"),
    };
    let view = args.required_text("view")?;
    let (remote, ix) = ide.update(|ide| {
        let ix = ide.project_index(args.text("project"))?;
        anyhow::Ok((ide.projects()[ix].remote().cloned(), ix))
    })?;
    if let Some(remote) = remote.as_ref().filter(|_| on_project_machine) {
        let mut forwarded = args.all().as_object().cloned().unwrap_or_default();
        forwarded.insert("project".into(), ide.read().projects()[ix].path().to_string_lossy().into());
        forwarded.insert("save_on".into(), "local".into());
        return remote.call_tool(Tool::ExportView.name().to_string(), Value::Object(forwarded)).await;
    }
    let (text, rows) = match remote {
        Some(remote) => export_grid(&*remote.state(), view, format)?,
        None => ide.update(|ide| export_grid(&*super::target::project_workspace(ide, ix, args)?.read(), view, format))?,
    };
    match args.path("path") {
        Some(path) => {
            std::fs::write(&path, text).map_err(|error| anyhow::anyhow!("Could not write {}: {error}", path.display()))?;
            Ok(json!({ "path": path, "rows": rows }))
        }
        None => Ok(json!({ "text": text, "rows": rows })),
    }
}

/// The grid of the view named `name` in `format`, and how many rows it has.
fn export_grid(w: &dyn WorkspaceState, name: &str, format: ExportFormat) -> anyhow::Result<(String, usize)> {
    let target = view_target(w, name)?;
    let grid = w.view_at(target).ok_or_else(|| anyhow::anyhow!("The view closed"))?.grid().ok_or_else(|| anyhow::anyhow!("The view shows text, not rows"))?;
    Ok((format.write(grid), grid.rows.len()))
}

/// Wait until the plugin's work and the query that runs are done; whether they are.
async fn wait_for_plugin(workspace: &Model<Workspace>, timeout: Duration) -> bool {
    wait_until(timeout, || {
        let w = workspace.read();
        w.plugin_work().pending == 0 && w.running().is_none()
    })
    .await
}

/// Wait until the children of `item` (the top items for `None`) are read.
async fn wait_for_tree(workspace: &Model<Workspace>, item: Option<&str>, timeout: Duration) -> bool {
    wait_until(timeout, || {
        let w = workspace.read();
        let Some(tree) = w.plugin_tree() else {
            return true;
        };
        match item {
            None => !tree.loading,
            Some(id) => tree.roots.as_deref().and_then(|roots| TreeNode::find(roots, id)).is_none_or(|node| !node.loading),
        }
    })
    .await
}

/// The children of `item`, or the top items, with their actions.
fn tree_json(w: &Workspace, item: Option<&str>) -> anyhow::Result<Value> {
    let tree = w.plugin_tree().ok_or_else(|| anyhow::anyhow!("This project shows no tree; it has files: use list_files"))?;
    let (children, error) = match item {
        None => (tree.roots.as_deref(), tree.error.clone()),
        Some(id) => {
            let roots = tree.roots.as_deref().unwrap_or_default();
            let node = TreeNode::find(roots, id).ok_or_else(|| anyhow::anyhow!("No item {id} in the tree; get_tree its parent first"))?;
            (node.children.as_deref(), node.error.clone())
        }
    };
    let items: Vec<Value> = children.unwrap_or_default().iter().map(node_json).collect();
    Ok(json!({ "title": tree.title, "item": item, "items": items, "error": error, "loading": children.is_none() && error.is_none() }))
}

fn node_json(node: &TreeNode) -> Value {
    json!({
        "id": node.item.id,
        "label": node.item.label,
        "detail": node.item.detail,
        "kind": node.item.kind,
        "expandable": node.item.expandable,
        "actions": node.actions.iter().map(action_json).collect::<Vec<_>>(),
    })
}

fn action_json(action: &ItemAction) -> Value {
    json!({ "id": action.id, "label": action.label, "default": action.default })
}

/// Apply one edit of edit_view's `edits` to the grid of view `target`.
fn apply_edit(w: &mut Workspace, target: ViewTarget, edit: &Value) -> anyhow::Result<()> {
    if let Some(set) = edit.get("set") {
        let row = set.get("row").and_then(Value::as_u64).ok_or_else(|| anyhow::anyhow!("`set` needs its `row`"))? as usize;
        let column = column_index(w.view(target)?, set.get("column"))?;
        let value = set.get("value").and_then(Value::as_str).map(str::to_string);
        return w.edit_grid(target, GridEdit::SetCell { row, column, value });
    }
    if let Some(values) = edit.get("add_row") {
        w.edit_grid(target, GridEdit::AddRow)?;
        let row = w.view(target)?.grid().map_or(0, |grid| grid.rows.len().saturating_sub(1));
        for (name, value) in values.as_object().into_iter().flatten() {
            let column = column_index(w.view(target)?, Some(&json!(name)))?;
            w.edit_grid(target, GridEdit::SetCell { row, column, value: value.as_str().map(str::to_string) })?;
        }
        return Ok(());
    }
    if let Some(rows) = edit.get("delete_rows").and_then(Value::as_array) {
        let rows = rows.iter().filter_map(Value::as_u64).map(|row| row as usize).collect();
        return w.edit_grid(target, GridEdit::DeleteRows { rows });
    }
    if edit.get("revert").is_some() {
        return w.edit_grid(target, GridEdit::Revert);
    }
    anyhow::bail!("Unknown edit {edit}; use set, add_row, delete_rows or revert")
}

/// The column a call names, by its name or its index.
fn column_index(view: &View, column: Option<&Value>) -> anyhow::Result<usize> {
    let grid = view.grid().ok_or_else(|| anyhow::anyhow!("The view shows text"))?;
    match column {
        Some(Value::Number(index)) => index.as_u64().map(|index| index as usize).filter(|index| *index < grid.columns.len()).ok_or_else(|| anyhow::anyhow!("No column {index}")),
        Some(Value::String(name)) => grid.columns.iter().position(|c| c.name.eq_ignore_ascii_case(name)).ok_or_else(|| anyhow::anyhow!("No column {name}")),
        _ => anyhow::bail!("Name the `column`, by its name or its index"),
    }
}

/// The views open: the documents' first, then the results of the queries that ran.
fn view_targets(w: &Workspace) -> Vec<ViewTarget> {
    let documents = w.docs().iter().filter(|doc| doc.view().is_some()).map(|doc| ViewTarget::Document(doc.id()));
    let results = w.docs().iter().flat_map(|doc| doc.results().iter()).map(|result| ViewTarget::Result(result.id));
    documents.chain(results).collect()
}

/// The query whose run made result `id`, and the result's index among its results.
fn result_place(w: &Workspace, id: u64) -> anyhow::Result<(DocumentId, usize)> {
    w.docs().iter().find_map(|doc| Some((doc.id(), doc.results().position(|result| result.id == id)?))).ok_or_else(|| anyhow::anyhow!("The view closed"))
}

/// What a call names a view by: a document's title, or a result's id.
fn view_name(w: &Workspace, target: ViewTarget) -> String {
    match target {
        ViewTarget::Document(id) => w.document(id).map(|doc| doc.title.clone()).unwrap_or_default(),
        ViewTarget::Result(id) => result_view_id(id),
    }
}

/// The view a call names: a result's id (`view:3`), else a document's title.
fn view_target(w: &dyn WorkspaceState, name: &str) -> anyhow::Result<ViewTarget> {
    if let Some(result) = w.docs().iter().flat_map(|doc| doc.results().iter()).find(|result| result_view_id(result.id) == name) {
        return Ok(ViewTarget::Result(result.id));
    }
    let doc = w.docs().iter().filter(|doc| doc.view().is_some()).find(|doc| doc.title.eq_ignore_ascii_case(name));
    doc.map(|doc| ViewTarget::Document(doc.id())).ok_or_else(|| anyhow::anyhow!("No view {name}; list_views lists them"))
}

/// The query document a call names, by its title or its path.
fn document(w: &Workspace, name: &str) -> anyhow::Result<DocumentId> {
    let doc = w.docs().iter().find(|doc| doc.title.eq_ignore_ascii_case(name) || doc.path.to_string_lossy() == name);
    doc.map(|doc| doc.id()).ok_or_else(|| anyhow::anyhow!("No document {name} is open; list_query_contexts lists the queries"))
}

/// What list_views says of a view.
fn view_summary(w: &Workspace, target: ViewTarget) -> Option<Value> {
    let view = w.view_at(target)?;
    let place = match target {
        ViewTarget::Document(_) => "editor",
        ViewTarget::Result(_) => "results",
    };
    let grid = view.grid();
    Some(json!({
        "view": view_name(w, target),
        "title": view.title,
        "place": place,
        "kind": grid.map_or("text", |_| "grid"),
        "rows": grid.map(|grid| grid.rows.len()),
        "editable": grid.is_some_and(|grid| grid.editable),
        "changed_rows": grid.map_or(0, Grid::change_count),
        "status": view.status,
        "error": view.error,
    }))
}

/// A view: its grid's columns and rows from `offset` (at most `limit`), or its text.
fn view_json(view: &View, target: ViewTarget, offset: usize, limit: usize) -> Value {
    let name = match target {
        ViewTarget::Document(_) => view.title.clone(),
        ViewTarget::Result(id) => result_view_id(id),
    };
    match &view.body {
        ViewBody::Text(text) => json!({ "view": name, "title": view.title, "text": text, "status": view.status, "error": view.error }),
        ViewBody::Grid(grid) => {
            let columns: Vec<Value> = grid
                .columns
                .iter()
                .map(|c| json!({ "name": c.name, "type": c.type_name, "key": c.key, "editable": grid.editable && c.editable }))
                .collect();
            let rows: Vec<Value> = grid
                .rows
                .iter()
                .enumerate()
                .skip(offset)
                .take(limit)
                .map(|(index, row)| {
                    let cells: Vec<Value> = row.cells.iter().map(cell_json).collect();
                    json!({ "row": index, "state": format!("{:?}", row.state).to_lowercase(), "cells": cells })
                })
                .collect();
            json!({
                "view": name,
                "title": view.title,
                "columns": columns,
                "rows": rows,
                "total_rows": grid.rows.len(),
                "truncated": grid.truncated,
                "editable": grid.editable,
                "changed_rows": grid.change_count(),
                "status": view.status,
                "error": view.error,
            })
        }
    }
}

/// A cell as JSON: `null` for no value.
fn cell_json(cell: &code_code_core::plugin::view::Cell) -> Value {
    match cell.null {
        true => Value::Null,
        false => json!(cell.text),
    }
}
