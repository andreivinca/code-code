//! The statements that apply edits of a table's rows: a changed cell, a new row, a
//! deleted row. Each finds its row by its key and must change exactly that one row,
//! which [`Connection::apply`](crate::drivers::Connection::apply) checks.

use anyhow::{Result, bail};

use crate::drivers::dialect::Dialect;
use crate::drivers::schema::ObjectName;

/// A column and its value as text, which the server converts to the column's type; `None`
/// is no value.
pub type Field = (String, Option<String>);

/// An edit of one row of a table.
#[derive(Clone, Debug, PartialEq)]
pub enum RowChange {
    /// The row whose key columns hold `key` gets the values of `set`.
    Update { key: Vec<Field>, set: Vec<Field> },
    /// A new row with `values`; the columns not given get their defaults.
    Insert { values: Vec<Field> },
    /// The row whose key columns hold `key` goes.
    Delete { key: Vec<Field> },
}

/// The statement that applies `change` to `table`.
pub fn statement(dialect: Dialect, table: &ObjectName, change: &RowChange) -> Result<String> {
    let table = dialect.qualified(table);
    match change {
        RowChange::Update { key, set } => {
            if set.is_empty() {
                bail!("an update changes at least one column");
            }
            let assignments = set.iter().map(|(column, value)| format!("{} = {}", dialect.quote(column), dialect.literal(value.as_deref()))).collect::<Vec<_>>();
            Ok(format!("UPDATE {table} SET {} WHERE {}", assignments.join(", "), condition(dialect, key)?))
        }
        RowChange::Insert { values } => {
            if values.is_empty() {
                return Ok(format!("INSERT INTO {table} DEFAULT VALUES"));
            }
            let columns = values.iter().map(|(column, _)| dialect.quote(column)).collect::<Vec<_>>();
            let literals = values.iter().map(|(_, value)| dialect.literal(value.as_deref())).collect::<Vec<_>>();
            Ok(format!("INSERT INTO {table} ({}) VALUES ({})", columns.join(", "), literals.join(", ")))
        }
        RowChange::Delete { key } => Ok(format!("DELETE FROM {table} WHERE {}", condition(dialect, key)?)),
    }
}

/// The statements that apply `changes` to `table`, in order.
pub fn statements(dialect: Dialect, table: &ObjectName, changes: &[RowChange]) -> Result<Vec<String>> {
    changes.iter().map(|change| statement(dialect, table, change)).collect()
}

/// What finds the row whose columns hold `key`.
fn condition(dialect: Dialect, key: &[Field]) -> Result<String> {
    if key.is_empty() {
        bail!("a row is found by at least one column");
    }
    let parts = key
        .iter()
        .map(|(column, value)| match value {
            Some(value) => format!("{} = {}", dialect.quote(column), dialect.literal(Some(value))),
            None => format!("{} IS NULL", dialect.quote(column)),
        })
        .collect::<Vec<_>>();
    Ok(parts.join(" AND "))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn customers() -> ObjectName {
        ObjectName::new("dbo", "Customers")
    }

    fn field(column: &str, value: &str) -> Field {
        (column.into(), Some(value.into()))
    }

    #[test]
    fn an_update_sets_the_changed_columns_of_the_keyed_row() {
        let change = RowChange::Update {
            key: vec![field("Id", "1188")],
            set: vec![field("Email", "a@b.example"), ("CreditLimit".into(), None)],
        };
        assert_eq!(
            statement(Dialect::SqlServer, &customers(), &change).unwrap(),
            "UPDATE [dbo].[Customers] SET [Email] = N'a@b.example', [CreditLimit] = NULL WHERE [Id] = N'1188'"
        );
    }

    #[test]
    fn a_null_key_is_matched_with_is_null() {
        let change = RowChange::Delete { key: vec![field("a", "1"), ("b".into(), None)] };
        assert_eq!(statement(Dialect::Postgres, &ObjectName::new("public", "t"), &change).unwrap(), "DELETE FROM \"public\".\"t\" WHERE \"a\" = '1' AND \"b\" IS NULL");
    }

    #[test]
    fn an_insert_names_only_the_columns_given() {
        let change = RowChange::Insert { values: vec![field("Name", "Woodgrove")] };
        assert_eq!(statement(Dialect::SqlServer, &customers(), &change).unwrap(), "INSERT INTO [dbo].[Customers] ([Name]) VALUES (N'Woodgrove')");
        let empty = RowChange::Insert { values: Vec::new() };
        assert_eq!(statement(Dialect::Postgres, &ObjectName::new("public", "t"), &empty).unwrap(), "INSERT INTO \"public\".\"t\" DEFAULT VALUES");
    }

    #[test]
    fn a_change_without_a_key_is_refused() {
        let change = RowChange::Delete { key: Vec::new() };
        assert!(statement(Dialect::Postgres, &customers(), &change).is_err());
    }
}
