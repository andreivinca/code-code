//! What the database tree's context menus do: open a query, read or edit a table's rows,
//! design it, write its scripts, change a procedure's source, read the tree again.

use std::sync::Arc;

use anyhow::{Result, bail};
use code_code_core::plugin::view::{Effect, ItemAction};
use crate::drivers::Dialect;
use crate::drivers::schema::{ColumnInfo, ObjectKind, ObjectName};

use crate::session::{Session, Use};
use crate::tree::{self, Item};
use crate::view_key::ViewKey;
use crate::{design, editing};

/// How many rows Select Top reads.
const SELECT_ROWS: usize = 1000;

const NEW_QUERY: &str = "new_query";
const SELECT_TOP: &str = "select_top";
const EDIT_TOP: &str = "edit_top";
const DESIGN: &str = "design";
const MODIFY: &str = "modify";
const SCRIPT_CREATE: &str = "script_create";
const SCRIPT_SELECT: &str = "script_select";
const SCRIPT_INSERT: &str = "script_insert";
const SCRIPT_UPDATE: &str = "script_update";
const SCRIPT_DELETE: &str = "script_delete";
const SCRIPT_EXECUTE: &str = "script_execute";
const REFRESH: &str = "refresh";

/// The entries of `item`'s context menu.
pub(crate) fn item_actions(item: &Item) -> Vec<ItemAction> {
    let refresh = ItemAction::new(REFRESH, "Refresh");
    match item {
        Item::Database { .. } => vec![ItemAction::new(NEW_QUERY, "New Query"), refresh],
        Item::Object { kind: ObjectKind::Table, database, object } => vec![
            ItemAction::new(SELECT_TOP, "Select Top 1000 Rows").by_default().opening(select_top_key(item)),
            ItemAction::new(EDIT_TOP, "Edit Top 200 Rows").opening(ViewKey::Data { database: database.clone(), object: object.clone() }.to_string()),
            ItemAction::new(DESIGN, "Design"),
            ItemAction::new(NEW_QUERY, "New Query"),
            ItemAction::new(SCRIPT_CREATE, "Script as CREATE"),
            ItemAction::new(SCRIPT_SELECT, "Script as SELECT"),
            ItemAction::new(SCRIPT_INSERT, "Script as INSERT"),
            ItemAction::new(SCRIPT_UPDATE, "Script as UPDATE"),
            ItemAction::new(SCRIPT_DELETE, "Script as DELETE"),
            refresh,
        ],
        Item::Object { kind: ObjectKind::View, .. } => vec![
            ItemAction::new(SELECT_TOP, "Select Top 1000 Rows").by_default().opening(select_top_key(item)),
            ItemAction::new(DESIGN, "Design"),
            ItemAction::new(NEW_QUERY, "New Query"),
            ItemAction::new(SCRIPT_CREATE, "Script as CREATE"),
            ItemAction::new(SCRIPT_SELECT, "Script as SELECT"),
            refresh,
        ],
        Item::Object { kind: ObjectKind::Procedure, .. } => vec![
            ItemAction::new(MODIFY, "Modify").by_default(),
            ItemAction::new(SCRIPT_EXECUTE, "Script as EXECUTE"),
        ],
        Item::Object { kind: ObjectKind::Function, .. } => vec![
            ItemAction::new(MODIFY, "Modify").by_default(),
            ItemAction::new(SCRIPT_SELECT, "Script as SELECT"),
        ],
        Item::Folder { .. } | Item::Columns { .. } | Item::Keys { .. } | Item::Indexes { .. } => vec![refresh],
        Item::Column { .. } | Item::Key { .. } | Item::Index { .. } => Vec::new(),
    }
}

/// Do `action` of `item`.
/// What the query of Select Top on `item` is known by, so that doing it again shows it.
fn select_top_key(item: &Item) -> String {
    format!("{}{}{SELECT_TOP}", item.id(), tree::SEPARATOR)
}

pub(crate) async fn run(session: &Arc<Session>, item: Item, action: &str) -> Result<Vec<Effect>> {
    let database = item.database().to_string();
    let dialect = session.dialect();
    if action == REFRESH {
        session.forget(Some(&database));
        return Ok(vec![Effect::RefreshItem(Some(item.id()))]);
    }
    if action == NEW_QUERY {
        return Ok(vec![query(String::new(), &database, false)]);
    }
    let key = select_top_key(&item);
    let Item::Object { kind, object, .. } = item else {
        bail!("{action} is not an action of this item");
    };
    let effect = match action {
        SELECT_TOP => {
            let text = select(dialect, &object, &session.columns(&database, &object).await?, Some(SELECT_ROWS));
            let title = format!("{}.{} · Top {SELECT_ROWS}.sql", object.schema, object.name);
            Effect::OpenText { title: Some(title), key: Some(key), text, context: Some(database), run: true }
        }
        EDIT_TOP => Effect::OpenView(editing::data_view(session, &database, &object).await?),
        DESIGN => Effect::OpenView(design::design_view(session, &database, kind, &object).await?),
        MODIFY => query(modify(dialect, &definition(session, &database, kind, &object).await?), &database, false),
        SCRIPT_CREATE => query(create_script(session, &database, kind, &object).await?, &database, false),
        SCRIPT_SELECT => query(select_script(session, &database, kind, &object).await?, &database, false),
        SCRIPT_INSERT => query(insert(dialect, &object, &session.columns(&database, &object).await?), &database, false),
        SCRIPT_UPDATE => query(update(dialect, &object, &session.columns(&database, &object).await?), &database, false),
        SCRIPT_DELETE => query(delete(dialect, &object, &session.columns(&database, &object).await?), &database, false),
        SCRIPT_EXECUTE => query(execute(dialect, &object), &database, false),
        _ => bail!("{action} is not an action of this item"),
    };
    Ok(vec![effect])
}

/// A new query of `text` in `database`, run at once when `run` is set.
fn query(text: String, database: &str, run: bool) -> Effect {
    Effect::OpenText { title: None, key: None, text, context: Some(database.to_string()), run }
}

async fn definition(session: &Arc<Session>, database: &str, kind: ObjectKind, object: &ObjectName) -> Result<String> {
    let object = object.clone();
    session.with(Some(database.to_string()), Use::Catalog, move |connection| Box::pin(async move { connection.definition(&object, kind).await })).await
}

async fn create_script(session: &Arc<Session>, database: &str, kind: ObjectKind, object: &ObjectName) -> Result<String> {
    match kind {
        ObjectKind::Table => {
            let columns = session.columns(database, object).await?;
            let indexes = tree::indexes(session, database, object).await?;
            Ok(design::create_table(session.dialect(), object, &columns, &indexes))
        }
        ObjectKind::View | ObjectKind::Procedure | ObjectKind::Function => definition(session, database, kind, object).await,
    }
}

async fn select_script(session: &Arc<Session>, database: &str, kind: ObjectKind, object: &ObjectName) -> Result<String> {
    let dialect = session.dialect();
    match kind {
        ObjectKind::Function => Ok(format!("SELECT * FROM {}()", dialect.qualified(object))),
        ObjectKind::Table | ObjectKind::View | ObjectKind::Procedure => Ok(select(dialect, object, &session.columns(database, object).await?, None)),
    }
}

/// The source of a view, procedure or function as a statement that replaces it.
fn modify(dialect: Dialect, definition: &str) -> String {
    match dialect {
        Dialect::Postgres => definition.to_string(),
        Dialect::SqlServer => create_or_alter(definition),
    }
}

/// SQL Server's `CREATE` of an object as `CREATE OR ALTER`, which changes it when it
/// exists; the comments before it stay.
fn create_or_alter(definition: &str) -> String {
    let start = definition.len() - skip_comments(definition).len();
    let rest = &definition[start..];
    let create = rest.get(..6).is_some_and(|word| word.eq_ignore_ascii_case("create"));
    let already = rest.get(6..).is_some_and(|after| after.trim_start().get(..2).is_some_and(|word| word.eq_ignore_ascii_case("or")));
    match create && !already {
        true => format!("{}CREATE OR ALTER{}", &definition[..start], &rest[6..]),
        false => definition.to_string(),
    }
}

/// `text` from its first word that is not blank or a comment.
fn skip_comments(text: &str) -> &str {
    let mut rest = text.trim_start();
    loop {
        if let Some(line) = rest.strip_prefix("--") {
            rest = line.split_once('\n').map_or("", |(_, after)| after).trim_start();
        } else if let Some(block) = rest.strip_prefix("/*") {
            rest = block.split_once("*/").map_or("", |(_, after)| after).trim_start();
        } else {
            return rest;
        }
    }
}

/// The names of `columns`, quoted.
fn names(dialect: Dialect, columns: &[ColumnInfo]) -> Vec<String> {
    columns.iter().map(|column| dialect.quote(&column.name)).collect()
}

/// `SELECT` of `columns` of `object`, of the first `limit` rows when given.
fn select(dialect: Dialect, object: &ObjectName, columns: &[ColumnInfo], limit: Option<usize>) -> String {
    let table = dialect.qualified(object);
    let list = match columns.is_empty() {
        true => "*".to_string(),
        false => names(dialect, columns).join(",\n       "),
    };
    match (dialect, limit) {
        (_, None) => format!("SELECT {list}\nFROM {table}"),
        (Dialect::Postgres, Some(limit)) => format!("SELECT {list}\nFROM {table}\nLIMIT {limit}"),
        (Dialect::SqlServer, Some(limit)) => format!("SELECT TOP ({limit}) {list}\nFROM {table}"),
    }
}

/// A placeholder of `column`'s value: `NULL` with what it holds.
fn placeholder(column: &ColumnInfo) -> String {
    format!("NULL /* {} {} */", column.name, column.data_type)
}

fn insert(dialect: Dialect, object: &ObjectName, columns: &[ColumnInfo]) -> String {
    let typed: Vec<&ColumnInfo> = columns.iter().filter(|column| !column.generated).collect();
    let list = typed.iter().map(|column| dialect.quote(&column.name)).collect::<Vec<_>>().join(", ");
    let values = typed.iter().map(|column| format!("    {}", placeholder(column))).collect::<Vec<_>>().join(",\n");
    format!("INSERT INTO {} ({list})\nVALUES (\n{values}\n)", dialect.qualified(object))
}

fn update(dialect: Dialect, object: &ObjectName, columns: &[ColumnInfo]) -> String {
    let set = columns
        .iter()
        .filter(|column| !column.generated && column.primary_key.is_none())
        .map(|column| format!("    {} = {}", dialect.quote(&column.name), placeholder(column)))
        .collect::<Vec<_>>()
        .join(",\n");
    format!("UPDATE {}\nSET\n{set}\nWHERE {}", dialect.qualified(object), key_condition(dialect, columns))
}

fn delete(dialect: Dialect, object: &ObjectName, columns: &[ColumnInfo]) -> String {
    format!("DELETE FROM {}\nWHERE {}", dialect.qualified(object), key_condition(dialect, columns))
}

/// What finds a row by its primary key, with placeholders of its values.
fn key_condition(dialect: Dialect, columns: &[ColumnInfo]) -> String {
    let key: Vec<String> = columns.iter().filter(|column| column.primary_key.is_some()).map(|column| format!("{} = {}", dialect.quote(&column.name), placeholder(column))).collect();
    match key.is_empty() {
        true => "/* condition */".to_string(),
        false => key.join(" AND "),
    }
}

fn execute(dialect: Dialect, object: &ObjectName) -> String {
    match dialect {
        Dialect::Postgres => format!("CALL {}()", dialect.qualified(object)),
        Dialect::SqlServer => format!("EXEC {}", dialect.qualified(object)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn columns() -> Vec<ColumnInfo> {
        vec![
            ColumnInfo { name: "Id".into(), data_type: "int".into(), nullable: false, default: None, generated: true, primary_key: Some(1), references: None },
            ColumnInfo { name: "Name".into(), data_type: "nvarchar(50)".into(), nullable: true, default: None, generated: false, primary_key: None, references: None },
        ]
    }

    #[test]
    fn tables_script_their_statements() {
        let table = ObjectName::new("dbo", "People");
        let dialect = Dialect::SqlServer;
        assert_eq!(select(dialect, &table, &columns(), Some(1000)), "SELECT TOP (1000) [Id],\n       [Name]\nFROM [dbo].[People]");
        assert_eq!(insert(dialect, &table, &columns()), "INSERT INTO [dbo].[People] ([Name])\nVALUES (\n    NULL /* Name nvarchar(50) */\n)");
        assert_eq!(update(dialect, &table, &columns()), "UPDATE [dbo].[People]\nSET\n    [Name] = NULL /* Name nvarchar(50) */\nWHERE [Id] = NULL /* Id int */");
        assert_eq!(delete(dialect, &table, &columns()), "DELETE FROM [dbo].[People]\nWHERE [Id] = NULL /* Id int */");
    }

    #[test]
    fn select_top_and_edit_top_say_which_tab_they_open_for_each_table() {
        let table = |database: &str, name: &str| Item::Object { database: database.into(), kind: ObjectKind::Table, object: ObjectName::new("dbo", name) };
        let opens = |item: &Item, action: &str| item_actions(item).into_iter().find(|entry| entry.id == action).and_then(|entry| entry.opens);
        let people = table("CRM", "People");
        assert_eq!(opens(&people, EDIT_TOP), Some(ViewKey::Data { database: "CRM".into(), object: ObjectName::new("dbo", "People") }.to_string()));
        assert_eq!(opens(&people, SELECT_TOP), opens(&table("CRM", "People"), SELECT_TOP));
        assert_ne!(opens(&people, SELECT_TOP), opens(&table("HR", "People"), SELECT_TOP));
        assert_ne!(opens(&people, SELECT_TOP), opens(&people, EDIT_TOP));
        assert_eq!(opens(&people, NEW_QUERY), None);
    }

    #[test]
    fn sql_server_sources_are_modified_with_create_or_alter() {
        assert_eq!(create_or_alter("-- note\nCREATE PROCEDURE p AS SELECT 1"), "-- note\nCREATE OR ALTER PROCEDURE p AS SELECT 1");
        assert_eq!(create_or_alter("/* x */ create view v as select 1"), "/* x */ CREATE OR ALTER view v as select 1");
        assert_eq!(create_or_alter("CREATE OR ALTER VIEW v AS SELECT 1"), "CREATE OR ALTER VIEW v AS SELECT 1");
    }
}
