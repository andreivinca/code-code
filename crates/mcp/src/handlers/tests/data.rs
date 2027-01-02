//! A project that is a server with one table: its tree's actions, and its queries read,
//! typed in, run and closed by the tools.

use std::path::Path;

use code_code_core::Ide;
use code_code_core::plugin::view::{ActionIcon, Cell, Completion, Effect, Grid, GridColumn, GridRow, ItemAction, ItemIcon, PluginFuture, TextRunner, TreeItem, View, ViewBody};
use code_code_core::plugin::{Capabilities, DataModel, Plugins, ProjectFolder, ProjectModel, ProjectPlugin, Scan, ToolInstall};
use code_code_core::runtime::{self, Model};
use code_code_core::testing::Scratch;
use serde_json::{Value, json};

use super::super::{Asker, call_tool};
use crate::{Tool, ToolArgs, ToolId};

/// The text whose run fails.
const BROKEN: &str = "select broken";

struct ServerPlugin;

impl ProjectPlugin for ServerPlugin {
    fn kind(&self) -> &'static str {
        "server"
    }

    fn open_label(&self) -> Option<&'static str> {
        None
    }

    fn claims(&self, path: &Path) -> bool {
        path.is_dir()
    }

    fn open(&self, path: &Path) -> anyhow::Result<Box<dyn ProjectModel>> {
        Ok(Box::new(Server(ProjectFolder::open(path)?)))
    }

    fn icon(&self) -> &'static str {
        r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24"/>"#
    }

    fn missing_tools(&self) -> Option<ToolInstall> {
        None
    }

    fn capabilities(&self) -> Capabilities {
        Capabilities { files: false, tree: true, runs_text: true }
    }
}

struct Server(ProjectFolder);

impl ProjectModel for Server {
    fn path(&self) -> &Path {
        &self.0.dir
    }

    fn dir(&self) -> &Path {
        &self.0.dir
    }

    fn name(&self) -> &str {
        &self.0.name
    }

    fn noun(&self) -> &'static str {
        "Server"
    }

    fn explorer_title(&self) -> &'static str {
        "Explorer"
    }

    fn scanner(&self) -> Box<dyn FnOnce() -> Scan + Send> {
        let dir = self.0.dir.clone();
        Box::new(move || Scan::of_folder(&dir, Vec::new()))
    }

    fn data(&self) -> Option<&dyn DataModel> {
        Some(self)
    }
}

fn done<T: 'static>(value: T) -> PluginFuture<T> {
    Box::pin(std::future::ready(Ok(value)))
}

/// The view `key` titled `title`, of the table's one row, which can be edited.
fn people(key: &str, title: &str) -> View {
    let name = GridColumn { editable: true, ..GridColumn::new("Name", "text") };
    let grid = Grid { columns: vec![name], rows: vec![GridRow::new(vec![Cell::text("Ada")])], truncated: false, editable: true };
    View { key: key.into(), title: title.into(), body: ViewBody::Grid(grid), status: String::new(), error: None }
}

impl DataModel for Server {
    fn tree_title(&self) -> &str {
        "Tables"
    }

    fn tree_children(&self, _: Option<&str>) -> PluginFuture<Vec<TreeItem>> {
        done(vec![TreeItem { id: "people".into(), label: "People".into(), detail: String::new(), kind: "table".into(), icon: ItemIcon::Table, expandable: false }])
    }

    fn item_actions(&self, _: &TreeItem) -> Vec<ItemAction> {
        let action = |id: &str, opens: Option<&str>| ItemAction { id: id.into(), label: id.into(), icon: ActionIcon::Other, default: false, opens: opens.map(str::to_string) };
        vec![action("select", Some("select")), action("edit", Some("edit")), action("refresh", None)]
    }

    fn run_item_action(&self, _: &TreeItem, action: &str) -> PluginFuture<Vec<Effect>> {
        done(vec![match action {
            "select" => Effect::OpenText { title: Some("People.sql".into()), key: Some("select".into()), text: "select".into(), context: None, run: true },
            "edit" => Effect::OpenView(people("edit", "People (edit)")),
            _ => Effect::RefreshItem(None),
        }])
    }

    fn text_runner(&self) -> TextRunner {
        TextRunner { extension: "sql".into(), context_label: "Database".into() }
    }

    fn contexts(&self) -> PluginFuture<Vec<String>> {
        done(vec!["crm".to_string()])
    }

    fn default_context(&self) -> Option<String> {
        Some("crm".into())
    }

    fn run_text(&self, text: &str, _: Option<&str>, _: &str) -> PluginFuture<Vec<Effect>> {
        if text == BROKEN {
            return Box::pin(std::future::ready(Err(anyhow::anyhow!("The server went away"))));
        }
        done(vec![Effect::Results(vec![people("results", "Results")])])
    }

    fn cancel_run(&self) -> PluginFuture<()> {
        done(())
    }

    fn completions(&self, _: &str, _: usize, _: Option<&str>) -> PluginFuture<Vec<Completion>> {
        done(Vec::new())
    }

    fn describe_changes(&self, _: &str, _: &Grid) -> anyhow::Result<String> {
        Ok(String::new())
    }

    fn apply_changes(&self, _: &str, _: &Grid) -> PluginFuture<Vec<Effect>> {
        done(Vec::new())
    }

    fn refresh_view(&self, _: &str) -> PluginFuture<Vec<Effect>> {
        done(Vec::new())
    }
}

/// The server, shown, in a folder of the test's own.
struct Fixture {
    ide: Model<Ide>,
    _folder: Scratch,
}

impl Fixture {
    fn new(name: &str) -> Self {
        let folder = Scratch::new(name);
        let ide = Ide::in_memory(Plugins::new(vec![Box::new(ServerPlugin)], Vec::new()));
        ide.update(|ide| ide.open_project(folder.0.clone())).unwrap();
        Self { ide, _folder: folder }
    }

    fn call(&self, tool: Tool, args: Value) -> anyhow::Result<Value> {
        runtime::block_on(call_tool(&self.ide, ToolId::Server(tool), &ToolArgs::new(args), Asker::Free { home: None }, None))
    }
}

#[test]
fn an_item_s_action_says_the_document_it_shows_whether_it_opened_it_or_not() {
    let server = Fixture::new("tree-action");
    let items = server.call(Tool::GetTree, json!({})).unwrap()["items"].clone();
    assert_eq!((&items[0]["id"], &items[0]["icon"]), (&json!("people"), &json!("table")));
    let act = |action: &str| server.call(Tool::RunTreeAction, json!({ "item": "people", "action": action })).unwrap();

    let shown = |action: &str, title: &str| {
        let shows = act(action)["shows"].clone();
        let documents = server.call(Tool::ListViews, json!({})).unwrap()["documents"].clone();
        let listed = documents.as_array().unwrap().iter().find(|document| document["document"] == title).unwrap().clone();
        assert_eq!((&shows["id"], &listed["active"]), (&listed["id"], &json!(true)));
        shows
    };

    let query = shown("select", "People.sql");
    let view = shown("edit", "People (edit)");
    assert_eq!((&query["kind"], &query["results"]), (&json!("query"), &json!(1)));
    assert_eq!((&view["kind"], &view["results"]), (&json!("view"), &json!(0)));
    assert_eq!(act("refresh")["shows"], Value::Null, "reading the tree again shows no document");
    let again = act("select");
    assert_eq!((&again["shows"], &again["opened"]), (&query, &json!([])));
}

#[test]
fn a_query_is_read_typed_in_run_and_closed() {
    let server = Fixture::new("query");
    let named = json!({ "document": "Query 1.sql" });
    assert_eq!(server.call(Tool::OpenQuery, json!({})).unwrap()["document"], "Query 1.sql");
    let empty = server.call(Tool::GetQuery, named.clone()).unwrap();
    assert_eq!(empty, json!({ "document": "Query 1.sql", "context": "crm", "text": "", "running": false, "results": [], "error": null }));

    server.call(Tool::SetQueryText, json!({ "document": "query 1.sql", "text": "select\r\n1" })).unwrap();
    assert_eq!(server.call(Tool::GetQuery, named.clone()).unwrap()["text"], "select\n1");
    server.call(Tool::RunQuery, named.clone()).unwrap();
    let ran = server.call(Tool::GetQuery, named.clone()).unwrap();
    assert_eq!((&ran["running"], &ran["results"][0]["title"], &ran["results"][0]["rows"]), (&json!(false), &json!("Results"), &json!(1)));
    let listed = server.call(Tool::ListViews, json!({})).unwrap();
    assert_eq!((&listed["views"][0]["document"], &listed["active_document"]), (&json!("Query 1.sql"), &json!("Query 1.sql")));

    server.call(Tool::SetQueryText, json!({ "document": "Query 1.sql", "text": BROKEN })).unwrap();
    server.call(Tool::RunQuery, named.clone()).unwrap();
    assert_eq!(server.call(Tool::GetQuery, named.clone()).unwrap()["error"], "The server went away");

    server.call(Tool::CloseQuery, named.clone()).unwrap();
    assert!(server.call(Tool::GetQuery, named).unwrap_err().to_string().contains("No query Query 1.sql is open"));
    assert_eq!(server.call(Tool::ListQueryContexts, json!({})).unwrap()["queries"], json!([]));
}

/// Two tables of one name, in two databases, open under one title.
#[test]
fn documents_of_one_title_are_told_apart_by_their_ids() {
    let server = Fixture::new("one-title");
    let open = |text: &str| {
        let query = server.call(Tool::RunQuery, json!({ "text": text, "title": "People.sql" })).unwrap();
        assert_eq!(query["document"], "People.sql");
    };
    open("select 1");
    open("select 2");
    let listed = server.call(Tool::ListViews, json!({})).unwrap();
    let ids: Vec<&Value> = listed["documents"].as_array().unwrap().iter().map(|document| &document["id"]).collect();
    assert_eq!(ids.len(), 2);
    let text = |id: &Value| server.call(Tool::GetQuery, json!({ "document": id })).unwrap()["text"].clone();
    assert_eq!((text(ids[0]), text(ids[1])), (json!("select 1"), json!("select 2")));
    let shown_in: Vec<&Value> = listed["views"].as_array().unwrap().iter().map(|view| &view["document_id"]).collect();
    assert_eq!(shown_in, ids);

    server.call(Tool::CloseQuery, json!({ "document": ids[1] })).unwrap();
    assert_eq!(text(ids[0]), "select 1");
}

#[test]
fn a_changed_row_says_what_it_was() {
    let server = Fixture::new("changed-row");
    server.call(Tool::GetTree, json!({})).unwrap();
    let edited = server.call(Tool::RunTreeAction, json!({ "item": "people", "action": "edit" })).unwrap()["shows"]["id"].clone();
    server.call(Tool::EditView, json!({ "view": edited, "edits": [{ "set": { "row": 0, "column": "Name", "value": "Grace" } }] })).unwrap();
    let view = server.call(Tool::GetView, json!({ "view": edited })).unwrap();
    assert_eq!(view["columns"][0], json!({ "name": "Name", "type": "text", "numeric": false, "key": false, "editable": true }));
    assert_eq!(view["rows"], json!([{ "row": 0, "state": "changed", "cells": ["Grace"], "original": ["Ada"] }]));
}
