//! The tools of a project that is a server of data (a SQL server's), which the phone's
//! Data, Query and Results pages use: its tree, its queries and what they returned.

use anyhow::{Result, ensure};
use code_code_core::plugin::view::ItemIcon;
use code_code_remote_client::Session;
use serde::Deserialize;
use serde_json::json;

use super::{Target, call, run};

/// The most rows of a grid read at once.
pub const PAGE_ROWS: usize = 100;

/// How long the machine is waited for before a query that still runs is asked about
/// again, well within how long an answer of the machine may take.
const RUN_SECONDS: u64 = 20;

/// How long an item's action, or a level of the tree, may take there, within how long an
/// answer of the machine may take.
const ACTION_SECONDS: u64 = 90;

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
    /// Whether it is what a double click on the item does.
    #[serde(default)]
    pub default: bool,
}

/// The document an item's action opened there, or showed again.
#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
pub struct Shown {
    pub document: String,
    pub kind: ShownKind,
    /// How many results a query's run left.
    #[serde(default)]
    pub results: usize,
}

/// What a document is.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ShownKind {
    /// A text that runs.
    Query,
    /// Rows or a text of the server's (a table's rows, its design).
    View,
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

/// The queries open and what they can run in.
#[derive(Clone, Debug, Default, PartialEq, Eq, Deserialize)]
pub struct Queries {
    /// What the project calls what a query runs in (`Database`).
    #[serde(default)]
    pub context_label: String,
    #[serde(default)]
    pub contexts: Vec<String>,
    #[serde(default)]
    pub queries: Vec<OpenQuery>,
}

/// An open query, by its title.
#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
pub struct OpenQuery {
    pub document: String,
    #[serde(default)]
    pub context: Option<String>,
}

/// An open query, as it is now.
#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
pub struct Query {
    pub document: String,
    #[serde(default)]
    pub context: Option<String>,
    #[serde(default)]
    pub text: String,
    /// Whether it runs now.
    #[serde(default)]
    pub running: bool,
    /// Why the project's last run or action failed.
    #[serde(default)]
    pub error: Option<String>,
}

/// A grid or a text open there: a query's result, or a document of its own.
#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
pub struct ViewSummary {
    /// The name it is read by.
    pub view: String,
    pub title: String,
    /// The document it shows in: the query whose run made it, or itself.
    pub document: String,
    /// Why what it shows failed.
    #[serde(default)]
    pub error: Option<String>,
}

/// The grids and texts open there.
#[derive(Clone, Debug, Default, PartialEq, Eq, Deserialize)]
pub struct Views {
    #[serde(default)]
    pub views: Vec<ViewSummary>,
    /// The document its code-code shows, if any.
    #[serde(default)]
    pub active_document: Option<String>,
}

/// A view's text, or rows of its grid.
#[derive(Clone, Debug, Default, PartialEq, Deserialize)]
pub struct View {
    /// Its text; `None` for a grid.
    #[serde(default)]
    pub text: Option<String>,
    #[serde(default)]
    pub columns: Vec<Column>,
    #[serde(default)]
    pub rows: Vec<Row>,
    /// How many rows the grid has.
    #[serde(default)]
    pub total_rows: usize,
    /// Whether its rows are changed by editing them.
    #[serde(default)]
    pub editable: bool,
    /// What the project says of it (`42 rows`).
    #[serde(default)]
    pub status: String,
    #[serde(default)]
    pub error: Option<String>,
}

/// A column of a grid.
#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
pub struct Column {
    pub name: String,
    #[serde(rename = "type", default)]
    pub type_name: String,
    /// Whether it is part of the primary key.
    #[serde(default)]
    pub key: bool,
}

/// A row of a grid; a cell is `None` for no value.
#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
pub struct Row {
    pub cells: Vec<Option<String>>,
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

/// Do `action` of `item` there: the document it opened or showed again, if any.
pub async fn act(session: Session, target: Target, item: String, action: String) -> Result<Option<Shown>> {
    let args = json!({ "project": target.project.path, "item": item, "action": action, "timeout_seconds": ACTION_SECONDS });
    let outcome: Outcome = call(&session, &target, "run_tree_action", args).await?;
    if let Some(error) = outcome.error {
        anyhow::bail!(error);
    }
    ensure!(outcome.done, "The server is still working on it: look in Results in a while.");
    Ok(outcome.shows)
}

/// The queries open in `target`, and what they can run in, as the server says now.
pub async fn queries(session: Session, target: Target) -> Result<Queries> {
    call(&session, &target, "list_query_contexts", json!({ "project": target.project.path })).await
}

/// The query titled `document`.
pub async fn query(session: Session, target: Target, document: String) -> Result<Query> {
    call(&session, &target, "get_query", json!({ "project": target.project.path, "document": document })).await
}

/// Open an empty query, which runs in `context`, or in the project's default one.
pub async fn open_query(session: Session, target: Target, context: Option<String>) -> Result<OpenQuery> {
    let mut args = json!({ "project": target.project.path });
    if let Some(context) = context {
        args["context"] = json!(context);
    }
    call(&session, &target, "open_query", args).await
}

/// Close the query titled `document`, its text and results with it.
pub async fn close_query(session: Session, target: Target, document: String) -> Result<()> {
    run(&session, &target, "close_query", json!({ "project": target.project.path, "document": document })).await.map(drop)
}

/// Make `text` the whole text of the query titled `document`.
pub async fn set_query_text(session: Session, target: Target, document: String, text: String) -> Result<()> {
    run(&session, &target, "set_query_text", json!({ "project": target.project.path, "document": document, "text": text })).await.map(drop)
}

/// Run the query titled `document` in `context` from now on.
pub async fn set_query_context(session: Session, target: Target, document: String, context: String) -> Result<()> {
    run(&session, &target, "set_query_context", json!({ "project": target.project.path, "document": document, "context": context })).await.map(drop)
}

/// Run the query titled `document`, or `only` a part of its text: whether it ended before
/// the machine answered, which a query that takes long does not.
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

/// The grids and texts open in `target`.
pub async fn views(session: Session, target: Target) -> Result<Views> {
    call(&session, &target, "list_views", json!({ "project": target.project.path })).await
}

/// The view named `view`, a grid with at most [`PAGE_ROWS`] of its rows, from `offset`.
pub async fn view(session: Session, target: Target, view: String, offset: usize) -> Result<View> {
    call(&session, &target, "get_view", json!({ "project": target.project.path, "view": view, "offset": offset, "limit": PAGE_ROWS })).await
}
