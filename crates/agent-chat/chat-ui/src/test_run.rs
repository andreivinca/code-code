//! The card of a test run in the thread that is for them: how it stands, what it runs, and
//! its report once it ended.

pub use agent_chat_model::reports::local_time_ms;
pub use agent_chat_model::test_runs::{THIS_MACHINE, headline};
use agent_chat_model::test_runs::{full_name, place};
use gpui_kit::assets::IconName;
use gpui_kit::component::{Icon, Sizable as _, h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{AnyElement, Div, Hsla, IntoElement, ParentElement as _, SharedString, Styled as _, div, px};
use loft_protocol::{FailedTest, TestRun, TestRunState};

use crate::spinner::Spinner;
use crate::theme::Palette;

pub(crate) fn render(run: &TestRun, p: &Palette) -> AnyElement {
    v_flex()
        .gap_2()
        .px_3()
        .py_2()
        .rounded(px(10.))
        .border_1()
        .border_color(p.border)
        .bg(p.elevated)
        .text_sm()
        .child(
            h_flex()
                .gap_2()
                .child(mark(run.progress.state, p))
                .child(div().flex_1().min_w_0().child(headline(run)))
                .child(div().flex_none().text_xs().text_color(p.muted_foreground).child(place(&run.progress).to_string())),
        )
        .child(printed(&run.command, p.muted_foreground, p))
        .children(run.failures.iter().map(|test| failure(test, p)))
        .when_some(run.reason.as_deref(), |card, reason| card.child(printed(reason, p.foreground, p)))
        .into_any_element()
}

/// What says at a glance how the run stands.
pub fn mark(state: TestRunState, p: &Palette) -> AnyElement {
    let (icon, color) = match state {
        TestRunState::Running => return Spinner::new().into_any_element(),
        TestRunState::Queued => (IconName::Clock, p.muted_foreground),
        TestRunState::Passed => (IconName::Check, p.success),
        TestRunState::Failed | TestRunState::NotStarted => (IconName::CircleX, p.danger),
        TestRunState::Stopped | TestRunState::Interrupted => (IconName::CircleAlert, p.warning),
    };
    Icon::new(icon).small().text_color(color).into_any_element()
}

/// A test that failed, over what it printed.
fn failure(test: &FailedTest, p: &Palette) -> Div {
    v_flex()
        .gap_1()
        .child(div().text_color(p.danger).child(full_name(test)))
        .when(!test.details.is_empty(), |failure| failure.child(printed(&test.details, p.foreground, p)))
}

/// Text as a program prints it.
fn printed(text: &str, color: Hsla, p: &Palette) -> Div {
    div().font_family(p.mono.clone()).text_size(p.mono_size).text_color(color).child(SharedString::from(text.to_string()))
}
