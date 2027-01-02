//! The tools of a project that is a server of data (a SQL server's), which the phone's
//! Data and Query pages use: its tree, its queries and what they returned, and the rows
//! edited there.

use anyhow::{Context as _, Result, bail, ensure};
use code_code_core::plugin::view::{ActionIcon, Cell, Grid, GridColumn, GridRow, ItemIcon, RowState, View, ViewBody};
use code_code_core::workspace::GridEdit;
use code_code_remote_client::Session;
use serde::{Deserialize, Deserializer};
use serde_json::{Value, json};

use super::{Target, call, run};

/// How long the machine is waited for before a query that still runs is asked about
/// again, well within how long an answer of the machine may take.
const RUN_SECONDS: u64 = 20;

/// How long an item's action, or a level of the tree, may take there, within how long an
/// answer of the machine may take.
const ACTION_SECONDS: u64 = 90;

/// Why a machine that names no documents can't show them here.
const TOO_OLD: &str = "Update code-code on the machine to open its queries here.";

/// A level of the project's tree: the items in one, or its top items.
#[derive(Clone, Debug, PartialEq, Deserialize)]
pub struct Level {
    /// What the tree is called (`Databases`).
    pub title: String,
    #[serde(default)]
    pub items: Vec<Item>,
    /// Why the server did not list them.
    #[serde(default)]
    pub error: Option<String>,
    /// Whether the server had not answered yet when the machine did.
    #[serde(default)]
    pub loading: bool,
}

/// An item of the tree: a database, a table, a column.
#[derive(Clone, Debug, PartialEq, Deserialize)]
pub struct Item {
    pub id: String,
    pub label: String,
    /// What is said beside its label (a column's type, a table's row count).
    #[serde(default)]
    pub detail: String,
    /// What it is drawn as.
    #[serde(default)]
    pub icon: ItemIcon,
    #[serde(default)]
    pub expandable: bool,
    #[serde(default)]
    pub actions: Vec<Action>,
}

/// What can be done with an item.
#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
pub struct Action {
    pub id: String,
    pub label: String,
    /// `Other` from a machine too old to say.
    #[serde(default)]
    pub icon: ActionIcon,
    /// Whether it is what a double click on the item does.
    #[serde(default)]
    pub default: bool,
}

/// A document opened there, or shown again.
#[derive(Deserialize)]
struct Shown {
    /// `None` from a machine too old to say.
    #[serde(default)]
    id: Option<String>,
}

impl Shown {
    fn id(self) -> Result<String> {
        self.id.context(TOO_OLD)
    }
}

/// How an action, or a run, went.
#[derive(Deserialize)]
struct Outcome {
    /// Whether it ended before the machine answered.
    done: bool,
    #[serde(default)]
    error: Option<String>,
    #[serde(default)]
    shows: Option<Shown>,
}

impl Outcome {
    /// Fail when it failed, or has not ended yet.
    fn ended(&self) -> Result<()> {
        if let Some(error) = &self.error {
            bail!("{error}");
        }
        ensure!(self.done, "The server is still working on it: look again in a while.");
        Ok(())
    }
}

/// What applying the changes of a grid would do.
#[derive(Deserialize)]
struct Changes {
    statements: String,
}

/// What the queries of a project can run in.
#[derive(Clone, Debug, Default, PartialEq, Eq, Deserialize)]
pub struct Contexts {
    /// What the project calls one (`Database`).
    #[serde(default)]
    pub context_label: String,
    #[serde(default)]
    pub contexts: Vec<String>,
}

/// A document open there, as the tabs of its code-code's editor show it.
#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
pub struct Document {
    /// The name the tools take: another document may have its title.
    pub id: String,
    #[serde(rename = "document")]
    pub title: String,
    pub kind: DocumentKind,
    /// Whether it is the one its code-code shows.
    #[serde(default)]
    pub active: bool,
}

/// What a document is.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DocumentKind {
    /// A text that runs.
    Query,
    /// Rows or a text of the server's (a table's rows, its design).
    View,
}

/// The documents open there; `None` from a machine too old to say.
#[derive(Deserialize)]
struct Documents {
    #[serde(default)]
    documents: Option<Vec<Document>>,
}

/// An open query, as it is now.
#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
pub struct Query {
    /// What it runs in.
    #[serde(default)]
    pub context: Option<String>,
    #[serde(default)]
    pub text: String,
    /// Whether it runs now.
    #[serde(default)]
    pub running: bool,
    /// What its last run left, until closed.
    #[serde(default)]
    pub results: Vec<RunResult>,
    /// Why the project's last run or action failed.
    #[serde(default)]
    pub error: Option<String>,
}

/// A grid or a text a query's run left.
#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
pub struct RunResult {
    /// The name its view is read by.
    pub view: String,
    pub title: String,
    pub kind: ResultKind,
    #[serde(default)]
    pub status: String,
    /// Why what it shows failed.
    #[serde(default)]
    pub error: Option<String>,
}

/// What a result shows.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ResultKind {
    Grid,
    Text,
}

/// Some of a view's rows, or its text, as the machine writes them.
#[derive(Deserialize)]
struct ViewPart {
    title: String,
    /// Its text; `None` for a grid.
    #[serde(default)]
    text: Option<String>,
    #[serde(default)]
    columns: Vec<Column>,
    #[serde(default)]
    rows: Vec<Row>,
    /// How many rows the grid has.
    #[serde(default)]
    total_rows: usize,
    #[serde(default)]
    truncated: bool,
    #[serde(default)]
    editable: bool,
    #[serde(default)]
    status: String,
    #[serde(default)]
    error: Option<String>,
}

/// A column of a grid.
#[derive(Deserialize)]
struct Column {
    name: String,
    #[serde(rename = "type", default)]
    type_name: String,
    #[serde(default)]
    numeric: bool,
    /// Whether it is part of the primary key.
    #[serde(default)]
    key: bool,
    #[serde(default)]
    editable: bool,
}

/// A row of a grid; a cell is `None` for no value.
#[derive(Deserialize)]
struct Row {
    cells: Vec<Option<String>>,
    #[serde(default, deserialize_with = "row_state")]
    state: RowState,
    /// The cells as they were read, for a changed or deleted row.
    #[serde(default)]
    original: Option<Vec<Option<String>>>,
}

/// What happened to a row, as the machine names it.
fn row_state<'de, D: Deserializer<'de>>(deserializer: D) -> Result<RowState, D::Error> {
    let name = String::deserialize(deserializer)?;
    Ok(match name.as_str() {
        "changed" => RowState::Changed,
        "added" => RowState::Added,
        "deleted" => RowState::Deleted,
        _ => RowState::Unchanged,
    })
}

impl From<Column> for GridColumn {
    fn from(column: Column) -> Self {
        let Column { name, type_name, numeric, key, editable } = column;
        Self { numeric, key, editable, ..Self::new(name, type_name) }
    }
}

impl From<Row> for GridRow {
    fn from(row: Row) -> Self {
        let cells = |cells: Vec<Option<String>>| cells.into_iter().map(|cell| cell.map_or_else(Cell::null, Cell::text)).collect();
        Self { cells: cells(row.cells), state: row.state, original: row.original.map(cells) }
    }
}

/// Rows of a view, and how many it has.
pub struct ViewRows {
    /// The view, a grid with only the rows read.
    pub view: View,
    pub total: usize,
}

impl ViewRows {
    /// What the machine said of the view named `name`.
    fn new(name: String, part: ViewPart) -> Self {
        let ViewPart { title, text, columns, rows, total_rows, truncated, editable, status, error } = part;
        let body = match text {
            Some(text) => ViewBody::Text(text),
            None => ViewBody::Grid(Grid { columns: columns.into_iter().map(Into::into).collect(), rows: rows.into_iter().map(Into::into).collect(), truncated, editable }),
        };
        Self { view: View { key: name, title, body, status, error }, total: total_rows }
    }
}

/// The items in `item` of `target`'s tree (its top ones when `None`), read from the
/// server the first time, and each time when `again`.
pub async fn level(session: Session, target: Target, item: Option<String>, again: bool) -> Result<Level> {
    let mut args = json!({ "project": target.project.path, "timeout_seconds": ACTION_SECONDS });
    if let Some(item) = item {
        args["item"] = json!(item);
    }
    let tool = match again {
        true => "refresh_tree",
        false => "get_tree",
    };
    call(&session, &target, tool, args).await
}

/// Do `action` of `item` there: the id of the document it opened or showed again, if any.
pub async fn act(session: Session, target: Target, item: String, action: String) -> Result<Option<String>> {
    let args = json!({ "project": target.project.path, "item": item, "action": action, "timeout_seconds": ACTION_SECONDS });
    let outcome: Outcome = call(&session, &target, "run_tree_action", args).await?;
    outcome.ended()?;
    outcome.shows.map(Shown::id).transpose()
}

/// The queries and the rows or texts of their own open in `target`.
pub async fn documents(session: Session, target: Target) -> Result<Vec<Document>> {
    let listed: Documents = call(&session, &target, "list_views", json!({ "project": target.project.path })).await?;
    listed.documents.context(TOO_OLD)
}

/// What the queries of `target` can run in, as the server says now.
pub async fn contexts(session: Session, target: Target) -> Result<Contexts> {
    call(&session, &target, "list_query_contexts", json!({ "project": target.project.path })).await
}

/// The query `document`.
pub async fn query(session: Session, target: Target, document: String) -> Result<Query> {
    call(&session, &target, "get_query", json!({ "project": target.project.path, "document": document })).await
}

/// Open a query with `text`, which runs in `context`, or in the project's default one: its id.
pub async fn open_query(session: Session, target: Target, text: String, context: Option<String>) -> Result<String> {
    let mut args = json!({ "project": target.project.path, "text": text });
    if let Some(context) = context {
        args["context"] = json!(context);
    }
    let opened: Shown = call(&session, &target, "open_query", args).await?;
    opened.id()
}

/// Close `document`: a query's text and results are lost, a grid's changes not applied too.
pub async fn close(session: Session, target: Target, document: Document) -> Result<()> {
    let (tool, args) = match document.kind {
        DocumentKind::Query => ("close_query", json!({ "project": target.project.path, "document": document.id })),
        DocumentKind::View => ("close_view", json!({ "project": target.project.path, "view": document.id })),
    };
    run(&session, &target, tool, args).await.map(drop)
}

/// Make `text` the whole text of the query `document`.
pub async fn set_query_text(session: Session, target: Target, document: String, text: String) -> Result<()> {
    run(&session, &target, "set_query_text", json!({ "project": target.project.path, "document": document, "text": text })).await.map(drop)
}

/// Run the query `document` in `context` from now on.
pub async fn set_query_context(session: Session, target: Target, document: String, context: String) -> Result<()> {
    run(&session, &target, "set_query_context", json!({ "project": target.project.path, "document": document, "context": context })).await.map(drop)
}

/// Run the query `document`, or `only` a part of its text: whether it ended before the
/// machine answered, which a query that takes long does not.
pub async fn run_query(session: Session, target: Target, document: String, only: Option<String>) -> Result<bool> {
    let mut args = json!({ "project": target.project.path, "document": document, "max_rows": 0, "timeout_seconds": RUN_SECONDS });
    if let Some(only) = only {
        args["text"] = json!(only);
    }
    let outcome: Outcome = call(&session, &target, "run_query", args).await?;
    match outcome.error {
        Some(error) => Err(anyhow::anyhow!(error)),
        None => Ok(outcome.done),
    }
}

/// Ask the server to stop the query that runs.
pub async fn cancel_query(session: Session, target: Target) -> Result<()> {
    run(&session, &target, "cancel_query", json!({ "project": target.project.path })).await.map(drop)
}

/// Close the results the run of a query left, named by `view`, one of them.
pub async fn close_results(session: Session, target: Target, view: String) -> Result<()> {
    run(&session, &target, "close_view", json!({ "project": target.project.path, "view": view })).await.map(drop)
}

/// The view named `view`, a grid with at most `limit` of its rows, from `offset`.
pub async fn view(session: Session, target: Target, view: String, offset: usize, limit: usize) -> Result<ViewRows> {
    let part: ViewPart = call(&session, &target, "get_view", json!({ "project": target.project.path, "view": view, "offset": offset, "limit": limit })).await?;
    Ok(ViewRows::new(view, part))
}

/// Change the rows of the grid named `view` as each of `edits` says; nothing reaches the
/// server until applied.
pub async fn edit_view(session: Session, target: Target, view: String, edits: Vec<GridEdit>) -> Result<()> {
    let edits: Vec<Value> = edits.into_iter().map(edit_json).collect();
    run(&session, &target, "edit_view", json!({ "project": target.project.path, "view": view, "edits": edits })).await.map(drop)
}

/// `edit` as the tool takes it.
fn edit_json(edit: GridEdit) -> Value {
    match edit {
        GridEdit::SetCell { row, column, value } => json!({ "set": { "row": row, "column": column, "value": value } }),
        GridEdit::AddRow => json!({ "add_row": {} }),
        GridEdit::DeleteRows { rows } => json!({ "delete_rows": rows }),
        GridEdit::Revert => json!({ "revert": true }),
    }
}

/// The statements that would apply the changes of the grid named `view`.
pub async fn view_changes(session: Session, target: Target, view: String) -> Result<String> {
    let changes: Changes = call(&session, &target, "get_view_changes", json!({ "project": target.project.path, "view": view })).await?;
    Ok(changes.statements)
}

/// Apply the changes of the grid named `view`, all or none, which is read again after.
pub async fn apply_view_changes(session: Session, target: Target, view: String) -> Result<()> {
    let outcome: Outcome = call(&session, &target, "apply_view_changes", json!({ "project": target.project.path, "view": view, "timeout_seconds": ACTION_SECONDS })).await?;
    outcome.ended()
}

/// Have the server read the view named `view` again.
pub async fn refresh_view(session: Session, target: Target, view: String) -> Result<()> {
    let outcome: Outcome = call(&session, &target, "refresh_view", json!({ "project": target.project.path, "view": view, "timeout_seconds": ACTION_SECONDS })).await?;
    outcome.ended()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_grid_is_read_with_what_changed_in_it() {
        let part: ViewPart = serde_json::from_value(json!({
            "view": "doc:1", "title": "dbo.orders", "total_rows": 7, "editable": true,
            "columns": [{ "name": "id", "type": "int", "numeric": true, "key": true, "editable": false }],
            "rows": [{ "row": 0, "state": "changed", "cells": [null], "original": ["1"] }, { "row": 1, "state": "unchanged", "cells": ["2"] }],
        }))
        .unwrap();
        let ViewRows { view, total } = ViewRows::new("doc:1".into(), part);
        let grid = view.grid().unwrap();
        assert_eq!((total, grid.columns[0].numeric, grid.change_count()), (7, true, 1));
        assert!(grid.rows[0].is_changed(0) && grid.rows[0].cells[0].null);
        assert_eq!(grid.rows[1], GridRow::new(vec![Cell::text("2")]));
    }
}
