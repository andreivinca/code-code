//! Watch expressions: the Debug tab's Watch section evaluates them wherever the
//! app pauses, agents read them over MCP, and they are saved with the solution.

use std::future::Future;

use gpui_kit::*;
use serde_json::{Value, json};

use super::Workspace;
use crate::debugger::{self, DapClient};

impl Workspace {
    /// Watch `expression` too.
    pub fn add_watch(&mut self, expression: &str, cx: &mut Context<Self>) -> anyhow::Result<()> {
        let expression = expression.trim();
        anyhow::ensure!(!expression.is_empty(), "The expression is empty");
        self.watches.push(expression.to_string());
        self.watches_changed(cx);
        Ok(())
    }

    /// Stop watching `expression` (its first watch, when it is there twice).
    pub fn remove_watch(&mut self, expression: &str, cx: &mut Context<Self>) -> anyhow::Result<()> {
        let ix = self
            .watches
            .iter()
            .position(|watch| watch == expression.trim())
            .ok_or_else(|| anyhow::anyhow!("No watch `{expression}`"))?;
        self.remove_watch_at(ix, cx);
        Ok(())
    }

    pub(super) fn remove_watch_at(&mut self, ix: usize, cx: &mut Context<Self>) {
        if ix < self.watches.len() {
            self.watches.remove(ix);
            self.watches_changed(cx);
        }
    }

    fn watches_changed(&mut self, cx: &mut Context<Self>) {
        self.persist();
        self.show_watches(cx);
    }

    /// Hand the watch expressions to the Debug panel, which evaluates them.
    pub(super) fn show_watches(&mut self, cx: &mut Context<Self>) {
        let watches = self.watches.clone();
        self.debug_panel.update(cx, |panel, cx| panel.set_watches(watches, cx));
    }

    /// The watch expressions and, while an app is paused, their values in frame
    /// `frame` (`depth` levels of members).
    pub fn watches_report(&self, frame: usize, depth: usize) -> anyhow::Result<impl Future<Output = Value> + use<>> {
        let at = self.paused_frame(frame)?;
        let watches = self.watches.clone();
        Ok(async move {
            let paused = at.is_some();
            let values = match at {
                Some((client, frame_id)) => evaluate_watches(&client, frame_id, &watches, depth).await,
                None => watches.iter().map(|expression| json!({ "expression": expression })).collect(),
            };
            json!({ "paused": paused, "frame": frame, "watches": values })
        })
    }
}

/// Each of `watches` evaluated in a frame: its value, type and members, or why it failed.
pub(super) async fn evaluate_watches(client: &DapClient, frame_id: i64, watches: &[String], depth: usize) -> Vec<Value> {
    let mut values = Vec::with_capacity(watches.len());
    for expression in watches {
        let mut value = match debugger::evaluate(client, frame_id, expression, depth).await {
            Ok(value) => value,
            Err(e) => json!({ "error": format!("{e:#}") }),
        };
        value["expression"] = json!(expression);
        values.push(value);
    }
    values
}
