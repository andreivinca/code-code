//! What a thread has used, over all its turns.

use loft_client::model::ThreadModel;
use loft_protocol::{ContextUse, Turn, Usage};

/// A thread's numbers: how full the context is now, the tokens it has used, and what it
/// has cost (when the agent says).
#[derive(Default)]
pub struct ThreadStats {
    pub context: Option<ContextUse>,
    pub input: u64,
    pub cache_read: u64,
    pub cache_write: u64,
    pub output: u64,
    pub cost: Option<f64>,
    /// Some of the cost is an estimate at API prices.
    pub estimated: bool,
}

impl ThreadStats {
    /// The numbers of `model`, with `estimate` for the cost of a turn whose agent told none.
    pub fn of(model: &ThreadModel, estimate: impl Fn(&Turn, &Usage) -> Option<f64>) -> Self {
        let mut stats = Self { context: context_of(model), ..Self::default() };
        for turn in &model.turns {
            let Some(usage) = &turn.usage else {
                continue;
            };
            stats.input += usage.input_tokens;
            stats.cache_read += usage.cache_read_tokens;
            stats.cache_write += usage.cache_write_tokens;
            stats.output += usage.output_tokens;
            let estimated = match usage.cost_usd {
                Some(_) => None,
                None => estimate(turn, usage),
            };
            stats.estimated |= estimated.is_some();
            if let Some(cost) = usage.cost_usd.or(estimated) {
                *stats.cost.get_or_insert(0.) += cost;
            }
        }
        stats
    }

    pub fn is_empty(&self) -> bool {
        self.context.is_none() && self.total() == 0 && self.cost.is_none()
    }

    pub fn total(&self) -> u64 {
        self.input + self.cache_read + self.cache_write + self.output
    }

    /// How much of the context is used, from 0 to 1, when its size is known.
    pub fn fraction(&self) -> Option<f32> {
        let context = self.context?;
        Some(context.tokens as f32 / context.window?.max(1) as f32)
    }
}

/// The context of the agent the thread has now, as last told.
fn context_of(model: &ThreadModel) -> Option<ContextUse> {
    let own = || model.turns.iter().rev().filter(|turn| turn.harness.as_ref().unwrap_or(&model.thread.harness) == &model.thread.harness);
    let context = own().find_map(|turn| turn.context)?;
    // A window said once (Claude says it at a turn's end) still holds.
    let window = context.window.or_else(|| own().find_map(|turn| turn.context?.window));
    Some(ContextUse { window, ..context })
}
