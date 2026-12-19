//! The database tree: what each item is, as its id says, and what is under it. A database
//! holds folders of tables, views, procedures and functions; a table its columns, keys and
//! indexes; a view its columns.

use std::sync::Arc;

use anyhow::{Context, Result, bail};
use code_code_core::plugin::view::{ItemIcon, TreeItem};
use crate::drivers::schema::{ColumnInfo, IndexInfo, ObjectKind, ObjectName};

use crate::session::{Session, Use};

/// What separates the parts of an item's id; names cannot hold it.
pub(crate) const SEPARATOR: char = '\u{1f}';

/// What a tree item stands for.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Item {
    Database { database: String },
    /// The tables, views, procedures or functions of a database.
    Folder { database: String, kind: ObjectKind },
    Object { database: String, kind: ObjectKind, object: ObjectName },
    Columns { database: String, object: ObjectName },
    Keys { database: String, object: ObjectName },
    Indexes { database: String, object: ObjectName },
    Column { database: String, object: ObjectName, column: String },
    Key { database: String, object: ObjectName, name: String },
    Index { database: String, object: ObjectName, name: String },
}

impl Item {
    /// The item an id stands for.
    pub(crate) fn parse(id: &str) -> Result<Self> {
        let parts: Vec<&str> = id.split(SEPARATOR).collect();
        let text = |index: usize| parts.get(index).map(|part| part.to_string()).with_context(|| format!("{id:?} is not an item of the database tree"));
        let object = |index: usize| -> Result<ObjectName> { Ok(ObjectName::new(text(index)?, text(index + 1)?)) };
        let item = match parts[0] {
            "db" => Item::Database { database: text(1)? },
            "folder" => Item::Folder { database: text(1)?, kind: kind_of(&text(2)?)? },
            "object" => Item::Object { database: text(1)?, kind: kind_of(&text(2)?)?, object: object(3)? },
            "columns" => Item::Columns { database: text(1)?, object: object(2)? },
            "keys" => Item::Keys { database: text(1)?, object: object(2)? },
            "indexes" => Item::Indexes { database: text(1)?, object: object(2)? },
            "column" => Item::Column { database: text(1)?, object: object(2)?, column: text(4)? },
            "key" => Item::Key { database: text(1)?, object: object(2)?, name: text(4)? },
            "index" => Item::Index { database: text(1)?, object: object(2)?, name: text(4)? },
            _ => bail!("{id:?} is not an item of the database tree"),
        };
        Ok(item)
    }

    /// The item's id.
    pub(crate) fn id(&self) -> String {
        let parts: Vec<&str> = match self {
            Item::Database { database } => vec!["db", database],
            Item::Folder { database, kind } => vec!["folder", database, kind_name(*kind)],
            Item::Object { database, kind, object } => vec!["object", database, kind_name(*kind), &object.schema, &object.name],
            Item::Columns { database, object } => vec!["columns", database, &object.schema, &object.name],
            Item::Keys { database, object } => vec!["keys", database, &object.schema, &object.name],
            Item::Indexes { database, object } => vec!["indexes", database, &object.schema, &object.name],
            Item::Column { database, object, column } => vec!["column", database, &object.schema, &object.name, column],
            Item::Key { database, object, name } => vec!["key", database, &object.schema, &object.name, name],
            Item::Index { database, object, name } => vec!["index", database, &object.schema, &object.name, name],
        };
        parts.join(&SEPARATOR.to_string())
    }

    /// The database the item is in.
    pub(crate) fn database(&self) -> &str {
        match self {
            Item::Database { database }
            | Item::Folder { database, .. }
            | Item::Object { database, .. }
            | Item::Columns { database, .. }
            | Item::Keys { database, .. }
            | Item::Indexes { database, .. }
            | Item::Column { database, .. }
            | Item::Key { database, .. }
            | Item::Index { database, .. } => database,
        }
    }

    /// The item as the tree shows it; `kind` says what it is, which picks its icon.
    fn tree_item(&self, label: impl Into<String>, detail: impl Into<String>, kind: &str, expandable: bool) -> TreeItem {
        TreeItem { id: self.id(), label: label.into(), detail: detail.into(), kind: kind.into(), icon: icon_of(kind), expandable }
    }
}

/// The icon of an item of `kind`.
fn icon_of(kind: &str) -> ItemIcon {
    match kind {
        "database" => ItemIcon::Database,
        "folder" => ItemIcon::Folder,
        "table" => ItemIcon::Table,
        "view" => ItemIcon::Eye,
        "procedure" => ItemIcon::Workflow,
        "function" => ItemIcon::Function,
        "column" => ItemIcon::Column,
        "key" => ItemIcon::Key,
        "foreign_key" => ItemIcon::Link,
        "index" => ItemIcon::List,
        _ => ItemIcon::Other,
    }
}

/// The kind as an id holds it.
pub(crate) fn kind_name(kind: ObjectKind) -> &'static str {
    match kind {
        ObjectKind::Table => "table",
        ObjectKind::View => "view",
        ObjectKind::Procedure => "procedure",
        ObjectKind::Function => "function",
    }
}

pub(crate) fn kind_of(name: &str) -> Result<ObjectKind> {
    match name {
        "table" => Ok(ObjectKind::Table),
        "view" => Ok(ObjectKind::View),
        "procedure" => Ok(ObjectKind::Procedure),
        "function" => Ok(ObjectKind::Function),
        _ => bail!("{name} is not a kind of object"),
    }
}

/// What the folder of `kind` is called.
fn folder_label(kind: ObjectKind) -> &'static str {
    match kind {
        ObjectKind::Table => "Tables",
        ObjectKind::View => "Views",
        ObjectKind::Procedure => "Procedures",
        ObjectKind::Function => "Functions",
    }
}

/// The items under `parent`, or the server's databases for `None`.
pub(crate) async fn children(session: &Arc<Session>, parent: Option<&str>) -> Result<Vec<TreeItem>> {
    let Some(parent) = parent else {
        let databases = session.with(None, Use::Catalog, |connection| connection.databases()).await?;
        return Ok(databases.into_iter().map(|database| Item::Database { database: database.clone() }.tree_item(database, "", "database", true)).collect());
    };
    match Item::parse(parent)? {
        Item::Database { database } => {
            let kinds = [ObjectKind::Table, ObjectKind::View, ObjectKind::Procedure, ObjectKind::Function];
            Ok(kinds.into_iter().map(|kind| Item::Folder { database: database.clone(), kind }.tree_item(folder_label(kind), "", "folder", true)).collect())
        }
        Item::Folder { database, kind } => {
            let objects = session.objects(&database).await?;
            let items = objects.iter().filter(|object| object.kind == kind).map(|object| {
                let detail = object.rows.filter(|rows| *rows >= 0).map(|rows| format!("{rows} rows")).unwrap_or_default();
                let expandable = matches!(kind, ObjectKind::Table | ObjectKind::View);
                let item = Item::Object { database: database.clone(), kind, object: object.name.clone() };
                item.tree_item(format!("{}.{}", object.name.schema, object.name.name), detail, kind_name(kind), expandable)
            });
            Ok(items.collect())
        }
        Item::Object { database, kind, object } => {
            let mut items = vec![Item::Columns { database: database.clone(), object: object.clone() }.tree_item("Columns", "", "folder", true)];
            if kind == ObjectKind::Table {
                items.push(Item::Keys { database: database.clone(), object: object.clone() }.tree_item("Keys", "", "folder", true));
                items.push(Item::Indexes { database, object }.tree_item("Indexes", "", "folder", true));
            }
            Ok(items)
        }
        Item::Columns { database, object } => {
            let columns = session.columns(&database, &object).await?;
            Ok(columns.iter().map(|column| column_item(&database, &object, column)).collect())
        }
        Item::Keys { database, object } => {
            let columns = session.columns(&database, &object).await?;
            let indexes = indexes(session, &database, &object).await?;
            Ok(keys(&database, &object, &columns, &indexes))
        }
        Item::Indexes { database, object } => {
            let indexes = indexes(session, &database, &object).await?;
            let items = indexes.iter().map(|index| {
                let detail = match index.unique {
                    true => format!("unique ({})", index.columns.join(", ")),
                    false => format!("({})", index.columns.join(", ")),
                };
                Item::Index { database: database.clone(), object: object.clone(), name: index.name.clone() }.tree_item(&index.name, detail, "index", false)
            });
            Ok(items.collect())
        }
        Item::Column { .. } | Item::Key { .. } | Item::Index { .. } => Ok(Vec::new()),
    }
}

/// The indexes of `table`, read each time: they are not kept.
pub(crate) async fn indexes(session: &Arc<Session>, database: &str, table: &ObjectName) -> Result<Vec<IndexInfo>> {
    let table = table.clone();
    session.with(Some(database.to_string()), Use::Catalog, move |connection| Box::pin(async move { connection.indexes(&table).await })).await
}

/// A column as the tree shows it: its type, whether it may be null, its key.
fn column_item(database: &str, object: &ObjectName, column: &ColumnInfo) -> TreeItem {
    let mut detail = column.data_type.clone();
    if !column.nullable {
        detail.push_str(", not null");
    }
    let kind = match (column.primary_key, &column.references) {
        (Some(_), _) => "key",
        (None, Some(_)) => "foreign_key",
        (None, None) => "column",
    };
    let item = Item::Column { database: database.into(), object: object.clone(), column: column.name.clone() };
    item.tree_item(&column.name, detail, kind, false)
}

/// The primary key and the foreign keys of a table.
fn keys(database: &str, object: &ObjectName, columns: &[ColumnInfo], indexes: &[IndexInfo]) -> Vec<TreeItem> {
    let mut items = Vec::new();
    if let Some(primary) = indexes.iter().find(|index| index.primary_key) {
        let item = Item::Key { database: database.into(), object: object.clone(), name: primary.name.clone() };
        items.push(item.tree_item(&primary.name, format!("primary key ({})", primary.columns.join(", ")), "key", false));
    }
    for column in columns {
        if let Some(reference) = &column.references {
            let name = format!("{} → {}.{}", column.name, reference.table.schema, reference.table.name);
            let detail = format!("references {}", reference.column);
            let item = Item::Key { database: database.into(), object: object.clone(), name: name.clone() };
            items.push(item.tree_item(name, detail, "foreign_key", false));
        }
    }
    items
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ids_say_what_items_are() {
        let items = [
            Item::Database { database: "CRM".into() },
            Item::Folder { database: "CRM".into(), kind: ObjectKind::View },
            Item::Object { database: "CRM".into(), kind: ObjectKind::Table, object: ObjectName::new("dbo", "Customers") },
            Item::Column { database: "CRM".into(), object: ObjectName::new("dbo", "Customers"), column: "Id".into() },
            Item::Index { database: "CRM".into(), object: ObjectName::new("dbo", "Customers"), name: "IX_Name".into() },
        ];
        for item in items {
            assert_eq!(Item::parse(&item.id()).unwrap(), item);
        }
        assert!(Item::parse("db").is_err());
        assert!(Item::parse("nothing\u{1f}x").is_err());
    }
}
