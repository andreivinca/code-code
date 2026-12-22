//! Watch expressions: the Debug tab's Watch section evaluates them wherever the
//! app pauses, agents read them over MCP, and they are saved with the solution.

use std::future::Future;

use serde::Serialize;

use crate::debugger::{self, DapClient, Inspected};
use crate::workspace::Workspace;

/// A watch expression and its value in a frame, or why it has none.
#[derive(Debug, Clone, Serialize)]
pub struct WatchValue {
    pub expression: String,
    #[serde(flatten)]
    pub value: Option<Inspected>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
}

/// The watch expressions and, while an app is paused, their values.
pub struct WatchesReport {
    pub paused: bool,
    pub frame: usize,
    pub watches: Vec<WatchValue>,
}

impl Workspace {
    pub fn watches(&self) -> &[String] {
        &self.watches
    }

    /// Watch `expression` too.
    pub fn add_watch(&mut self, expression: &str) -> anyhow::Result<()> {
        let expression = expression.trim();
        anyhow::ensure!(!expression.is_empty(), "The expression is empty");
        self.watches.push(expression.to_string());
        self.watches_changed();
        Ok(())
    }

    /// Stop watching `expression` (its first watch, when it is there twice).
    pub fn remove_watch(&mut self, expression: &str) -> anyhow::Result<()> {
        let ix = self
            .watches
            .iter()
            .position(|watch| watch == expression.trim())
            .ok_or_else(|| anyhow::anyhow!("No watch `{expression}`"))?;
        self.remove_watch_at(ix);
        Ok(())
    }

    pub(in crate::workspace) fn remove_watch_at(&mut self, ix: usize) {
        if ix < self.watches.len() {
            self.watches.remove(ix);
            self.watches_changed();
        }
    }

    fn watches_changed(&mut self) {
        self.persist();
        self.refresh_watches();
    }

    /// The watch expressions and, while an app is paused, their values in frame
    /// `frame` (`depth` levels of members).
    pub fn watches_report(&self, frame: usize, depth: usize) -> anyhow::Result<impl Future<Output = WatchesReport> + use<>> {
        let at = self.paused_frame(frame)?;
        let watches = self.watches.clone();
        Ok(async move {
            let paused = at.is_some();
            let watches = match at {
                Some(at) => evaluate_watches(&at.client, at.frame_id, &watches, depth).await,
                None => watches.into_iter().map(|expression| WatchValue { expression, value: None, error: None }).collect(),
            };
            WatchesReport { paused, frame, watches }
        })
    }
}

/// Each of `watches` evaluated in a frame: its value, type and members, or why it failed.
pub(in crate::workspace) async fn evaluate_watches(client: &DapClient, frame_id: i64, watches: &[String], depth: usize) -> Vec<WatchValue> {
    let mut values = Vec::with_capacity(watches.len());
    for expression in watches {
        let value = match debugger::evaluate(client, frame_id, expression, depth).await {
            Ok(value) => WatchValue { expression: expression.clone(), value: Some(value), error: None },
            Err(e) => WatchValue { expression: expression.clone(), value: None, error: Some(format!("{e:#}")) },
        };
        values.push(value);
    }
    values
}
