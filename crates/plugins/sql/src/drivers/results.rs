//! What running a script answers: each statement's rows or count, the server's messages,
//! and the error that stopped it.

use std::time::Duration;

use serde::{Deserialize, Serialize};

use crate::drivers::values::Value;

/// A column of a result.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Column {
    pub name: String,
    /// The type as the server names it (`int4`, `nvarchar`...).
    pub type_name: String,
}

/// The rows a statement returned.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct ResultSet {
    pub columns: Vec<Column>,
    pub rows: Vec<Vec<Value>>,
    /// Whether there were more rows than were kept.
    pub truncated: bool,
}

/// What one statement, or one batch, did.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Outcome {
    /// It returned rows.
    Rows(ResultSet),
    /// It changed rows, or ran without returning any; the count when the server gave one.
    Done { rows_affected: Option<u64> },
}

/// Why a script stopped before its end.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct RunError {
    pub message: String,
    /// The statement (or batch) that failed, counted from 0.
    pub statement: usize,
}

/// Everything a run of a script answered.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct RunReport {
    /// One per statement (or batch) that ran, in order; a statement that returned several
    /// sets of rows has one for each.
    pub outcomes: Vec<Outcome>,
    /// What the server said along the way (PostgreSQL's notices).
    pub messages: Vec<String>,
    /// The error that stopped the script; the statements after it did not run.
    pub error: Option<RunError>,
    pub elapsed: Duration,
}
