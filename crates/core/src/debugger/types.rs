//! The parts of the protocol's bodies the IDE reads.

use std::path::PathBuf;

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct StackFrame {
    /// Valid only while the program stays stopped where it is.
    pub id: i64,
    pub name: String,
    pub source: Option<Source>,
    /// One-based; 0 when the frame has no source.
    #[serde(default)]
    pub line: usize,
    #[serde(default)]
    pub column: usize,
}

impl StackFrame {
    /// The frame's file, when it has one on disk.
    pub fn path(&self) -> Option<&PathBuf> {
        self.source.as_ref().and_then(|s| s.path.as_ref())
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Source {
    pub path: Option<PathBuf>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Scope {
    pub name: String,
    pub variables_reference: i64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Variable {
    pub name: String,
    pub value: String,
    #[serde(rename = "type")]
    pub type_name: Option<String>,
    /// Non-zero when the value has members to expand.
    #[serde(default)]
    pub variables_reference: i64,
}

/// Why the program stopped, from a `stopped` event.
#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Stopped {
    pub reason: String,
    pub thread_id: Option<i64>,
    pub text: Option<String>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Thread {
    pub id: i64,
}
