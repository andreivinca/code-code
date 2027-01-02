//! The icons that say at a glance how a run or a test went, and the line that says how much of a
//! run passed and failed.

use agent_chat_ui::spinner::Spinner;
use code_code_chat::test_runs::TestRunState;
use code_code_core::plugin::TestOutcome;
use code_code_core::workspace::TestRunSummary;
use gpui_kit::assets::IconName;
use gpui_kit::component::{ActiveTheme as _, Icon, Sizable as _, Size, h_flex};
use gpui_kit::*;

/// The height of the line that says how much of a run passed and failed.
const PROGRESS_HEIGHT: Pixels = px(2.);

/// What says at a glance how a run stands.
pub fn mark(state: TestRunState, cx: &App) -> AnyElement {
    let colors = &cx.theme().colors;
    let (icon, color) = match state {
        TestRunState::Running => return Spinner::new().into_any_element(),
        TestRunState::Sending => (IconName::CircleArrowUp, colors.muted_foreground),
        TestRunState::Queued => (IconName::Clock, colors.muted_foreground),
        TestRunState::Passed => (IconName::Check, colors.success),
        TestRunState::Failed | TestRunState::NotStarted => (IconName::CircleX, colors.danger),
        TestRunState::Stopped | TestRunState::Interrupted => (IconName::CircleAlert, colors.warning),
    };
    Icon::new(icon).small().flex_none().text_color(color).into_any_element()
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

/// How much of `run` passed and failed, as a line under its header.
pub fn progress_line(run: &TestRunSummary, cx: &App) -> Div {
    let all = run.expected.max(run.counts.ended());
    let colors = &cx.theme().colors;
    let part = |count: usize, color: Hsla| div().h_full().w(relative(count as f32 / all.max(1) as f32)).bg(color);
    h_flex()
        .flex_none()
        .h(PROGRESS_HEIGHT)
        .w_full()
        .bg(colors.border)
        .child(part(run.counts.passed + run.counts.ignored, colors.success))
        .child(part(run.counts.failed, colors.danger))
}
