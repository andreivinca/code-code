//! Editing a table's rows: the first rows as a grid whose changed, added and deleted rows
//! become the statements that apply them. A row is found by its primary key, so a table
//! without one is shown read-only.

use std::sync::Arc;

use anyhow::{Context, Result, bail};
use code_code_core::plugin::view::{Cell, Grid, RowState, View, ViewBody};
use crate::drivers::Dialect;
use crate::drivers::edit::{self, Field, RowChange};
use crate::drivers::results::Outcome;
use crate::drivers::schema::{ColumnInfo, ObjectName};
use crate::drivers::values::Value;

use crate::results;
use crate::session::{Session, Use};
use crate::view_key::ViewKey;

/// How many rows Edit Top reads.
pub(crate) const EDIT_ROWS: usize = 200;

/// The first rows of `table` in `database`, to edit.
pub(crate) async fn data_view(session: &Arc<Session>, database: &str, table: &ObjectName) -> Result<View> {
    session.forget_columns(database, table);
    let columns = session.columns(database, table).await?;
    let script = session.dialect().select_top(table, EDIT_ROWS);
    let report = session.with(Some(database.to_string()), Use::Catalog, move |connection| Box::pin(async move { Ok(connection.run(&script, EDIT_ROWS).await) })).await?;
    if let Some(error) = report.error {
        bail!(error.message);
    }
    let set = report
        .outcomes
        .iter()
        .find_map(|outcome| match outcome {
            Outcome::Rows(set) => Some(set),
            Outcome::Done { .. } => None,
        })
        .context("The table returned no rows")?;
    let mut grid = results::grid(set);
    for column in &mut grid.columns {
        let info = columns.iter().find(|info| info.name == column.name);
        column.key = info.is_some_and(|info| info.primary_key.is_some());
        column.editable = info.is_some_and(|info| is_editable(session.dialect(), info));
    }
    grid.editable = grid.columns.iter().any(|column| column.key);
    let status = match grid.editable {
        true => format!("{} rows · edit cells, add or delete rows, then apply", grid.rows.len()),
        false => format!("{} rows · read-only: the table has no primary key", grid.rows.len()),
    };
    let key = ViewKey::Data { database: database.to_string(), object: table.clone() };
    Ok(View { key: key.to_string(), title: format!("{}.{} · Edit Top {EDIT_ROWS}", table.schema, table.name), body: ViewBody::Grid(grid), status, error: None })
}

/// Whether the cells of `column` can be typed in: the server does not fill it in itself,
/// and its values are not binary.
fn is_editable(dialect: Dialect, column: &ColumnInfo) -> bool {
    let data_type = column.data_type.to_lowercase();
    let binary: &[&str] = match dialect {
        Dialect::Postgres => &["bytea"],
        Dialect::SqlServer => &["binary", "image", "timestamp", "rowversion", "geography", "geometry", "hierarchyid"],
    };
    !column.generated && !binary.iter().any(|name| data_type.contains(name))
}

/// The edits of `grid`'s rows, in order.
pub(crate) fn changes(grid: &Grid) -> Result<Vec<RowChange>> {
    let mut changes = Vec::new();
    for row in &grid.rows {
        match row.state {
            RowState::Unchanged => {}
            RowState::Changed => {
                let original = row.original.as_ref().context("A changed row lost what it held")?;
                let set: Vec<Field> =
                    grid.columns.iter().enumerate().filter(|(index, _)| original.get(*index) != row.cells.get(*index)).map(|(index, column)| (column.name.clone(), value(&row.cells[index]))).collect();
                if !set.is_empty() {
                    changes.push(RowChange::Update { key: key(grid, original), set });
                }
            }
            RowState::Added => {
                let values = grid.columns.iter().zip(&row.cells).filter(|(_, cell)| !cell.null).map(|(column, cell)| (column.name.clone(), value(cell))).collect();
                changes.push(RowChange::Insert { values });
            }
            RowState::Deleted => {
                let cells = row.original.as_ref().unwrap_or(&row.cells);
                changes.push(RowChange::Delete { key: key(grid, cells) });
            }
        }
    }
    Ok(changes)
}

/// The statements that apply the edits of `grid`, the rows of `table`.
pub(crate) fn statements(dialect: Dialect, table: &ObjectName, grid: &Grid) -> Result<Vec<String>> {
    edit::statements(dialect, table, &changes(grid)?)
}

/// Apply the edits of `grid` to `table` in one transaction, each changing its one row.
pub(crate) async fn apply(session: &Arc<Session>, database: &str, table: &ObjectName, grid: &Grid) -> Result<usize> {
    let statements = statements(session.dialect(), table, grid)?;
    let count = statements.len();
    session.with(Some(database.to_string()), Use::Catalog, move |connection| Box::pin(async move { connection.apply(&statements, true).await })).await?;
    Ok(count)
}

/// The key columns of `grid` and what `cells` holds in them: what finds the row.
fn key(grid: &Grid, cells: &[Cell]) -> Vec<Field> {
    grid.columns.iter().zip(cells).filter(|(column, _)| column.key).map(|(column, cell)| (column.name.clone(), value(cell))).collect()
}

/// A cell's value as text, which the server converts to the column's type.
fn value(cell: &Cell) -> Value {
    match cell.null {
        true => Value::Null,
        false => Value::Text(cell.text.clone()),
    }
}

#[cfg(test)]
mod tests {
    use code_code_core::plugin::view::{GridColumn, GridRow};

    use super::*;

    fn grid() -> Grid {
        let mut id = GridColumn::new("Id", "int");
        id.key = true;
        let mut name = GridColumn::new("Name", "nvarchar(50)");
        name.editable = true;
        let rows = vec![GridRow::new(vec![Cell::text("1"), Cell::text("Ada")]), GridRow::new(vec![Cell::text("2"), Cell::text("Bob")])];
        Grid { columns: vec![id, name], rows, truncated: false, editable: true }
    }

    #[test]
    fn edited_rows_become_statements() {
        let mut grid = grid();
        grid.set_cell(0, 1, Some("Grace".into())).unwrap();
        grid.delete_rows(&[1]).unwrap();
        let added = grid.add_row().unwrap();
        grid.rows[added].cells[1] = Cell::text("Linus");
        let table = ObjectName::new("dbo", "People");
        let statements = statements(Dialect::SqlServer, &table, &grid).unwrap();
        assert_eq!(
            statements,
            [
                "UPDATE [dbo].[People] SET [Name] = N'Grace' WHERE [Id] = N'1'",
                "DELETE FROM [dbo].[People] WHERE [Id] = N'2'",
                "INSERT INTO [dbo].[People] ([Name]) VALUES (N'Linus')",
            ]
        );
    }

    #[test]
    fn binary_and_generated_columns_are_not_typed_in() {
        let column = |data_type: &str, generated: bool| ColumnInfo { name: "c".into(), data_type: data_type.into(), nullable: true, default: None, generated, primary_key: None, references: None };
        assert!(is_editable(Dialect::Postgres, &column("timestamp without time zone", false)));
        assert!(!is_editable(Dialect::SqlServer, &column("timestamp", false)));
        assert!(!is_editable(Dialect::Postgres, &column("bytea", false)));
        assert!(!is_editable(Dialect::Postgres, &column("integer", true)));
    }
}
