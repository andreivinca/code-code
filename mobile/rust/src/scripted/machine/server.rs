//! The database server behind the scripted machine's SQL projects: two databases, each with
//! one table, queries that answer with its rows, fail or take long as their text says, and
//! the table's rows open to edit.

use anyhow::{Context as _, Result, bail};
use code_code_core::plugin::view::{Cell, Grid, GridColumn, GridRow, RowState};
use code_code_core::workspace::GridEdit;
use serde_json::{Value, json};

/// How many rows the table has: more than the phone reads at once.
const ORDERS: usize = 250;

/// A query whose text holds it fails, as does applying a cell that does.
const FAILS: &str = "broken";

/// A query whose text holds it runs until it is stopped.
const RUNS_ON: &str = "waitfor";

/// The documents open on the server's code-code.
#[derive(Default)]
pub(super) struct Server {
    documents: Vec<Document>,
    /// How many documents were opened, which numbers them.
    opened: usize,
    /// How many queries of the user's were opened, which names them.
    queries: usize,
    /// How many times a query ran, which numbers its results.
    runs: usize,
    /// The id of the document shown there.
    active: Option<String>,
}

/// A document open there.
struct Document {
    id: String,
    title: String,
    /// The item of the tree and the action that open it, which show it again.
    opens: Option<(String, String)>,
    shows: Shows,
}

/// What a document shows.
enum Shows {
    Query(Query),
    /// The table's rows, to edit.
    Rows(Grid),
}

struct Query {
    context: String,
    text: String,
    running: bool,
    results: Vec<RunResult>,
}

/// A result of a query's run.
struct RunResult {
    view: String,
    /// What the server said; `None` for the rows of the table.
    said: Option<(String, Option<String>)>,
}

impl Server {
    #[cfg(test)]
    pub(super) fn text(&self, title: &str) -> Option<String> {
        self.documents.iter().find(|document| document.title == title).and_then(Document::query).map(|query| query.text.clone())
    }

    #[cfg(test)]
    pub(super) fn write(&mut self, title: &str, text: &str) {
        for query in self.documents.iter_mut().filter(|document| document.title == title).filter_map(Document::query_mut) {
            query.text = text.to_owned();
        }
    }

    #[cfg(test)]
    pub(super) fn cell(&self, title: &str, row: usize, column: usize) -> Option<String> {
        let document = self.documents.iter().find(|document| document.title == title)?;
        match &document.shows {
            Shows::Query(_) => None,
            Shows::Rows(rows) => Some(rows.rows.get(row)?.cells.get(column)?.text.clone()),
        }
    }

    /// What tool `name` answers for `args`, when it is one of a SQL project's.
    pub(super) fn tool(&mut self, name: &str, args: &Value) -> Option<Result<Value>> {
        Some(match name {
            "get_tree" | "refresh_tree" => level(args["item"].as_str()),
            "run_tree_action" => self.act(args),
            "list_query_contexts" => Ok(self.contexts()),
            "open_query" => Ok(self.open_query(args)),
            "get_query" => self.query(args).map(|query| query.json()),
            "set_query_text" => self.query(args).map(|query| {
                query.text = args["text"].as_str().unwrap_or_default().to_owned();
                json!({ "document": args["document"] })
            }),
            "set_query_context" => self.query(args).map(|query| {
                query.context = args["context"].as_str().unwrap_or_default().to_owned();
                json!({ "document": args["document"], "context": query.context })
            }),
            "close_query" => self.close(args["document"].as_str().unwrap_or_default()),
            "run_query" => self.run(args),
            "cancel_query" => Ok(self.cancel()),
            "list_views" => Ok(self.views()),
            "get_view" => self.view(args),
            "edit_view" => self.edit(args),
            "get_view_changes" => self.rows(args).map(|rows| json!({ "statements": statements(rows) })),
            "apply_view_changes" => self.rows(args).and_then(apply),
            "refresh_view" => self.rows(args).map(|rows| {
                *rows = orders(true);
                json!({ "done": true, "error": null })
            }),
            "close_view" => self.close(args["view"].as_str().unwrap_or_default()),
            _ => return None,
        })
    }

    /// The query a call's `document` names, by its id.
    fn query(&mut self, args: &Value) -> Result<&mut Query> {
        let id = args["document"].as_str().context("`document` is required")?;
        let document = self.documents.iter_mut().find(|document| document.id == id);
        document.and_then(Document::query_mut).with_context(|| format!("No query {id} is open"))
    }

    /// The rows to edit a call's `view` names, by the id of their document.
    fn rows(&mut self, args: &Value) -> Result<&mut Grid> {
        let id = args["view"].as_str().context("`view` is required")?;
        let document = self.documents.iter_mut().find(|document| document.id == id);
        document.and_then(Document::rows_mut).with_context(|| format!("No rows {id} to edit are open"))
    }

    fn contexts(&self) -> Value {
        let queries: Vec<Value> = self.documents.iter().filter_map(|document| Some(json!({ "id": document.id, "document": document.title, "context": document.query()?.context }))).collect();
        json!({ "context_label": "Database", "contexts": ["crm", "archive"], "queries": queries })
    }

    fn open_query(&mut self, args: &Value) -> Value {
        self.queries += 1;
        let title = format!("Query {}.sql", self.queries);
        let query = Query::new(args["context"].as_str().unwrap_or("crm"), args["text"].as_str().unwrap_or_default());
        let context = query.context.clone();
        json!({ "id": self.open(&title, None, Shows::Query(query)), "document": title, "context": context })
    }

    /// Open a document and show it: its id.
    fn open(&mut self, title: &str, opens: Option<(String, String)>, shows: Shows) -> String {
        self.opened += 1;
        let id = format!("doc:{}", self.opened);
        self.active = Some(id.clone());
        self.documents.push(Document { id: id.clone(), title: title.to_owned(), opens, shows });
        id
    }

    /// Close the document `name`, or the results one of whose views is named so.
    fn close(&mut self, name: &str) -> Result<Value> {
        let mut queries = self.documents.iter_mut().filter_map(Document::query_mut);
        if let Some(query) = queries.find(|query| query.results.iter().any(|result| result.view == name)) {
            query.results.clear();
            return Ok(json!({ "closed": name }));
        }
        let place = self.documents.iter().position(|document| document.id == name).with_context(|| format!("No view {name}; list_views lists them"))?;
        self.documents.remove(place);
        self.active = self.documents.last().map(|document| document.id.clone());
        Ok(json!({ "closed": name }))
    }

    /// Run a query as its text, or the part of it given, says.
    fn run(&mut self, args: &Value) -> Result<Value> {
        self.runs += 1;
        let run = self.runs;
        let query = self.query(args)?;
        let text = args["text"].as_str().unwrap_or(&query.text).to_owned();
        query.running = text.contains(RUNS_ON);
        let messages = |error: Option<&str>| RunResult { view: format!("view:{run}-messages"), said: Some((format!("Ran: {text}"), error.map(str::to_owned))) };
        query.results = match (query.running, text.contains(FAILS)) {
            (true, _) => Vec::new(),
            (false, true) => vec![messages(Some("Invalid object name 'broken'."))],
            (false, false) => vec![RunResult { view: format!("view:{run}"), said: None }, messages(None)],
        };
        Ok(json!({ "done": !query.running, "error": null, "results": [] }))
    }

    /// Stop the query that runs.
    fn cancel(&mut self) -> Value {
        for query in self.documents.iter_mut().filter_map(Document::query_mut).filter(|query| query.running) {
            query.running = false;
            query.results = vec![RunResult { view: "view:canceled".into(), said: Some(("Canceled".into(), Some("The query was canceled.".into()))) }];
        }
        json!({ "cancelling": true })
    }

    /// Do an action of a table or of a database, or show again the document it opened.
    fn act(&mut self, args: &Value) -> Result<Value> {
        let item = args["item"].as_str().context("`item` is required")?;
        let action = args["action"].as_str().context("`action` is required")?;
        let context = item.split('-').next().unwrap_or_default();
        let opens = Some((item.to_owned(), action.to_owned()));
        let open = self.documents.iter().find(|document| document.opens == opens).map(|document| document.id.clone());
        let shown = match (open, action) {
            (Some(id), _) => {
                self.active = Some(id.clone());
                Some(id)
            }
            (None, "select_top") => {
                let query = Query::new(context, "SELECT TOP 1000 * FROM dbo.orders");
                let id = self.open("dbo.orders · Top 1000.sql", opens, Shows::Query(query));
                self.run(&json!({ "document": id }))?;
                Some(id)
            }
            (None, "edit_top") => Some(self.open("dbo.orders · Edit Top 200", opens, Shows::Rows(orders(true)))),
            (None, "new_query") => self.open_query(&json!({ "context": context }))["id"].as_str().map(str::to_owned),
            _ => None,
        };
        Ok(json!({ "done": true, "error": null, "shows": shown.map(|id| json!({ "id": id })) }))
    }

    fn views(&self) -> Value {
        let documents: Vec<Value> = self
            .documents
            .iter()
            .map(|document| {
                let kind = document.query().map_or("view", |_| "query");
                json!({ "id": document.id, "document": document.title, "kind": kind, "active": self.active.as_ref() == Some(&document.id) })
            })
            .collect();
        json!({ "documents": documents, "views": [] })
    }

    /// A view's text, or its rows from `offset`, at most `limit`.
    fn view(&self, args: &Value) -> Result<Value> {
        let name = args["view"].as_str().context("`view` is required")?;
        if let Some(Document { shows: Shows::Rows(rows), title, .. }) = self.documents.iter().find(|document| document.id == name) {
            return Ok(grid_json(name, title, rows, args));
        }
        let result = self.documents.iter().filter_map(Document::query).flat_map(|query| &query.results).find(|result| result.view == name);
        let result = result.with_context(|| format!("No view {name}; list_views lists them"))?;
        Ok(match &result.said {
            Some((text, error)) => json!({ "view": name, "title": "Messages", "text": text, "status": "", "error": error }),
            None => grid_json(name, "Results", &orders(false), args),
        })
    }

    /// Change the table's rows as each of a call's `edits` says.
    fn edit(&mut self, args: &Value) -> Result<Value> {
        let rows = self.rows(args)?;
        for edit in args["edits"].as_array().context("`edits` is required")? {
            edit_of(edit)?.apply(rows)?;
        }
        Ok(json!({ "rows": rows.rows.len(), "changed_rows": rows.change_count() }))
    }
}

impl Document {
    fn query(&self) -> Option<&Query> {
        match &self.shows {
            Shows::Query(query) => Some(query),
            Shows::Rows(_) => None,
        }
    }

    fn query_mut(&mut self) -> Option<&mut Query> {
        match &mut self.shows {
            Shows::Query(query) => Some(query),
            Shows::Rows(_) => None,
        }
    }

    fn rows_mut(&mut self) -> Option<&mut Grid> {
        match &mut self.shows {
            Shows::Query(_) => None,
            Shows::Rows(rows) => Some(rows),
        }
    }
}

impl Query {
    fn new(context: &str, text: &str) -> Self {
        Self { context: context.to_owned(), text: text.to_owned(), running: false, results: Vec::new() }
    }

    fn json(&self) -> Value {
        let results: Vec<Value> = self.results.iter().map(RunResult::summary).collect();
        json!({ "context": self.context, "text": self.text, "running": self.running, "results": results, "error": null })
    }
}

impl RunResult {
    fn summary(&self) -> Value {
        match &self.said {
            Some((_, error)) => json!({ "view": self.view, "title": "Messages", "kind": "text", "status": "", "error": error }),
            None => json!({ "view": self.view, "title": "Results", "kind": "grid", "status": format!("{ORDERS} rows"), "error": null }),
        }
    }
}

/// The rows of the table, every third order without a note; `editable` but for their key.
fn orders(editable: bool) -> Grid {
    let column = |name: &str, type_name: &str, key: bool| GridColumn { key, numeric: key, editable: editable && !key, ..GridColumn::new(name, type_name) };
    let row = |index: usize| {
        let note = match index.is_multiple_of(3) {
            true => Cell::null(),
            false => Cell::text(format!("Leave order {} at the door,\nplease.", index + 1)),
        };
        GridRow::new(vec![Cell::text((index + 1).to_string()), Cell::text(format!("Customer {}", index + 1)), note])
    };
    Grid {
        columns: vec![column("id", "int", true), column("customer", "nvarchar(80)", false), column("note", "nvarchar(max)", false)],
        rows: (0..ORDERS).map(row).collect(),
        truncated: false,
        editable,
    }
}

/// What get_view answers for `grid`, named `name`: its rows from `offset`, at most `limit`.
fn grid_json(name: &str, title: &str, grid: &Grid, args: &Value) -> Value {
    let number = |key: &str| args[key].as_u64().map(|number| number as usize);
    let columns: Vec<Value> =
        grid.columns.iter().map(|column| json!({ "name": column.name, "type": column.type_name, "numeric": column.numeric, "key": column.key, "editable": column.editable })).collect();
    let rows: Vec<Value> = grid.rows.iter().enumerate().skip(number("offset").unwrap_or(0)).take(number("limit").unwrap_or(100)).map(|(index, row)| row_json(index, row)).collect();
    json!({
        "view": name,
        "title": title,
        "columns": columns,
        "rows": rows,
        "total_rows": grid.rows.len(),
        "truncated": grid.truncated,
        "editable": grid.editable,
        "status": format!("{} rows", grid.rows.len()),
        "error": null,
    })
}

fn row_json(index: usize, row: &GridRow) -> Value {
    let cells = |cells: &[Cell]| cells.iter().map(|cell| (!cell.null).then(|| cell.text.clone())).collect::<Vec<_>>();
    let state = match row.state {
        RowState::Unchanged => "unchanged",
        RowState::Changed => "changed",
        RowState::Added => "added",
        RowState::Deleted => "deleted",
    };
    json!({ "row": index, "state": state, "cells": cells(&row.cells), "original": row.original.as_deref().map(cells) })
}

/// What `edit`, one of edit_view's `edits`, does to a grid.
fn edit_of(edit: &Value) -> Result<GridEdit> {
    let index = |value: &Value| value.as_u64().map(|index| index as usize).context("an index is needed");
    if let Some(set) = edit.get("set") {
        return Ok(GridEdit::SetCell { row: index(&set["row"])?, column: index(&set["column"])?, value: set["value"].as_str().map(str::to_owned) });
    }
    if let Some(rows) = edit.get("delete_rows").and_then(Value::as_array) {
        return Ok(GridEdit::DeleteRows { rows: rows.iter().map(index).collect::<Result<_>>()? });
    }
    match (edit.get("add_row"), edit.get("revert")) {
        (Some(_), _) => Ok(GridEdit::AddRow),
        (None, Some(_)) => Ok(GridEdit::Revert),
        (None, None) => bail!("Unknown edit {edit}"),
    }
}

/// The statements that would apply the changes of `grid`, one for each row.
fn statements(grid: &Grid) -> String {
    let statement = |row: &GridRow| match row.state {
        RowState::Unchanged => None,
        RowState::Changed => Some("UPDATE dbo.orders;"),
        RowState::Added => Some("INSERT INTO dbo.orders;"),
        RowState::Deleted => Some("DELETE FROM dbo.orders;"),
    };
    grid.rows.iter().filter_map(statement).collect::<Vec<_>>().join("\n")
}

/// Apply the changes of `grid`, all or none.
fn apply(grid: &mut Grid) -> Result<Value> {
    if grid.rows.iter().flat_map(|row| &row.cells).any(|cell| cell.text.contains(FAILS)) {
        bail!("Nothing was applied: the server refused the row");
    }
    grid.rows.retain(|row| row.state != RowState::Deleted);
    for row in &mut grid.rows {
        *row = GridRow::new(std::mem::take(&mut row.cells));
    }
    Ok(json!({ "done": true }))
}

/// The items in `item` of the tree, its databases when `None`.
fn level(item: Option<&str>) -> Result<Value> {
    let action = |id: &str, label: &str, default: bool| json!({ "id": id, "label": label, "default": default });
    let table = |id: &str, expandable: bool| {
        json!([{
            "id": id, "label": "dbo.orders", "detail": "250 rows", "icon": "table", "expandable": expandable,
            "actions": [action("select_top", "Select Top 1000 Rows", true), action("edit_top", "Edit Top 200 Rows", false)],
        }])
    };
    let items = match item {
        None => json!([
            { "id": "crm", "label": "crm", "detail": "", "icon": "database", "expandable": true, "actions": [action("new_query", "New Query", false), action("refresh", "Refresh", false)] },
            { "id": "archive", "label": "archive", "detail": "", "icon": "database", "expandable": true, "actions": [] },
        ]),
        Some("crm") => json!([{ "id": "crm-tables", "label": "Tables", "detail": "1", "icon": "folder", "expandable": true, "actions": [] }]),
        Some("crm-tables") => table("crm-orders", true),
        Some("crm-orders") => json!([
            { "id": "crm-orders-id", "label": "id", "detail": "int", "icon": "column", "expandable": false, "actions": [] },
            { "id": "crm-orders-customer", "label": "customer", "detail": "nvarchar(80)", "icon": "column", "expandable": false, "actions": [] },
        ]),
        Some("archive") => table("archive-orders", false),
        Some(other) => bail!("No item {other} in the tree"),
    };
    Ok(json!({ "title": "Databases", "item": item, "items": items, "error": null, "loading": false }))
}
