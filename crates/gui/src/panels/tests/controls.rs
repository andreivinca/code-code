//! The top of the Tests panel: where the tests run and with which command, what runs them and
//! finds them, and how the search for them stands.

use std::time::Duration;

use agent_chat_model::items::human_duration;
use agent_chat_model::reports::local_time_ms;
use agent_chat_ui::theme::Palette;
use code_code_chat::test_runs::TestRunState as Standing;
use code_code_core::plugin::TestSearchNeeds;
use code_code_core::workspace::{CommandProgress, FoundSummary, TestRunState, TestSearchStage, TestSearchStatus};
use gpui_kit::assets::IconName as AssetIcon;
use gpui_kit::component::button::Button;
use gpui_kit::component::input::Input;
use gpui_kit::component::{ActiveTheme as _, Icon, Sizable as _, h_flex, v_flex};
use gpui_kit::*;

use super::{TestsEvent, TestsPanel, mark, note};
use crate::ui::buttons;

/// What the machine the tests run on is called when it is the one of the window.
const THIS_MACHINE: &str = "This machine";

impl TestsPanel {
    /// Where the tests run, with which command, and the buttons that run them and find them.
    pub(super) fn render_controls(&self, cx: &mut Context<Self>) -> Div {
        let place = self.workspace.upgrade().and_then(|workspace| workspace.location()).unwrap_or_else(|| THIS_MACHINE.to_string());
        let mono = cx.theme().mono_font_family.clone();
        v_flex()
            .flex_none()
            .px_3()
            .py_2()
            .gap_2()
            .child(
                h_flex()
                    .gap_1p5()
                    .text_sm()
                    .child(Icon::new(AssetIcon::Monitor).small().flex_none().text_color(cx.theme().muted_foreground))
                    .child(div().min_w_0().truncate().child(place)),
            )
            .child(div().font_family(mono).child(Input::new(&self.command).small()))
            .child(h_flex().gap_2().child(self.render_run(cx)).children(self.render_find(cx)))
    }

    /// The button that runs all the tests of the command.
    fn render_run(&self, cx: &mut Context<Self>) -> Button {
        let count = self.found_summary().map(|found| found.tests).filter(|count| *count > 0 && self.typed_command(cx).is_none());
        let label = match count {
            Some(1) => "Run 1 Test".to_string(),
            Some(count) => format!("Run {count} Tests"),
            None => "Run Tests".to_string(),
        };
        buttons::accent_button(Button::new("run-tests"), cx).icon(AssetIcon::FlaskConical).label(label).on_click(cx.listener(|this, _, _, cx| this.run_all(cx)))
    }

    /// The button that finds the tests, finds them again, or stops that.
    fn render_find(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let search = self.search.as_ref()?;
        if search.stage.is_some() {
            let stop = buttons::filled_button(Button::new("stop-finding-tests"), cx).icon(Icon::new(AssetIcon::Square).text_color(Palette::of(cx).danger)).label("Stop");
            return Some(stop.on_click(cx.listener(|_, _, _, cx| cx.emit(TestsEvent::StopFinding))).into_any_element());
        }
        let label = match search.needs {
            TestSearchNeeds::Nothing => "Find Tests",
            TestSearchNeeds::Build => "Build and Find Tests",
            TestSearchNeeds::Install => "Install and Find Tests",
        };
        let find = cx.listener(|_, _: &ClickEvent, _, cx| cx.emit(TestsEvent::Find));
        Some(match &search.found {
            Some(found) => {
                let found_at = local_time_ms(found.at_ms).map(|time| format!("{label} Again, Found at {time}"));
                let button = buttons::icon_button("find-tests", AssetIcon::RotateCw, found_at.unwrap_or_else(|| label.to_string()), cx);
                div().ml_auto().child(button.on_click(find)).into_any_element()
            }
            None => buttons::filled_button(Button::new("find-tests"), cx).icon(AssetIcon::Search).label(label).on_click(find).into_any_element(),
        })
    }

    /// How the search for the tests stands while it goes on, or why it did not find them all.
    pub(super) fn render_search(&self, cx: &mut Context<Self>) -> Option<Div> {
        let search = self.search.as_ref()?;
        let border = cx.theme().border;
        let told = match (&search.stage, &search.failure) {
            (Some(TestSearchStage::Waiting(before)), _) => {
                let waits = format!("Waiting for its turn · {before} before it");
                h_flex().px_3().py_2().gap_2().text_sm().child(mark(Standing::Queued, &Palette::of(cx))).child(waits)
            }
            (Some(TestSearchStage::Searching(progress)), _) => {
                let doing = match search.needs {
                    TestSearchNeeds::Nothing => "Finding the tests…",
                    TestSearchNeeds::Build => "Building to find the tests…",
                    TestSearchNeeds::Install => "Installing to find the tests…",
                };
                self.render_command_progress(doing, progress, cx)
            }
            (None, Some(failure)) => self.render_failure(search, failure, cx),
            (None, None) => return None,
        };
        Some(told.flex_none().border_t_1().border_color(border))
    }

    /// That the last search did not find all the tests, with what shows why.
    fn render_failure(&self, search: &TestSearchStatus, failure: &str, cx: &mut Context<Self>) -> Div {
        let title = match search.found {
            Some(_) => "Not all tests were found",
            None => "The tests were not found",
        };
        let reason = failure.lines().next().unwrap_or_default().to_string();
        h_flex()
            .px_3()
            .py_2()
            .gap_2()
            .text_sm()
            .child(mark(Standing::Stopped, &Palette::of(cx)))
            .child(
                v_flex()
                    .id("find-tests-failure")
                    .test_support()
                    .flex_1()
                    .min_w_0()
                    .child(div().truncate().child(title))
                    .child(div().truncate().text_xs().text_color(cx.theme().muted_foreground).child(reason)),
            )
            .children(self.render_show_output(cx))
    }

    /// What a command does before it tells of a test: `doing`, for how long, over its last line.
    pub(super) fn render_command_progress(&self, doing: &str, progress: &CommandProgress, cx: &App) -> Div {
        let ran = Duration::from_millis(progress.ran_ms) + self.synced_at.elapsed();
        v_flex()
            .px_3()
            .py_2()
            .gap_1()
            .child(
                h_flex()
                    .gap_2()
                    .text_sm()
                    .child(mark(Standing::Running, &Palette::of(cx)))
                    .child(format!("{doing} {}", human_duration(ran.as_secs() as i64 * 1000))),
            )
            .child(
                div().truncate().font_family(cx.theme().mono_font_family.clone()).text_xs().text_color(cx.theme().muted_foreground).child(progress.last_line.trim().to_string()),
            )
    }

    /// What heads the tests found while no run shows.
    pub(super) fn render_found(&self, found: &FoundSummary, cx: &App) -> AnyElement {
        let counted = match (found.tests, found.groups) {
            (0, 0) => "No tests were found".to_string(),
            (0, 1) => "1 test file, whose tests show as they run".to_string(),
            (0, files) => format!("{files} test files, whose tests show as they run"),
            (1, _) => "1 test".to_string(),
            (tests, _) => format!("{tests} tests"),
        };
        let time = local_time_ms(found.at_ms).map(|time| format!(" · found at {time}"));
        div()
            .id("tests-found")
            .test_support()
            .flex_none()
            .px_3()
            .py_1p5()
            .border_t_1()
            .border_color(cx.theme().border)
            .text_xs()
            .text_color(cx.theme().muted_foreground)
            .child(format!("{counted}{}", time.unwrap_or_default()))
            .into_any_element()
    }

    /// What stands in place of the tests before any is known.
    pub(super) fn render_nothing_known(&self, cx: &App) -> Div {
        let text = match self.search.as_ref().map(|search| (search.needs, search.stage.is_some() || search.failure.is_some())) {
            Some((_, true)) => return div(),
            Some((TestSearchNeeds::Nothing, _)) => "The tests are not known yet.",
            Some((TestSearchNeeds::Build, _)) => "The tests are not known yet. Finding them builds the project, without running any.",
            Some((TestSearchNeeds::Install, _)) => "The tests are not known yet. Finding them installs the project's dependencies first, without running any.",
            None => "The tests show here as they run.",
        };
        note(text, cx)
    }

    /// How far the command is that tells of no test yet: the run shown, or the search.
    pub(super) fn command_progress(&self) -> Option<&CommandProgress> {
        let searching = self.search.as_ref().and_then(|search| match &search.stage {
            Some(TestSearchStage::Searching(progress)) => Some(progress),
            _ => None,
        });
        searching.or_else(|| self.run_shown().filter(|run| run.state == TestRunState::Running)?.starting.as_ref())
    }
}
