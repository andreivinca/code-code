//! The database server behind the scripted machine's SQL projects: one database with one
//! table, and queries that answer with its rows, fail or take long as their text says.

use anyhow::{Context as _, Result};
use serde_json::{Value, json};

/// How many rows the table has: more than the phone reads at once.
const ORDERS: usize = 250;

/// A query whose text holds it fails.
const FAILS: &str = "broken";

/// A query whose text holds it runs until it is stopped.
const RUNS_ON: &str = "waitfor";

/// The title of the table's rows opened to edit.
const EDITED: &str = "dbo.orders · Edit Top 200";

/// The queries open on the server, and the rows opened from its tree.
#[derive(Default)]
pub(super) struct Server {
    queries: Vec<Query>,
    /// How many queries were opened.
    opened: usize,
    /// How many times a query ran, which numbers its results.
    runs: usize,
    /// The title of the document shown there.
    active: Option<String>,
    /// Whether the table's rows are open to edit.
    editing: bool,
}

struct Query {
    document: String,
    context: String,
    text: String,
    running: bool,
    results: Vec<Shown>,
}

/// A result of a query's run.
struct Shown {
    view: String,
    /// What the server said; `None` for the rows of the table.
    said: Option<(String, Option<String>)>,
}

impl Server {
    #[cfg(test)]
    pub(super) fn text(&self, document: &str) -> Option<String> {
        self.queries.iter().find(|query| query.document == document).map(|query| query.text.clone())
    }

    #[cfg(test)]
    pub(super) fn write(&mut self, document: &str, text: &str) {
        for query in self.queries.iter_mut().filter(|query| query.document == document) {
            query.text = text.to_owned();
        }
    }

    /// What tool `name` answers for `args`, when it is one of a SQL project's.
    pub(super) fn tool(&mut self, name: &str, args: &Value) -> Option<Result<Value>> {
        Some(match name {
            "get_tree" | "refresh_tree" => level(args["item"].as_str()),
            "run_tree_action" => self.act(args),
            "list_query_contexts" => Ok(self.queries()),
            "open_query" => Ok(self.open(None, "", args["context"].as_str())),
            "get_query" => self.query(args).map(|query| query.json()),
            "set_query_text" => self.query(args).map(|query| {
                query.text = args["text"].as_str().unwrap_or_default().to_owned();
                json!({ "document": query.document })
            }),
            "set_query_context" => self.query(args).map(|query| {
                query.context = args["context"].as_str().unwrap_or_default().to_owned();
                json!({ "document": query.document, "context": query.context })
            }),
            "close_query" => self.query(args).map(|query| query.document.clone()).map(|document| {
                self.queries.retain(|query| query.document != document);
                json!({ "closed": document })
            }),
            "run_query" => self.run(args),
            "cancel_query" => Ok(self.cancel()),
            "list_views" => Ok(self.views()),
            "get_view" => self.view(args),
            _ => return None,
        })
    }

    fn query(&mut self, args: &Value) -> Result<&mut Query> {
        let document = args["document"].as_str().context("`document` is required")?;
        self.queries.iter_mut().find(|query| query.document == document).with_context(|| format!("No query {document} is open"))
    }

    fn queries(&self) -> Value {
        let queries: Vec<Value> = self.queries.iter().map(|query| json!({ "document": query.document, "context": query.context })).collect();
        json!({ "context_label": "Database", "contexts": ["crm", "archive"], "queries": queries })
    }

    fn open(&mut self, title: Option<&str>, text: &str, context: Option<&str>) -> Value {
        let document = title.map(str::to_owned).unwrap_or_else(|| {
            self.opened += 1;
            format!("Query {}.sql", self.opened)
        });
        let context = context.unwrap_or("crm").to_owned();
        let answer = json!({ "document": document, "context": context });
        self.active = Some(document.clone());
        self.queries.push(Query { document, context, text: text.to_owned(), running: false, results: Vec::new() });
        answer
    }

    /// Run a query as its text, or the part of it given, says.
    fn run(&mut self, args: &Value) -> Result<Value> {
        self.runs += 1;
        let run = self.runs;
        let query = self.query(args)?;
        let text = args["text"].as_str().unwrap_or(&query.text).to_owned();
        query.running = text.contains(RUNS_ON);
        let messages = |error: Option<&str>| Shown { view: format!("view:{run}-messages"), said: Some((format!("Ran: {text}"), error.map(str::to_owned))) };
        query.results = match (query.running, text.contains(FAILS)) {
            (true, _) => Vec::new(),
            (false, true) => vec![messages(Some("Invalid object name 'broken'."))],
            (false, false) => vec![Shown { view: format!("view:{run}"), said: None }, messages(None)],
        };
        Ok(json!({ "done": !query.running, "error": null, "document": query.document, "results": [] }))
    }

    /// Stop the query that runs.
    fn cancel(&mut self) -> Value {
        for query in self.queries.iter_mut().filter(|query| query.running) {
            query.running = false;
            query.results = vec![Shown { view: "view:canceled".into(), said: Some(("Canceled".into(), Some("The query was canceled.".into()))) }];
        }
        json!({ "cancelling": true })
    }

    /// Do an action of the table or of the database.
    fn act(&mut self, args: &Value) -> Result<Value> {
        let shows = match args["action"].as_str().context("`action` is required")? {
            "select_top" => {
                let title = "dbo.orders · Top 1000.sql";
                if !self.queries.iter().any(|query| query.document == title) {
                    self.open(Some(title), "SELECT TOP 1000 * FROM dbo.orders", None);
                }
                self.run(&json!({ "document": title }))?;
                json!({ "document": title, "kind": "query", "results": 2 })
            }
            "edit_top" => {
                self.editing = true;
                self.active = Some(EDITED.to_owned());
                json!({ "document": EDITED, "kind": "view", "results": 0 })
            }
            "new_query" => json!({ "document": self.open(None, "", None)["document"], "kind": "query", "results": 0 }),
            _ => Value::Null,
        };
        Ok(json!({ "done": true, "error": null, "opened": [], "shows": shows }))
    }

    fn views(&self) -> Value {
        let edited = self.editing.then(|| json!({ "view": EDITED, "title": EDITED, "document": EDITED, "error": null }));
        let results = self.queries.iter().flat_map(|query| query.results.iter().map(|shown| shown.summary(&query.document)));
        json!({ "views": edited.into_iter().chain(results).collect::<Vec<_>>(), "active_document": self.active })
    }

    /// A view's text, or its rows from `offset`, at most `limit`.
    fn view(&self, args: &Value) -> Result<Value> {
        let name = args["view"].as_str().context("`view` is required")?;
        let shown = self.queries.iter().flat_map(|query| &query.results).find(|shown| shown.view == name);
        if let Some((text, error)) = shown.and_then(|shown| shown.said.as_ref()) {
            return Ok(json!({ "view": name, "title": "Messages", "text": text, "status": "", "error": error }));
        }
        anyhow::ensure!(shown.is_some() || (name == EDITED && self.editing), "No view {name}; list_views lists them");
        let number = |key: &str| args[key].as_u64().map(|number| number as usize);
        let rows: Vec<Value> = (0..ORDERS).skip(number("offset").unwrap_or(0)).take(number("limit").unwrap_or(100)).map(order).collect();
        Ok(json!({
            "view": name,
            "title": "Results",
            "columns": [
                { "name": "id", "type": "int", "key": true, "editable": false },
                { "name": "customer", "type": "nvarchar(80)", "key": false, "editable": false },
                { "name": "note", "type": "nvarchar(max)", "key": false, "editable": false },
            ],
            "rows": rows,
            "total_rows": ORDERS,
            "truncated": false,
            "editable": name == EDITED,
            "status": format!("{ORDERS} rows"),
            "error": null,
        }))
    }
}

impl Query {
    fn json(&self) -> Value {
        json!({ "document": self.document, "context": self.context, "text": self.text, "running": self.running, "results": [], "error": null })
    }
}

impl Shown {
    fn summary(&self, document: &str) -> Value {
        let (title, error) = match &self.said {
            Some((_, error)) => ("Messages", error.as_deref()),
            None => ("Results", None),
        };
        json!({ "view": self.view, "title": title, "document": document, "error": error })
    }
}

/// Row `index` of the table: every third order has no note.
fn order(index: usize) -> Value {
    let note = (!index.is_multiple_of(3)).then(|| format!("Leave order {} at the door,\nplease.", index + 1));
    json!({ "row": index, "state": "unchanged", "cells": [(index + 1).to_string(), format!("Customer {}", index + 1), note] })
}

/// The items in `item` of the tree, its databases when `None`.
fn level(item: Option<&str>) -> Result<Value> {
    let action = |id: &str, label: &str, default: bool| json!({ "id": id, "label": label, "default": default });
    let items = match item {
        None => json!([
            { "id": "crm", "label": "crm", "detail": "", "icon": "database", "expandable": true, "actions": [action("new_query", "New Query", false), action("refresh", "Refresh", false)] },
            { "id": "archive", "label": "archive", "detail": "", "icon": "database", "expandable": true, "actions": [] },
        ]),
        Some("crm") => json!([{ "id": "crm-tables", "label": "Tables", "detail": "1", "icon": "folder", "expandable": true, "actions": [] }]),
        Some("crm-tables") => json!([{
            "id": "crm-orders", "label": "dbo.orders", "detail": "250 rows", "icon": "table", "expandable": true,
            "actions": [action("select_top", "Select Top 1000 Rows", true), action("edit_top", "Edit Top 200 Rows", false)],
        }]),
        Some("crm-orders") => json!([
            { "id": "crm-orders-id", "label": "id", "detail": "int", "icon": "column", "expandable": false, "actions": [] },
            { "id": "crm-orders-customer", "label": "customer", "detail": "nvarchar(80)", "icon": "column", "expandable": false, "actions": [] },
        ]),
        Some("archive") => json!([]),
        Some(other) => anyhow::bail!("No item {other} in the tree"),
    };
    Ok(json!({ "title": "Databases", "item": item, "items": items, "error": null, "loading": false }))
}
