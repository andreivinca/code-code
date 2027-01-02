//! The icons that say at a glance how a run or a test went.

use agent_chat_ui::spinner::Spinner;
use code_code_chat::test_runs::TestRunState;
use code_code_core::plugin::TestOutcome;
use gpui_kit::assets::IconName;
use gpui_kit::component::{ActiveTheme as _, Icon, Sizable as _, Size};
use gpui_kit::*;

/// How much of its color the card of a run has, and the circle around its mark.
const CARD_OPACITY: f32 = 0.08;
const BADGE_OPACITY: f32 = 0.16;

/// How much of the text's color is under a count.
const COUNT_OPACITY: f32 = 0.08;

/// What says at a glance how a run stands.
pub fn mark(state: TestRunState, cx: &App) -> AnyElement {
    let (icon, color) = run_icon(state, cx);
    match state {
        TestRunState::Running => Spinner::new().into_any_element(),
        _ => Icon::new(icon).small().flex_none().text_color(color).into_any_element(),
    }
}

/// [`mark`] in a circle of its color, `size` wide.
pub fn badge(state: TestRunState, size: Pixels, cx: &App) -> Div {
    let (_, color) = run_icon(state, cx);
    div().flex().flex_none().items_center().justify_center().size(size).rounded_full().bg(color.opacity(BADGE_OPACITY)).child(mark(state, cx))
}

/// What the card of a run that stands so is filled with.
pub fn card_fill(state: TestRunState, cx: &App) -> Hsla {
    run_icon(state, cx).1.opacity(CARD_OPACITY)
}

/// How many tests are under a row.
pub fn count(tests: usize, cx: &App) -> Div {
    let colors = &cx.theme().colors;
    div().flex_none().px_1p5().rounded_full().bg(colors.foreground.opacity(COUNT_OPACITY)).text_xs().text_color(colors.muted_foreground).child(tests.to_string())
}

/// The icon of a run that stands so, and its color; one that goes on has a spinner in its place.
fn run_icon(state: TestRunState, cx: &App) -> (IconName, Hsla) {
    let colors = &cx.theme().colors;
    match state {
        TestRunState::Running => (IconName::LoaderCircle, colors.muted_foreground),
        TestRunState::Sending => (IconName::CircleArrowUp, colors.muted_foreground),
        TestRunState::Queued => (IconName::Clock, colors.muted_foreground),
        TestRunState::Passed => (IconName::Check, colors.success),
        TestRunState::Failed | TestRunState::NotStarted => (IconName::CircleX, colors.danger),
        TestRunState::Stopped | TestRunState::Interrupted => (IconName::CircleAlert, colors.warning),
    }
}

/// What says at a glance how a test ended, or that it did not run, as large as `size`.
pub fn test_mark(outcome: Option<TestOutcome>, size: Size, cx: &App) -> AnyElement {
    let (icon, color) = test_icon(outcome, cx);
    Icon::new(icon).with_size(size).flex_none().text_color(color).into_any_element()
}

/// The icon of a test that ended so, or did not run, and its color.
pub fn test_icon(outcome: Option<TestOutcome>, cx: &App) -> (IconName, Hsla) {
    let colors = &cx.theme().colors;
    match outcome {
        None => (IconName::Circle, colors.muted_foreground),
        Some(TestOutcome::Passed) => (IconName::Check, colors.success),
        Some(TestOutcome::Failed) => (IconName::CircleX, colors.danger),
        Some(TestOutcome::Ignored) => (IconName::Minus, colors.muted_foreground),
    }
}
