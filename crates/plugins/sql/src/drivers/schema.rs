//! What a database holds, as the database tree and autocomplete show it.

use anyhow::{Context as _, Result};

/// The name of a table, view, procedure or function, in its schema.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct ObjectName {
    pub schema: String,
    pub name: String,
}

impl ObjectName {
    pub fn new(schema: impl Into<String>, name: impl Into<String>) -> Self {
        Self { schema: schema.into(), name: name.into() }
    }
}

/// What kind of object a schema holds.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum ObjectKind {
    Table,
    View,
    Procedure,
    Function,
}

impl ObjectKind {
    const ALL: [Self; 4] = [Self::Table, Self::View, Self::Procedure, Self::Function];

    /// Its name, for people and in ids.
    pub fn name(self) -> &'static str {
        match self {
            Self::Table => "table",
            Self::View => "view",
            Self::Procedure => "procedure",
            Self::Function => "function",
        }
    }

    /// The kind [`Self::name`] calls `name`.
    pub fn of_name(name: &str) -> Result<Self> {
        Self::ALL.into_iter().find(|kind| kind.name() == name).with_context(|| format!("{name} is not a kind of object"))
    }
}

/// A table, view, procedure or function.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SchemaObject {
    pub name: ObjectName,
    pub kind: ObjectKind,
    /// About how many rows a table holds, from the server's statistics.
    pub rows: Option<i64>,
}

/// A column of a table or view.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ColumnInfo {
    pub name: String,
    /// The type as it is declared (`varchar(200)`, `numeric(12,2)`).
    pub data_type: String,
    pub nullable: bool,
    /// The default's expression.
    pub default: Option<String>,
    /// Whether the server fills it in itself (an identity, a serial or a computed column).
    pub generated: bool,
    /// Its place in the primary key, counted from 1.
    pub primary_key: Option<u16>,
    /// The column of another table it refers to.
    pub references: Option<Reference>,
}

/// The column a foreign key points to.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Reference {
    pub table: ObjectName,
    pub column: String,
}

/// An index of a table.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct IndexInfo {
    pub name: String,
    pub columns: Vec<String>,
    pub unique: bool,
    pub primary_key: bool,
}
