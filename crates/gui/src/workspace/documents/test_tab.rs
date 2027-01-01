//! The tab with the details of a test: how it ended, where it failed, and what it printed; of
//! one that did not run, what runs it.

use agent_chat_ui::theme::Palette;
use code_code_core::paths;
use code_code_core::plugin::{TestName, TestOutcome, TestPlace};
use code_code_core::workspace::{Command, TestReport, TestsAgain, TestsAsked};
use gpui_kit::assets::IconName;
use gpui_kit::component::button::Button;
use gpui_kit::component::{ActiveTheme as _, h_flex, v_flex};
use gpui_kit::*;

use crate::panels::tests::test_mark;
use crate::theme;
use crate::ui::buttons;
use crate::workspace::WorkspaceView;

impl WorkspaceView {
    /// The details of the test `report` tells of.
    pub(in crate::workspace) fn render_test(&self, report: &TestReport, cx: &mut Context<Self>) -> AnyElement {
        let muted = cx.theme().muted_foreground;
        let ending = report.ending.as_ref();
        let (said, without_details) = match ending.map(|ending| ending.outcome) {
            None => ("not run yet", "How it ends shows here once it runs."),
            Some(TestOutcome::Passed) => ("passed", "What a test that passes prints is not shown by the command."),
            Some(TestOutcome::Failed) => ("failed", "The command did not say what it printed."),
            Some(TestOutcome::Ignored) => ("ignored", "The run left it out."),
        };
        let about = match report.test.group.is_empty() {
            true => said.to_string(),
            false => format!("{} · {said}", report.test.group),
        };
        let printed = match ending.map(|ending| &ending.details).filter(|details| !details.is_empty()) {
            None => div().text_sm().text_color(muted).child(without_details),
            Some(details) => div().font_family(cx.theme().mono_font_family.clone()).text_size(theme::MONO_FONT_SIZE).child(details.clone()),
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
                    .child(test_mark(ending.map(|ending| ending.outcome), &Palette::of(cx)))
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
                                    .children(ending.and_then(|ending| ending.place.clone()).map(|place| self.render_place(place, cx))),
                            ),
                    )
                    .children(report.runs_alone.then(|| self.render_run_test(report, cx))),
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

    /// The button that runs only this test, again with the command of its run when it ran.
    fn render_run_test(&self, report: &TestReport, cx: &mut Context<Self>) -> Button {
        let TestName { group, name } = report.test.clone();
        let (icon, label, asked) = match &report.ending {
            Some(ending) => (IconName::RotateCw, "Run Again", TestsAsked::Again(ending.run, TestsAgain::Named(name))),
            None => (IconName::Play, "Run", TestsAsked::Of { command: None, group: Some(group), test: Some(name) }),
        };
        buttons::filled_button(Button::new("run-test"), cx).icon(icon).label(label).on_click(cx.listener(move |this, _, window, cx| this.run_tests(asked.clone(), window, cx)))
    }
}
