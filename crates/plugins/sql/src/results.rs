//! What a run of a script shows: a grid per set of rows it returned, and its messages.

use code_code_core::plugin::view::{Cell, Grid, GridColumn, GridRow, View, ViewBody};
use crate::drivers::results::{Outcome, ResultSet, RunReport};
use crate::drivers::values::Value;

/// The most rows of one result a run keeps.
pub(crate) const MAX_ROWS: usize = 5000;

/// The views of `report`, a run of `source`: its results, then its messages.
pub(crate) fn views(report: &RunReport, source: &str) -> Vec<View> {
    let sets: Vec<&ResultSet> = report
        .outcomes
        .iter()
        .filter_map(|outcome| match outcome {
            Outcome::Rows(set) => Some(set),
            Outcome::Done { .. } => None,
        })
        .collect();
    let mut views: Vec<View> = sets
        .iter()
        .enumerate()
        .map(|(index, set)| {
            let title = match sets.len() {
                1 => "Results".to_string(),
                _ => format!("Results {}", index + 1),
            };
            View { key: format!("results:{source}:{index}"), title, body: ViewBody::Grid(grid(set)), status: rows_status(set), error: None }
        })
        .collect();
    let error = report.error.as_ref().map(|error| error.message.clone());
    views.push(View { key: format!("messages:{source}"), title: "Messages".into(), body: ViewBody::Text(messages(report)), status: summary(report), error });
    views
}

/// What the status bar says of `report`.
pub(crate) fn summary(report: &RunReport) -> String {
    let elapsed = format!("{} ms", report.elapsed.as_millis());
    match &report.error {
        Some(error) => format!("Failed at statement {} · {elapsed}", error.statement + 1),
        None => format!("Completed · {elapsed}"),
    }
}

/// The rows of `set` as a read-only grid.
pub(crate) fn grid(set: &ResultSet) -> Grid {
    let columns = set
        .columns
        .iter()
        .enumerate()
        .map(|(index, column)| {
            let mut grid_column = GridColumn::new(&column.name, &column.type_name);
            grid_column.numeric = is_numeric(set, index);
            grid_column
        })
        .collect();
    let rows = set.rows.iter().map(|row| GridRow::new(row.iter().map(cell).collect())).collect();
    Grid { columns, rows, truncated: set.truncated, editable: false }
}

/// A value as a grid's cell.
pub(crate) fn cell(value: &Value) -> Cell {
    match value {
        Value::Null => Cell::null(),
        value => Cell::text(value.to_string()),
    }
}

/// Whether the column at `index` holds numbers, and nothing else but nulls.
fn is_numeric(set: &ResultSet, index: usize) -> bool {
    let mut values = set.rows.iter().filter_map(|row| row.get(index)).filter(|value| !value.is_null()).peekable();
    values.peek().is_some() && values.all(Value::is_number)
}

/// `42 rows`, and whether more were left out.
fn rows_status(set: &ResultSet) -> String {
    let rows = match set.rows.len() {
        1 => "1 row".to_string(),
        count => format!("{count} rows"),
    };
    match set.truncated {
        true => format!("{rows} (the first {MAX_ROWS} only)"),
        false => rows,
    }
}

/// What each statement did, what the server said, and the error.
fn messages(report: &RunReport) -> String {
    let mut lines = Vec::new();
    for outcome in &report.outcomes {
        match outcome {
            Outcome::Rows(set) => lines.push(format!("({} returned)", rows_status(set))),
            Outcome::Done { rows_affected: Some(rows) } => lines.push(format!("({rows} rows affected)")),
            Outcome::Done { rows_affected: None } => lines.push("Done".to_string()),
        }
    }
    lines.extend(report.messages.iter().cloned());
    if let Some(error) = &report.error {
        lines.push(format!("Statement {}: {}", error.statement + 1, error.message));
    }
    lines.push(summary(report));
    lines.join("\n")
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use crate::drivers::results::{Column, RunError};

    use super::*;

    fn set() -> ResultSet {
        let columns = vec![Column { name: "id".into(), type_name: "int4".into() }, Column { name: "name".into(), type_name: "text".into() }];
        let rows = vec![vec![Value::Int(1), Value::Text("Ada".into())], vec![Value::Null, Value::Null]];
        ResultSet { columns, rows, truncated: false }
    }

    #[test]
    fn a_run_shows_its_results_then_its_messages() {
        let report = RunReport {
            outcomes: vec![Outcome::Rows(set()), Outcome::Done { rows_affected: Some(3) }],
            messages: vec!["NOTICE: hello".into()],
            error: Some(RunError { message: "syntax error".into(), statement: 2 }),
            elapsed: Duration::from_millis(42),
        };
        let views = views(&report, "Query 1.sql");
        assert_eq!(views.len(), 2);
        assert_eq!(views[0].title, "Results");
        let grid = views[0].grid().unwrap();
        assert!(grid.columns[0].numeric);
        assert!(!grid.columns[1].numeric);
        assert!(grid.rows[1].cells[0].null);
        assert_eq!(views[0].status, "2 rows");
        let ViewBody::Text(text) = &views[1].body else {
            panic!("messages are text");
        };
        assert_eq!(text, "(2 rows returned)\n(3 rows affected)\nNOTICE: hello\nStatement 3: syntax error\nFailed at statement 3 · 42 ms");
        assert_eq!(views[1].error.as_deref(), Some("syntax error"));
    }
}
