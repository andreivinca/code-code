//! A table's design: its columns as a grid of name, type, nullability and default, whose
//! changes become the statements that alter the table; and the `CREATE TABLE` script of
//! a table. A view's design is read-only.

use std::sync::Arc;

use anyhow::{Context, Result, bail};
use code_code_core::plugin::view::{Cell, Grid, GridColumn, GridRow, RowState, View, ViewBody};
use crate::drivers::Dialect;
use crate::drivers::schema::{ColumnInfo, IndexInfo, ObjectKind, ObjectName};

use crate::session::{Session, Use};
use crate::view_key::ViewKey;

const NAME: usize = 0;
const TYPE: usize = 1;
const NULLABLE: usize = 2;
const DEFAULT: usize = 3;

/// A column as the design grid holds it.
#[derive(Clone, Debug, PartialEq, Eq)]
struct ColumnDesign {
    name: String,
    data_type: String,
    nullable: bool,
    default: Option<String>,
}

impl ColumnDesign {
    /// The column a row of the design grid holds.
    fn of_cells(cells: &[Cell]) -> Result<Self> {
        let text = |index: usize| cells.get(index).filter(|cell| !cell.null).map(|cell| cell.text.trim().to_string()).unwrap_or_default();
        let name = text(NAME);
        let data_type = text(TYPE);
        anyhow::ensure!(!name.is_empty(), "A column needs a name");
        anyhow::ensure!(!data_type.is_empty(), "Column {name} needs a type");
        let nullable = match text(NULLABLE).to_uppercase().as_str() {
            "YES" | "" => true,
            "NO" => false,
            other => bail!("Nullable is YES or NO, not {other}"),
        };
        let default = Some(text(DEFAULT)).filter(|default| !default.is_empty());
        Ok(Self { name, data_type, nullable, default })
    }
}

/// The design of `object`, a table or view of `database`.
pub(crate) async fn design_view(session: &Arc<Session>, database: &str, kind: ObjectKind, object: &ObjectName) -> Result<View> {
    session.forget_columns(database, object);
    let columns = session.columns(database, object).await?;
    let editable = kind == ObjectKind::Table;
    let grid = grid(&columns, editable);
    let status = match editable {
        true => format!("{} columns · change, add or delete columns, then apply", columns.len()),
        false => format!("{} columns · a view's columns come from its query", columns.len()),
    };
    let key = ViewKey::Design { database: database.to_string(), kind, object: object.clone() };
    Ok(View { key: key.to_string(), title: format!("{} (design)", object.name), body: ViewBody::Grid(grid), status, error: None })
}

/// The columns as the design grid shows them.
fn grid(columns: &[ColumnInfo], editable: bool) -> Grid {
    let mut name = GridColumn::new("Name", "");
    name.key = true;
    let mut nullable = GridColumn::new("Nullable", "");
    nullable.choices = vec!["YES".into(), "NO".into()];
    let mut grid_columns = vec![name, GridColumn::new("Type", ""), nullable, GridColumn::new("Default", ""), GridColumn::new("Primary key", ""), GridColumn::new("References", "")];
    for column in grid_columns.iter_mut().take(DEFAULT + 1) {
        column.editable = editable;
    }
    let rows = columns
        .iter()
        .map(|column| {
            let nullable = match column.nullable {
                true => "YES",
                false => "NO",
            };
            let cells = vec![
                Cell::text(&column.name),
                Cell::text(&column.data_type),
                Cell::text(nullable),
                column.default.as_ref().map_or_else(Cell::null, Cell::text),
                column.primary_key.map_or_else(Cell::null, |place| Cell::text(place.to_string())),
                column.references.as_ref().map_or_else(Cell::null, |reference| Cell::text(format!("{}.{}({})", reference.table.schema, reference.table.name, reference.column))),
            ];
            GridRow::new(cells)
        })
        .collect();
    Grid { columns: grid_columns, rows, truncated: false, editable }
}

/// The statements that alter `table` as the design grid `grid` was changed.
pub(crate) fn statements(dialect: Dialect, table: &ObjectName, grid: &Grid) -> Result<Vec<String>> {
    let mut statements = Vec::new();
    for row in &grid.rows {
        match row.state {
            RowState::Unchanged => {}
            RowState::Added => statements.push(add_column(dialect, table, &ColumnDesign::of_cells(&row.cells)?)),
            RowState::Deleted => {
                let cells = row.original.as_ref().unwrap_or(&row.cells);
                statements.extend(drop_column(dialect, table, &ColumnDesign::of_cells(cells)?.name));
            }
            RowState::Changed => {
                let original = ColumnDesign::of_cells(row.original.as_ref().context("A changed row lost what it held")?)?;
                statements.extend(alter_column(dialect, table, &original, &ColumnDesign::of_cells(&row.cells)?));
            }
        }
    }
    Ok(statements)
}

/// Apply the design changes of `grid` to `table`, all or none.
pub(crate) async fn apply(session: &Arc<Session>, database: &str, table: &ObjectName, grid: &Grid) -> Result<usize> {
    let statements = statements(session.dialect(), table, grid)?;
    let count = statements.len();
    session.with(Some(database.to_string()), Use::Catalog, move |connection| Box::pin(async move { connection.apply(&statements, false).await })).await?;
    Ok(count)
}

fn add_column(dialect: Dialect, table: &ObjectName, column: &ColumnDesign) -> String {
    let table = dialect.qualified(table);
    let name = dialect.quote(&column.name);
    let default = column.default.as_ref().map(|default| format!(" DEFAULT {default}")).unwrap_or_default();
    match dialect {
        Dialect::Postgres => format!("ALTER TABLE {table} ADD COLUMN {name} {}{}{default}", column.data_type, not_null(column.nullable)),
        Dialect::SqlServer => format!("ALTER TABLE {table} ADD {name} {} {}{default}", column.data_type, null_or_not(column.nullable)),
    }
}

fn drop_column(dialect: Dialect, table: &ObjectName, name: &str) -> Vec<String> {
    let drop = format!("ALTER TABLE {} DROP COLUMN {}", dialect.qualified(table), dialect.quote(name));
    match dialect {
        Dialect::Postgres => vec![drop],
        Dialect::SqlServer => vec![drop_default(table, name), drop],
    }
}

/// The statements that change column `from` of `table` into `to`.
fn alter_column(dialect: Dialect, table: &ObjectName, from: &ColumnDesign, to: &ColumnDesign) -> Vec<String> {
    let qualified = dialect.qualified(table);
    let name = dialect.quote(&to.name);
    let mut statements = Vec::new();
    if from.name != to.name {
        statements.push(match dialect {
            Dialect::Postgres => format!("ALTER TABLE {qualified} RENAME COLUMN {} TO {name}", dialect.quote(&from.name)),
            Dialect::SqlServer => {
                let column = format!("{qualified}.{}", dialect.quote(&from.name));
                format!("EXEC sp_rename {}, {}, N'COLUMN'", dialect.string(&column), dialect.string(&to.name))
            }
        });
    }
    match dialect {
        Dialect::Postgres => {
            if from.data_type != to.data_type {
                statements.push(format!("ALTER TABLE {qualified} ALTER COLUMN {name} TYPE {}", to.data_type));
            }
            if from.nullable != to.nullable {
                let change = match to.nullable {
                    true => "DROP NOT NULL",
                    false => "SET NOT NULL",
                };
                statements.push(format!("ALTER TABLE {qualified} ALTER COLUMN {name} {change}"));
            }
            if from.default != to.default {
                let change = match &to.default {
                    Some(default) => format!("SET DEFAULT {default}"),
                    None => "DROP DEFAULT".to_string(),
                };
                statements.push(format!("ALTER TABLE {qualified} ALTER COLUMN {name} {change}"));
            }
        }
        // SQL Server changes no column's type while the column has a default: the old one goes first.
        Dialect::SqlServer => {
            if from.default != to.default {
                statements.push(drop_default(table, &to.name));
            }
            if from.data_type != to.data_type || from.nullable != to.nullable {
                statements.push(format!("ALTER TABLE {qualified} ALTER COLUMN {name} {} {}", to.data_type, null_or_not(to.nullable)));
            }
            if let Some(default) = to.default.as_ref().filter(|_| from.default != to.default) {
                statements.push(format!("ALTER TABLE {qualified} ADD DEFAULT {default} FOR {name}"));
            }
        }
    }
    statements
}

/// The batch that drops the default constraint of column `name` of `table`, if it has one:
/// SQL Server names it, so its name is looked up first.
fn drop_default(table: &ObjectName, name: &str) -> String {
    let dialect = Dialect::SqlServer;
    let qualified = dialect.qualified(table);
    format!(
        "DECLARE @name sysname = (SELECT d.name FROM sys.default_constraints d JOIN sys.columns c ON c.object_id = d.parent_object_id AND c.column_id = d.parent_column_id \
         WHERE d.parent_object_id = OBJECT_ID({}) AND c.name = {}); \
         IF @name IS NOT NULL EXEC(N'ALTER TABLE {} DROP CONSTRAINT ' + QUOTENAME(@name))",
        dialect.string(&qualified),
        dialect.string(name),
        qualified.replace('\'', "''"),
    )
}

fn not_null(nullable: bool) -> &'static str {
    match nullable {
        true => "",
        false => " NOT NULL",
    }
}

fn null_or_not(nullable: bool) -> &'static str {
    match nullable {
        true => "NULL",
        false => "NOT NULL",
    }
}

/// The `CREATE TABLE` script of `table`: its columns, its keys, then its other indexes.
pub(crate) fn create_table(dialect: Dialect, table: &ObjectName, columns: &[ColumnInfo], indexes: &[IndexInfo]) -> String {
    let qualified = dialect.qualified(table);
    let mut lines: Vec<String> = columns
        .iter()
        .map(|column| {
            let default = column.default.as_ref().map(|default| format!(" DEFAULT {default}")).unwrap_or_default();
            let generated = match column.generated && column.default.is_none() {
                true => " /* filled in by the server */",
                false => "",
            };
            format!("    {} {}{}{default}{generated}", dialect.quote(&column.name), column.data_type, not_null(column.nullable))
        })
        .collect();
    let quoted = |names: &[String]| names.iter().map(|name| dialect.quote(name)).collect::<Vec<_>>().join(", ");
    if let Some(primary) = indexes.iter().find(|index| index.primary_key) {
        lines.push(format!("    CONSTRAINT {} PRIMARY KEY ({})", dialect.quote(&primary.name), quoted(&primary.columns)));
    }
    for column in columns {
        if let Some(reference) = &column.references {
            lines.push(format!("    FOREIGN KEY ({}) REFERENCES {} ({})", dialect.quote(&column.name), dialect.qualified(&reference.table), dialect.quote(&reference.column)));
        }
    }
    let mut script = format!("CREATE TABLE {qualified} (\n{}\n);\n", lines.join(",\n"));
    for index in indexes.iter().filter(|index| !index.primary_key) {
        let unique = match index.unique {
            true => "UNIQUE ",
            false => "",
        };
        script.push_str(&format!("CREATE {unique}INDEX {} ON {qualified} ({});\n", dialect.quote(&index.name), quoted(&index.columns)));
    }
    script
}

#[cfg(test)]
mod tests {
    use crate::drivers::schema::Reference;

    use super::*;

    fn columns() -> Vec<ColumnInfo> {
        vec![
            ColumnInfo { name: "id".into(), data_type: "integer".into(), nullable: false, default: None, generated: true, primary_key: Some(1), references: None },
            ColumnInfo {
                name: "owner".into(),
                data_type: "integer".into(),
                nullable: true,
                default: None,
                generated: false,
                primary_key: None,
                references: Some(Reference { table: ObjectName::new("public", "users"), column: "id".into() }),
            },
        ]
    }

    #[test]
    fn a_changed_design_alters_the_table() {
        let mut grid = grid(&columns(), true);
        grid.set_cell(1, NAME, Some("owner_id".into())).unwrap();
        grid.set_cell(1, NULLABLE, Some("NO".into())).unwrap();
        let added = grid.add_row().unwrap();
        grid.rows[added].cells[NAME] = Cell::text("note");
        grid.rows[added].cells[TYPE] = Cell::text("text");
        let table = ObjectName::new("public", "items");
        assert_eq!(
            statements(Dialect::Postgres, &table, &grid).unwrap(),
            [
                "ALTER TABLE \"public\".\"items\" RENAME COLUMN \"owner\" TO \"owner_id\"",
                "ALTER TABLE \"public\".\"items\" ALTER COLUMN \"owner_id\" SET NOT NULL",
                "ALTER TABLE \"public\".\"items\" ADD COLUMN \"note\" text",
            ]
        );
        let sql_server = statements(Dialect::SqlServer, &table, &grid).unwrap();
        assert_eq!(sql_server[0], "EXEC sp_rename N'[public].[items].[owner]', N'owner_id', N'COLUMN'");
        assert_eq!(sql_server[1], "ALTER TABLE [public].[items] ALTER COLUMN [owner_id] integer NOT NULL");
    }

    #[test]
    fn sql_server_drops_the_old_default_before_the_type_changes() {
        let column = |data_type: &str, default: &str| ColumnDesign { name: "owner".into(), data_type: data_type.into(), nullable: true, default: Some(default.into()) };
        let changes = alter_column(Dialect::SqlServer, &ObjectName::new("dbo", "items"), &column("int", "0"), &column("nvarchar(20)", "N'none'"));
        assert_eq!(changes.len(), 3);
        assert!(changes[0].contains("DROP CONSTRAINT"), "{}", changes[0]);
        assert_eq!(changes[1], "ALTER TABLE [dbo].[items] ALTER COLUMN [owner] nvarchar(20) NULL");
        assert_eq!(changes[2], "ALTER TABLE [dbo].[items] ADD DEFAULT N'none' FOR [owner]");
    }

    #[test]
    fn a_column_needs_a_name_and_a_type() {
        let mut grid = grid(&columns(), true);
        grid.add_row().unwrap();
        assert!(statements(Dialect::Postgres, &ObjectName::new("public", "items"), &grid).is_err());
    }

    #[test]
    fn a_table_scripts_as_create() {
        let indexes = vec![
            IndexInfo { name: "items_pkey".into(), columns: vec!["id".into()], unique: true, primary_key: true },
            IndexInfo { name: "items_owner".into(), columns: vec!["owner".into()], unique: false, primary_key: false },
        ];
        let script = create_table(Dialect::Postgres, &ObjectName::new("public", "items"), &columns(), &indexes);
        assert_eq!(
            script,
            "CREATE TABLE \"public\".\"items\" (\n    \"id\" integer NOT NULL /* filled in by the server */,\n    \"owner\" integer,\n    CONSTRAINT \"items_pkey\" PRIMARY KEY (\"id\"),\n    FOREIGN KEY (\"owner\") REFERENCES \"public\".\"users\" (\"id\")\n);\nCREATE INDEX \"items_owner\" ON \"public\".\"items\" (\"owner\");\n"
        );
    }
}
