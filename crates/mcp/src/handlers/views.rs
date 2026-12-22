//! MCP access to what a project's plugin shows besides files (a SQL server's): the tree in
//! place of the explorer and its items' actions, the texts it runs (queries) in a context
//! (a database), and its views (a query's results, a table's rows, its design), whose
//! grids are edited, then applied.

use std::time::Duration;

use code_code_core::events::DocumentId;
use code_code_core::handle::WorkspaceHandle;
use code_code_core::plugin::export::ExportFormat;
use code_code_core::plugin::view::{Cell, Grid, GridRow, ItemAction, TreeNode, View, ViewBody};
use code_code_core::runtime::Model;
use code_code_core::workspace::{Document, GridEdit, Unsaved, ViewTarget, Workspace, WorkspaceState, document_name, result_view_id};
use serde_json::{Value, json};

use super::editing::line_feeds;
use super::{AGENTS, Target, timeout, wait_until};
use crate::tools::{defaults, field_text};
use crate::{Tool, ToolArgs};

/// The children of `item` (the top items when none is named), read the first time.
pub(super) async fn get_tree(target: &Target, args: &ToolArgs) -> anyhow::Result<Value> {
    let workspace = target.workspace()?;
    let item = args.text("item").map(str::to_string);
    if let Some(item) = &item {
        workspace.update(|w| w.expand_tree_item(item))?;
    }
    wait_for_tree(&workspace, item.as_deref(), timeout(args, defaults::TREE_TIMEOUT)).await;
    tree_json(&workspace.read(), item.as_deref())
}

/// Read the children of `item` (the whole tree when none is named) again.
pub(super) async fn refresh_tree(target: &Target, args: &ToolArgs) -> anyhow::Result<Value> {
    let workspace = target.workspace()?;
    let item = args.text("item").map(str::to_string);
    workspace.update(|w| w.refresh_tree_item(item.as_deref()));
    wait_for_tree(&workspace, item.as_deref(), timeout(args, defaults::TREE_TIMEOUT)).await;
    tree_json(&workspace.read(), item.as_deref())
}

/// Do an action of a tree item, then answer what it opened once it is done.
pub(super) async fn run_tree_action(target: &Target, args: &ToolArgs) -> anyhow::Result<Value> {
    let workspace = target.workspace()?;
    let (item, action) = (args.required_text("item")?, args.required_text("action")?);
    let before = view_targets(&workspace.read());
    workspace.update(|w| w.run_item_action(item, action))?;
    let done = wait_for_plugin(&workspace, timeout(args, defaults::VIEW_TIMEOUT)).await;
    let w = workspace.read();
    let opened: Vec<Value> = view_targets(&w).into_iter().filter(|target| !before.contains(target)).filter_map(|target| view_summary(&w, target)).collect();
    Ok(json!({
        "done": done,
        "error": w.plugin_work().error,
        "opened": opened,
        "shows": shown_json(&w),
        "active_document": w.docs().active().map(|doc| doc.title.clone()),
        "status": w.status(),
    }))
}

/// The document the last tree item's action opened or showed again: a query, and how many
/// results its run gave, or a view.
fn shown_json(w: &Workspace) -> Option<Value> {
    let doc = w.document(w.plugin_work().shown?)?;
    Some(json!({ "id": document_name(doc.id()), "document": doc.title, "kind": document_kind(doc), "results": doc.results().len() }))
}

/// What a document of a server's project is: a text that runs, or a view.
fn document_kind(doc: &Document) -> &'static str {
    doc.view().map_or("query", |_| "view")
}

/// Run a query document, or `text` in `context`, and answer its results once it is done.
pub(super) async fn run_query(target: &Target, args: &ToolArgs) -> anyhow::Result<Value> {
    let workspace = target.workspace()?;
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
    let done = wait_for_plugin(&workspace, timeout(args, defaults::QUERY_TIMEOUT)).await;
    let w = workspace.read();
    let (offset, limit) = (0, args.count("max_rows").unwrap_or(defaults::VIEW_ROWS));
    let doc = w.document(source).ok_or_else(|| anyhow::anyhow!("The query was closed"))?;
    let results: Vec<Value> = doc.results().iter().map(|result| view_json(&result.view, ViewTarget::Result(result.id), offset, limit)).collect();
    Ok(json!({ "done": done, "error": w.plugin_work().error, "document": doc.title, "results": results }))
}

/// Open a new query, in `context` or the project's default one.
pub(super) fn open_query(target: &Target, args: &ToolArgs) -> anyhow::Result<Value> {
    let workspace = target.workspace()?;
    let text = args.text("text").unwrap_or_default().to_string();
    let id = workspace.update(|w| w.new_text(text, args.text("context").map(str::to_string), false))?;
    let w = workspace.read();
    let doc = w.document(id).ok_or_else(|| anyhow::anyhow!("The query closed at once"))?;
    Ok(json!({ "id": document_name(id), "document": doc.title, "context": doc.context() }))
}

pub(super) fn cancel_query(target: &Target) -> anyhow::Result<Value> {
    let workspace = target.workspace()?;
    workspace.update(Workspace::cancel_run)?;
    Ok(json!({ "cancelling": true }))
}

/// The contexts queries run in (the databases), and each open query's.
pub(super) async fn list_query_contexts(target: &Target) -> anyhow::Result<Value> {
    let workspace = target.workspace()?;
    let (contexts, runner) = {
        let w = workspace.read();
        (w.contexts(), w.text_runner())
    };
    let runner = runner.ok_or_else(|| anyhow::anyhow!("This project does not run queries"))?;
    let contexts = contexts.await?;
    let w = workspace.read();
    let queries: Vec<Value> = w.docs().iter().filter(|doc| doc.is_scratch()).map(|doc| json!({ "id": document_name(doc.id()), "document": doc.title, "context": doc.context() })).collect();
    Ok(json!({ "context_label": runner.context_label, "contexts": contexts, "queries": queries }))
}

pub(super) fn set_query_context(target: &Target, args: &ToolArgs) -> anyhow::Result<Value> {
    let workspace = target.workspace()?;
    let id = document(&workspace.read(), args.required_text("document")?)?;
    let context = args.required_text("context")?.to_string();
    workspace.update(|w| w.set_document_context(id, Some(context.clone())))?;
    Ok(json!({ "document": args.required_text("document")?, "context": context }))
}

/// An open query: its text, whether it runs, and what its last run left.
pub(super) fn get_query(target: &Target, args: &ToolArgs) -> anyhow::Result<Value> {
    let workspace = target.workspace()?;
    let w = workspace.read();
    let doc = query(&w, args.required_text("document")?)?;
    let results: Vec<Value> = doc.results().iter().filter_map(|result| view_summary(&w, ViewTarget::Result(result.id))).collect();
    Ok(json!({
        "document": doc.title,
        "context": doc.context(),
        "text": doc.text(),
        "running": w.running().is_some_and(|running| running.source == Some(doc.id())),
        "results": results,
        "error": w.plugin_work().error,
    }))
}

/// Replace a query's whole text, as an editor of it does.
pub(super) fn set_query_text(target: &Target, args: &ToolArgs) -> anyhow::Result<Value> {
    let workspace = target.workspace()?;
    let text = line_feeds(args.required_string("text")?);
    let (id, title) = query_named(&workspace, args)?;
    workspace.update(|w| w.set_document_text(id, text, *AGENTS));
    Ok(json!({ "document": title }))
}

pub(super) fn close_query(target: &Target, args: &ToolArgs) -> anyhow::Result<Value> {
    let workspace = target.workspace()?;
    let (id, title) = query_named(&workspace, args)?;
    workspace.update(|w| w.close_document(id, Unsaved::Keep, *AGENTS))?;
    Ok(json!({ "closed": title }))
}

/// What may be typed at a place of a query.
pub(super) async fn get_query_completions(target: &Target, args: &ToolArgs) -> anyhow::Result<Value> {
    let workspace = target.workspace()?;
    let completions = {
        let w = workspace.read();
        let id = document(&w, args.required_text("document")?)?;
        let length = w.document(id).and_then(|doc| doc.text()).map_or(0, str::len);
        w.completions(id, args.count("offset").unwrap_or(length))
    };
    let completions = completions.await?;
    let limit = args.count("limit").unwrap_or(defaults::VIEW_ROWS);
    Ok(json!({ "completions": completions.iter().take(limit).map(|c| json!({ "label": c.label, "kind": c.kind, "detail": c.detail, "insert": c.insert })).collect::<Vec<_>>(), "total": completions.len() }))
}

/// The views open: in the editor (a table's rows, its design) and the bottom panel
/// (results); and the documents open, the queries that show no view yet too.
pub(super) fn list_views(target: &Target) -> anyhow::Result<Value> {
    let workspace = target.workspace()?;
    let w = workspace.read();
    let views: Vec<Value> = view_targets(&w).into_iter().filter_map(|target| view_summary(&w, target)).collect();
    let active = w.docs().active();
    let documents: Vec<Value> = w
        .docs()
        .iter()
        .filter(|doc| doc.is_scratch() || doc.view().is_some())
        .map(|doc| {
            json!({
                "id": document_name(doc.id()),
                "document": doc.title,
                "kind": document_kind(doc),
                "context": doc.context(),
                "active": active.is_some_and(|active| active.id() == doc.id()),
            })
        })
        .collect();
    Ok(json!({ "documents": documents, "views": views, "active_document": active.map(|doc| doc.title.clone()) }))
}

/// A view's rows (from `offset`, at most `limit`) or text.
pub(super) fn get_view(target: &Target, args: &ToolArgs) -> anyhow::Result<Value> {
    let workspace = target.workspace()?;
    let w = workspace.read();
    let target = view_target(&*w, args.required_text("view")?)?;
    let view = w.view(target)?;
    Ok(view_json(view, target, args.count("offset").unwrap_or(0), args.count("limit").unwrap_or(defaults::VIEW_ROWS)))
}

/// Change cells, add and delete rows of an editable grid, or revert it; nothing is
/// applied until apply_view_changes.
pub(super) fn edit_view(target: &Target, args: &ToolArgs) -> anyhow::Result<Value> {
    let workspace = target.workspace()?;
    let target = view_target(&*workspace.read(), args.required_text("view")?)?;
    let edits = args.value("edits").and_then(Value::as_array).ok_or_else(|| anyhow::anyhow!("`edits` is required: a list of edits"))?;
    for edit in edits {
        workspace.update(|w| {
            for edit in grid_edits(grid_of(w.view(target)?)?, edit)? {
                w.edit_grid(target, edit)?;
            }
            anyhow::Ok(())
        })?;
    }
    let w = workspace.read();
    let grid = grid_of(w.view(target)?)?;
    Ok(json!({ "view": view_name(&w, target), "rows": grid.rows.len(), "changed_rows": grid.change_count() }))
}

/// The statements that would apply a grid's changes.
pub(super) fn get_view_changes(target: &Target, args: &ToolArgs) -> anyhow::Result<Value> {
    let workspace = target.workspace()?;
    let w = workspace.read();
    let target = view_target(&*w, args.required_text("view")?)?;
    Ok(json!({ "statements": w.describe_changes(target)? }))
}

/// Apply a grid's changes, all or none, and answer the view as it is read again.
pub(super) async fn apply_view_changes(target: &Target, args: &ToolArgs) -> anyhow::Result<Value> {
    let workspace = target.workspace()?;
    let target = view_target(&*workspace.read(), args.required_text("view")?)?;
    workspace.update(|w| w.apply_changes(target))?;
    let done = wait_for_plugin(&workspace, timeout(args, defaults::VIEW_TIMEOUT)).await;
    let w = workspace.read();
    if let Some(error) = &w.plugin_work().error {
        anyhow::bail!("Nothing was applied: {error}");
    }
    Ok(json!({ "done": done, "status": w.status(), "view": view_summary(&w, target) }))
}

pub(super) async fn refresh_view(target: &Target, args: &ToolArgs) -> anyhow::Result<Value> {
    let workspace = target.workspace()?;
    let target = view_target(&*workspace.read(), args.required_text("view")?)?;
    workspace.update(|w| w.refresh_view(target))?;
    let done = wait_for_plugin(&workspace, timeout(args, defaults::VIEW_TIMEOUT)).await;
    let w = workspace.read();
    Ok(json!({ "done": done, "error": w.plugin_work().error, "view": view_summary(&w, target) }))
}

/// Show a view: its document's tab, or a result under the query that ran.
pub(super) fn select_view(target: &Target, args: &ToolArgs) -> anyhow::Result<Value> {
    let workspace = target.workspace()?;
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
pub(super) fn close_view(target: &Target, args: &ToolArgs) -> anyhow::Result<Value> {
    let workspace = target.workspace()?;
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
pub(super) async fn export_view(target: &Target, args: &ToolArgs) -> anyhow::Result<Value> {
    let name = args.required_text("format")?;
    let format = ExportFormat::named(name).ok_or_else(|| anyhow::anyhow!("Unknown format {name}; use csv, json or text"))?;
    let on_project_machine = match args.text("save_on").unwrap_or("local") {
        "local" => false,
        "project" => true,
        other => anyhow::bail!("Unknown save_on {other}; use local or project"),
    };
    let view = args.required_text("view")?;
    let handle = target.handle()?;
    if let WorkspaceHandle::Remote(remote) = handle.clone()
        && on_project_machine
    {
        let mut forwarded = args.all().as_object().cloned().unwrap_or_default();
        forwarded.insert("project".into(), target.label());
        forwarded.insert("save_on".into(), "local".into());
        return remote.call_tool(Tool::ExportView.name().to_string(), Value::Object(forwarded)).await;
    }
    let destination = target.optional_path(args, "path")?;
    let (text, rows) = export_grid(&*handle.read(), view, format)?;
    match destination {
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
        "icon": node.item.icon,
        "expandable": node.item.expandable,
        "actions": node.actions.iter().map(action_json).collect::<Vec<_>>(),
    })
}

fn action_json(action: &ItemAction) -> Value {
    json!({ "id": action.id, "label": action.label, "default": action.default })
}

/// The grid `view` shows, for the tools that edit one.
fn grid_of(view: &View) -> anyhow::Result<&Grid> {
    view.grid().ok_or_else(|| anyhow::anyhow!("The view shows text"))
}

/// What `edit`, one of edit_view's `edits`, does to `grid`.
fn grid_edits(grid: &Grid, edit: &Value) -> anyhow::Result<Vec<GridEdit>> {
    if let Some(set) = edit.get("set") {
        let row = set.get("row").and_then(Value::as_u64).ok_or_else(|| anyhow::anyhow!("`set` needs its `row`"))? as usize;
        let column = column_index(grid, set.get("column"))?;
        let value = set.get("value").ok_or_else(|| anyhow::anyhow!("`set` needs its `value`: null for a missing one"))?;
        return Ok(vec![GridEdit::SetCell { row, column, value: field_text(value) }]);
    }
    if let Some(values) = edit.get("add_row") {
        let row = grid.rows.len();
        let mut edits = vec![GridEdit::AddRow];
        for (name, value) in values.as_object().into_iter().flatten() {
            let column = column_index(grid, Some(&json!(name)))?;
            edits.push(GridEdit::SetCell { row, column, value: field_text(value) });
        }
        return Ok(edits);
    }
    if let Some(rows) = edit.get("delete_rows").and_then(Value::as_array) {
        let rows = rows.iter().filter_map(Value::as_u64).map(|row| row as usize).collect();
        return Ok(vec![GridEdit::DeleteRows { rows }]);
    }
    if edit.get("revert").is_some() {
        return Ok(vec![GridEdit::Revert]);
    }
    anyhow::bail!("Unknown edit {edit}; use set, add_row, delete_rows or revert")
}

/// The column of `grid` a call names, by its name or its index.
fn column_index(grid: &Grid, column: Option<&Value>) -> anyhow::Result<usize> {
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

/// The document `target` shows in: the query whose run made it, or its own.
fn shown_in(w: &Workspace, target: ViewTarget) -> Option<&Document> {
    let id = match target {
        ViewTarget::Document(id) => id,
        ViewTarget::Result(id) => result_place(w, id).ok()?.0,
    };
    w.document(id)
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

/// The view a call names: a result's id (`view:3`), else a document's id or title.
fn view_target(w: &dyn WorkspaceState, name: &str) -> anyhow::Result<ViewTarget> {
    if let Some(result) = w.docs().iter().flat_map(|doc| doc.results().iter()).find(|result| result_view_id(result.id) == name) {
        return Ok(ViewTarget::Result(result.id));
    }
    let doc = named(w.docs().iter().filter(|doc| doc.view().is_some()), name);
    doc.map(|doc| ViewTarget::Document(doc.id())).ok_or_else(|| anyhow::anyhow!("No view {name}; list_views lists them"))
}

/// The one of `docs` a call names, by its id, else the first with that title.
fn named<'a>(mut docs: impl Iterator<Item = &'a Document> + Clone, name: &str) -> Option<&'a Document> {
    docs.clone().find(|doc| document_name(doc.id()) == name).or_else(|| docs.find(|doc| doc.title.eq_ignore_ascii_case(name)))
}

/// The query document a call names, by its id, its title or its path.
fn document(w: &Workspace, name: &str) -> anyhow::Result<DocumentId> {
    let doc = named(w.docs().iter(), name).or_else(|| w.docs().iter().find(|doc| doc.path.to_string_lossy() == name));
    doc.map(|doc| doc.id()).ok_or_else(|| anyhow::anyhow!("No document {name} is open; list_query_contexts lists the queries"))
}

/// The query of this name, by its id or its title.
fn query<'a>(w: &'a Workspace, name: &str) -> anyhow::Result<&'a Document> {
    let doc = named(w.docs().iter().filter(|doc| doc.is_scratch()), name);
    doc.ok_or_else(|| anyhow::anyhow!("No query {name} is open; list_query_contexts lists the queries"))
}

/// The query a call's `document` names, and its title.
fn query_named(workspace: &Model<Workspace>, args: &ToolArgs) -> anyhow::Result<(DocumentId, String)> {
    let w = workspace.read();
    let doc = query(&w, args.required_text("document")?)?;
    Ok((doc.id(), doc.title.clone()))
}

/// What list_views says of a view.
fn view_summary(w: &Workspace, target: ViewTarget) -> Option<Value> {
    let view = w.view_at(target)?;
    let place = match target {
        ViewTarget::Document(_) => "editor",
        ViewTarget::Result(_) => "results",
    };
    let grid = view.grid();
    let shown_in = shown_in(w, target);
    Some(json!({
        "view": view_name(w, target),
        "title": view.title,
        "document": shown_in.map(|doc| doc.title.clone()),
        "document_id": shown_in.map(|doc| document_name(doc.id())),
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
                .map(|c| json!({ "name": c.name, "type": c.type_name, "numeric": c.numeric, "key": c.key, "editable": grid.editable && c.editable }))
                .collect();
            let rows: Vec<Value> = grid
                .rows
                .iter()
                .enumerate()
                .skip(offset)
                .take(limit)
                .map(|(index, row)| row_json(index, row))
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

/// The row of a grid at `index`: its cells, and as they were read once it was changed or deleted.
fn row_json(index: usize, row: &GridRow) -> Value {
    let cells = |cells: &[Cell]| cells.iter().map(cell_json).collect::<Vec<_>>();
    let mut json = json!({ "row": index, "state": format!("{:?}", row.state).to_lowercase(), "cells": cells(&row.cells) });
    if let Some(original) = &row.original {
        json["original"] = json!(cells(original));
    }
    json
}

/// A cell as JSON: `null` for no value.
fn cell_json(cell: &Cell) -> Value {
    match cell.null {
        true => Value::Null,
        false => json!(cell.text),
    }
}

#[cfg(test)]
mod tests {
    use code_code_core::plugin::view::{Cell, Grid, GridColumn, GridRow};
    use code_code_core::workspace::GridEdit;
    use serde_json::{Value, json};

    use super::grid_edits;

    /// What `edit` does to a grid of one row, of the columns Name, Age and Active.
    fn edits(edit: Value) -> anyhow::Result<Vec<GridEdit>> {
        let columns = [("Name", "text"), ("Age", "integer"), ("Active", "boolean")].map(|(name, kind)| GridColumn { editable: true, ..GridColumn::new(name, kind) });
        let row = GridRow::new(["Ada", "36", "true"].map(Cell::text).to_vec());
        grid_edits(&Grid { columns: columns.to_vec(), rows: vec![row], truncated: false, editable: true }, &edit)
    }

    /// A cell of `row` set to `text`; `None` for no value.
    fn set(row: usize, column: usize, text: Option<&str>) -> GridEdit {
        GridEdit::SetCell { row, column, value: text.map(str::to_string) }
    }

    #[test]
    fn a_cell_takes_numbers_and_booleans_and_only_null_empties_it() {
        assert_eq!(edits(json!({ "set": { "row": 0, "column": "age", "value": 42 } })).unwrap(), [set(0, 1, Some("42"))]);
        assert_eq!(edits(json!({ "set": { "row": 0, "column": 2, "value": false } })).unwrap(), [set(0, 2, Some("false"))]);
        assert_eq!(edits(json!({ "set": { "row": 0, "column": "Name", "value": "x" } })).unwrap(), [set(0, 0, Some("x"))]);
        assert_eq!(edits(json!({ "set": { "row": 0, "column": "Name", "value": null } })).unwrap(), [set(0, 0, None)]);
        assert!(edits(json!({ "set": { "row": 0, "column": "Name" } })).unwrap_err().to_string().contains("`value`"));
    }

    #[test]
    fn an_added_row_takes_its_values_after_the_others() {
        let added = edits(json!({ "add_row": { "Name": "Grace", "Age": 85 } })).unwrap();
        assert_eq!(added[0], GridEdit::AddRow);
        assert!(added.contains(&set(1, 0, Some("Grace"))) && added.contains(&set(1, 1, Some("85"))), "{added:?}");
        assert!(edits(json!({ "add_row": { "Nope": 1 } })).is_err());
    }
}
