//! What the thread shown has used: how full its agent's context is, the limits of the
//! account's plan, and its tokens and cost.

use agent_chat_model::limits::{CLAUDE_USAGE_PAGE, Limit, PlanLimits};
use agent_chat_model::reports::tokens;
use agent_chat_model::stats::ThreadStats;
use code_code_tui_kit::theme;
use loft_protocol::{HarnessId, Thread};
use ratatui::style::Color;

use crate::action::{Action, PopupOf};
use crate::popup::Choice;
use crate::store::Store;

/// The columns of a bar.
const BAR: usize = 6;

/// The columns the name before a bar takes, so the bars line up.
const NAME: usize = 15;

/// The circle, filled as far as the context is, by quarters.
const PIE: [&str; 5] = ["○", "◔", "◑", "◕", "●"];

fn stats(store: &Store) -> ThreadStats {
    store.shown_model().map(|model| ThreadStats::of(model, |_, _| None)).unwrap_or_default()
}

/// How full the context is, for the chip below the message.
pub fn label(store: &Store) -> String {
    match stats(store).fraction() {
        Some(fraction) => format!("{} {}", pie(fraction), percent(fraction * 100.)),
        None => format!("{} Usage", PIE[0]),
    }
}

/// Only an empty context has an empty circle.
fn pie(fraction: f32) -> &'static str {
    let last = PIE.len() - 1;
    PIE[((fraction.clamp(0., 1.) * last as f32).ceil() as usize).min(last)]
}

/// What the list shows.
pub fn choices(store: &Store, thread: &Thread) -> Vec<Choice> {
    let stats = stats(store);
    let mut choices = vec![context(&stats).under("Context")];
    choices.extend(plan(store, &thread.harness));
    if stats.total() > 0 {
        choices.push(fact("Tokens used", tokens(stats.total() as f64)).under("This thread"));
    }
    if let Some(cost) = stats.cost {
        choices.push(fact("Cost", format!("${cost:.2}")).under("This thread"));
    }
    choices
}

fn context(stats: &ThreadStats) -> Choice {
    let held = stats.context.map(|context| tokens(context.tokens as f64));
    match (held, stats.fraction(), stats.context.and_then(|context| context.window)) {
        (Some(held), Some(fraction), Some(window)) => {
            let color = if fraction >= 0.75 { theme::WARNING } else { theme::ACCENT };
            gauge("Context window", fraction * 100., Some(format!("{held} of {}", tokens(window as f64))), color)
        }
        (Some(held), ..) => fact("Context window", format!("{held} tokens")),
        (None, ..) => fact("Context window", "not reported yet"),
    }
}

/// The plan's limits, once the agent reported any.
fn plan(store: &Store, harness: &HarnessId) -> Vec<Choice> {
    const PLAN: &str = "Plan usage";
    let Some(limits) = store.limits_of(harness) else {
        return Vec::new();
    };
    let PlanLimits { plan, current, weekly, credits, resets } = limits;
    let mut choices: Vec<Choice> = plan.iter().map(|plan| fact("Plan", plan.clone()).under(PLAN)).collect();
    choices.extend(current.iter().map(|limit| limit_row(limit).under(PLAN)));
    choices.extend(credits.iter().map(|credits| fact("Credits", credits.clone()).under(PLAN)));
    for limit in weekly {
        choices.push(limit_row(limit).under("Weekly limits"));
        choices.extend(limit.shares.iter().map(|(name, share)| fact(format!("  {name}"), percent(*share)).under("Weekly limits")));
    }
    const RESETS: &str = "Limit resets";
    choices.extend(resets.iter().map(|reset| {
        let detail = reset.note.clone().unwrap_or_default();
        Choice::new(reset.title.clone(), Action::Open(PopupOf::ResetLimits(reset.clone()))).detail(detail).marked(("↻", theme::ACCENT)).under(RESETS)
    }));
    if harness.as_str() == HarnessId::CLAUDE {
        choices.push(Choice::new("Resets on claude.ai", Action::Copy(CLAUDE_USAGE_PAGE.into())).detail("copy link").under(RESETS));
    }
    choices
}

fn limit_row(limit: &Limit) -> Choice {
    let color = if limit.warn { theme::WARNING } else { theme::ACCENT };
    gauge(&limit.label, limit.used, limit.note.clone(), color)
}

/// A row with a bar. In a narrow chat the end of the bar and of the note are cut, never the
/// percent.
fn gauge(label: &str, used: f32, note: Option<String>, color: Color) -> Choice {
    let filled = ((used / 100. * BAR as f32).ceil() as usize).min(BAR);
    let bar = format!("{}{}", "━".repeat(filled), "─".repeat(BAR - filled));
    let told = std::iter::once(percent(used)).chain(note).collect::<Vec<_>>().join(" · ");
    fact(format!("{label:<NAME$} {bar}"), told).marked(("●", color))
}

/// A row that only tells: it cannot be chosen.
fn fact(label: impl Into<String>, value: impl Into<String>) -> Choice {
    Choice::new(label, Action::Nothing).detail(value).only_if(false)
}

fn percent(value: f32) -> String {
    match value {
        value if value > 0. && value < 1. => "<1%".into(),
        value => format!("{}%", value.round() as i64),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_circle_is_empty_only_for_an_empty_context() {
        assert_eq!([0., 0.07, 0.5, 0.76, 1., 1.2].map(pie), ["○", "◔", "◑", "●", "●", "●"]);
    }
}
