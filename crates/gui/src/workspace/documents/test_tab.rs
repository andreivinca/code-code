//! The tab with the details of a test: how it ended, where it failed, and what it printed.

use agent_chat_ui::theme::Palette;
use code_code_core::paths;
use code_code_core::plugin::{TestOutcome, TestPlace};
use code_code_core::workspace::{Command, TestReport, TestsAgain};
use gpui_kit::assets::IconName;
use gpui_kit::component::button::Button;
use gpui_kit::component::{ActiveTheme as _, h_flex, v_flex};
use gpui_kit::*;

use crate::panels::tests::outcome_mark;
use crate::theme;
use crate::ui::buttons;
use crate::workspace::WorkspaceView;

impl WorkspaceView {
    /// The details of the test `report` tells of.
    pub(in crate::workspace) fn render_test(&self, report: &TestReport, cx: &mut Context<Self>) -> AnyElement {
        let muted = cx.theme().muted_foreground;
        let (said, without_details) = match report.outcome {
            TestOutcome::Passed => ("passed", "What a test that passes prints is not shown by the command."),
            TestOutcome::Failed => ("failed", "The command did not say what it printed."),
            TestOutcome::Ignored => ("ignored", "The run left it out."),
        };
        let about = match report.test.group.is_empty() {
            true => said.to_string(),
            false => format!("{} · {said}", report.test.group),
        };
        let printed = match report.details.is_empty() {
            true => div().text_sm().text_color(muted).child(without_details),
            false => div().font_family(cx.theme().mono_font_family.clone()).text_size(theme::MONO_FONT_SIZE).child(report.details.clone()),
        };
        v_flex()
            .id("test-details")
            .test_support()
            .size_full()
            .overflow_y_scroll()
            .p_4()
            .gap_4()
            .child(
                h_flex()
                    .gap_3()
                    .child(outcome_mark(report.outcome, &Palette::of(cx)))
                    .child(
                        v_flex()
                            .flex_1()
                            .min_w_0()
                            .child(div().truncate().child(report.test.name.clone()))
                            .child(
                                h_flex()
                                    .gap_2()
                                    .text_sm()
                                    .text_color(muted)
                                    .child(div().flex_none().child(about))
                                    .children(report.place.clone().map(|place| self.render_place(place, cx))),
                            ),
                    )
                    .children(report.runs_alone.then(|| self.render_test_again(report, cx))),
            )
            .child(printed)
            .into_any_element()
    }

    /// Where the test failed, which a click opens.
    fn render_place(&self, place: TestPlace, cx: &mut Context<Self>) -> AnyElement {
        let base = self.model.read().project_info().map(|project| project.dir.clone());
        let shown = base.and_then(|base| paths::relative_to(&place.path, &base)).unwrap_or_else(|| place.path.clone());
        div()
            .id("test-place")
            .test_support()
            .min_w_0()
            .truncate()
            .cursor_pointer()
            .text_color(Palette::of(cx).info)
            .hover(|style| style.underline())
            .child(format!("{}:{}", shown.display(), place.line))
            .on_click(cx.listener(move |this, _, window, cx| {
                this.show_file(Command::OpenAt { path: place.path.clone(), line: place.line, column: 1 }, window, cx);
            }))
            .into_any_element()
    }

    fn render_test_again(&self, report: &TestReport, cx: &mut Context<Self>) -> Button {
        let (run, name) = (report.run, report.test.name.clone());
        buttons::filled_button(Button::new("test-again"), cx)
            .icon(IconName::RotateCw)
            .label("Run Again")
            .on_click(cx.listener(move |this, _, window, cx| this.run_tests(Some((run, TestsAgain::Named(name.clone()))), window, cx)))
    }
}
