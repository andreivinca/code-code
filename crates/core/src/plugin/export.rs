//! A grid written out as a file: CSV, JSON, or text in aligned columns (what SQL Server
//! Management Studio calls Results to Text).

use super::view::{Cell, Grid};

/// How a grid is written out.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ExportFormat {
    /// The column names, then a line per row, the cells separated by commas and quoted
    /// when they need it (RFC 4180); `NULL` is an empty cell.
    Csv,
    /// An array with an object per row, by column name; `NULL` is `null`, a numeric
    /// column's cells are numbers.
    Json,
    /// The column names over a line of dashes as wide as each column's longest value,
    /// the rows aligned under them, then how many rows there are.
    Text,
}

impl ExportFormat {
    /// The format named `name`: `csv`, `json` or `text`.
    pub fn named(name: &str) -> Option<Self> {
        match name {
            "csv" => Some(Self::Csv),
            "json" => Some(Self::Json),
            "text" => Some(Self::Text),
            _ => None,
        }
    }

    /// The extension of a file in this format.
    pub fn extension(self) -> &'static str {
        match self {
            Self::Csv => "csv",
            Self::Json => "json",
            Self::Text => "txt",
        }
    }

    /// The MIME type of a file in this format.
    pub fn mime_type(self) -> &'static str {
        match self {
            Self::Csv => "text/csv",
            Self::Json => "application/json",
            Self::Text => "text/plain",
        }
    }

    /// The grid's columns and rows in this format.
    pub fn write(self, grid: &Grid) -> String {
        match self {
            Self::Csv => csv(grid),
            Self::Json => json(grid),
            Self::Text => text(grid),
        }
    }
}

fn csv(grid: &Grid) -> String {
    let header = grid.columns.iter().map(|column| csv_field(&column.name)).collect::<Vec<_>>().join(",");
    let rows = grid.rows.iter().map(|row| row.cells.iter().map(csv_cell).collect::<Vec<_>>().join(","));
    std::iter::once(header).chain(rows).map(|line| line + "\r\n").collect()
}

/// A cell as a CSV field: empty for `NULL`.
fn csv_cell(cell: &Cell) -> String {
    match cell.null {
        true => String::new(),
        false => csv_field(&cell.text),
    }
}

/// `text` as a CSV field: quoted, its quotes doubled, when it holds a comma, a quote or a line break.
fn csv_field(text: &str) -> String {
    match text.contains([',', '"', '\n', '\r']) {
        true => format!("\"{}\"", text.replace('"', "\"\"")),
        false => text.to_string(),
    }
}

fn json(grid: &Grid) -> String {
    let names: Vec<String> = grid.columns.iter().map(|column| serde_json::Value::from(column.name.as_str()).to_string()).collect();
    let rows: Vec<String> = grid
        .rows
        .iter()
        .map(|row| {
            let fields: Vec<String> = names
                .iter()
                .zip(&row.cells)
                .zip(&grid.columns)
                .map(|((name, cell), column)| format!("    {name}: {}", json_value(cell, column.numeric)))
                .collect();
            format!("  {{\n{}\n  }}", fields.join(",\n"))
        })
        .collect();
    match rows.is_empty() {
        true => "[]\n".to_string(),
        false => format!("[\n{}\n]\n", rows.join(",\n")),
    }
}

/// A cell as a JSON value: `null`, a number when its column is numeric and it reads as
/// one, else a string.
fn json_value(cell: &Cell, numeric: bool) -> String {
    if cell.null {
        return "null".to_string();
    }
    match numeric && serde_json::from_str::<serde_json::Number>(cell.text.trim()).is_ok() {
        true => cell.text.trim().to_string(),
        false => serde_json::Value::from(cell.text.as_str()).to_string(),
    }
}

fn text(grid: &Grid) -> String {
    let shown = |cell: &Cell| cell.shown().replace(['\r', '\n'], " ");
    let widths: Vec<usize> = grid
        .columns
        .iter()
        .enumerate()
        .map(|(index, column)| grid.rows.iter().filter_map(|row| row.cells.get(index)).map(|cell| shown(cell).chars().count()).fold(column.name.chars().count(), usize::max))
        .collect();
    let line = |cells: Vec<String>| {
        let padded: Vec<String> = cells
            .iter()
            .zip(&widths)
            .zip(&grid.columns)
            .map(|((cell, width), column)| match column.numeric {
                true => format!("{cell:>width$}"),
                false => format!("{cell:<width$}"),
            })
            .collect();
        padded.join(" ").trim_end().to_string()
    };
    let mut lines = vec![line(grid.columns.iter().map(|column| column.name.clone()).collect())];
    lines.push(widths.iter().map(|width| "-".repeat(*width)).collect::<Vec<_>>().join(" "));
    lines.extend(grid.rows.iter().map(|row| line(row.cells.iter().map(shown).collect())));
    let count = grid.rows.len();
    lines.push(String::new());
    let noun = match count {
        1 => "row",
        _ => "rows",
    };
    lines.push(format!("({count} {noun} affected)"));
    lines.join("\n") + "\n"
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::plugin::view::{GridColumn, GridRow};

    fn grid() -> Grid {
        let mut id = GridColumn::new("id", "int");
        id.numeric = true;
        let columns = vec![id, GridColumn::new("name", "nvarchar(200)")];
        let row = GridRow::new;
        let rows = vec![row(vec![Cell::text("1"), Cell::text("Northwind, Ltd")]), row(vec![Cell::text("12"), Cell::null()])];
        Grid { columns, rows, ..Grid::default() }
    }

    #[test]
    fn csv_quotes_only_what_needs_it() {
        assert_eq!(ExportFormat::Csv.write(&grid()), "id,name\r\n1,\"Northwind, Ltd\"\r\n12,\r\n");
    }

    #[test]
    fn json_keeps_the_column_order_numbers_and_nulls() {
        let written = ExportFormat::Json.write(&grid());
        assert_eq!(written, "[\n  {\n    \"id\": 1,\n    \"name\": \"Northwind, Ltd\"\n  },\n  {\n    \"id\": 12,\n    \"name\": null\n  }\n]\n");
        assert!(serde_json::from_str::<serde_json::Value>(&written).is_ok());
    }

    #[test]
    fn text_underlines_each_column_as_wide_as_its_longest_value() {
        let expected = "id name\n-- --------------\n 1 Northwind, Ltd\n12 NULL\n\n(2 rows affected)\n";
        assert_eq!(ExportFormat::Text.write(&grid()), expected);
    }
}
