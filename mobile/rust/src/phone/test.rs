//! A test, on the whole screen, as the desktop's tab of it: how it ended, where it failed, and
//! what it printed; of one that did not run, what runs it.

use anyhow::Result;
use code_code_chat::test_runs::running;
use code_code_core::events::TestRunId;
use code_code_core::paths;
use code_code_core::plugin::{TestName, TestPlace};
use code_code_core::workspace::{TestReport, TestsAgain, TestsAsked};
use code_code_remote_client::Session;
use code_code_view_ui::test_runs::{about_test, test_mark, without_details};
use gpui_kit::assets::IconName;
use gpui_kit::component::{Size, StyledExt as _, h_flex, v_flex};
use gpui_kit::{AnyElement, Context, Entity, EventEmitter, InteractiveElement as _, IntoElement, ParentElement as _, Render, StatefulInteractiveElement as _, Styled as _, Task, TestSupportExt as _, Window, div};

use super::{Ask, PhoneScreen, ui};
use crate::machine::Machine;
use crate::phone::colors::Palette;
use crate::tools::{Target, test_runs};

pub(super) struct TestScreen {
    machine: Entity<Machine>,
    target: Target,
    /// The run whose ending of the test shows; `None` for the last it ran in.
    run: Option<TestRunId>,
    test: TestName,
    report: Option<TestReport>,
    /// The connection the report was read through, which Run goes through.
    seen: Option<Session>,
    error: Option<String>,
    reading: Option<Task<()>>,
    running: Option<Task<()>>,
}

impl EventEmitter<Ask> for TestScreen {}

impl PhoneScreen for TestScreen {
    fn set_visible(&mut self, visible: bool, cx: &mut Context<Self>) {
        self.reading = visible.then(|| self.read(cx));
    }
}

impl TestScreen {
    pub(super) fn new(machine: Entity<Machine>, target: Target, run: Option<TestRunId>, test: TestName) -> Self {
        Self { machine, target, run, test, report: None, seen: None, error: None, reading: None, running: None }
    }

    fn read(&self, cx: &mut Context<Self>) -> Task<()> {
        let (target, run, test) = (self.target.clone(), self.run, self.test.clone());
        let reading = self.machine.read(cx).with_session(move |session| async move { Ok((test_runs::report(session.clone(), target, run, test).await?, session)) });
        cx.spawn(async move |this, cx| {
            let read: Result<(TestReport, Session)> = reading.await;
            let _ = this.update(cx, |this, cx| {
                match read {
                    Ok((report, session)) => (this.report, this.seen, this.error) = (Some(report), Some(session), None),
                    Err(error) => this.error = Some(format!("{error:#}")),
                }
                cx.notify();
            });
        })
    }

    /// Run only this test, again with the command of its run when it ran; then the list of the
    /// tests, which shows how that goes.
    fn run(&mut self, cx: &mut Context<Self>) {
        let (Some(seen), Some(report), None) = (self.seen.clone(), &self.report, &self.running) else {
            return;
        };
        let TestName { group, name } = report.test.clone();
        let asked = match &report.ending {
            Some(ending) => TestsAsked::Again(ending.run, TestsAgain::Named(name)),
            None => TestsAsked::Of { command: None, group: Some(group), test: Some(name) },
        };
        let target = self.target.clone();
        let running = self.machine.read(cx).change(&seen, move |session| test_runs::change(session, target, running(asked)));
        self.running = Some(cx.spawn(async move |this, cx| {
            let ran = running.await;
            let _ = this.update(cx, |this, cx| {
                this.running = None;
                match ran {
                    Ok(()) => cx.emit(Ask::Back),
                    Err(error) => this.error = Some(format!("{error:#}")),
                }
                cx.notify();
            });
        }));
        cx.notify();
    }

    /// Where the test failed, which a tap opens.
    fn place(&self, place: &TestPlace, p: &Palette, cx: &mut Context<Self>) -> AnyElement {
        let path = place.path.to_string_lossy().into_owned();
        let shown = paths::spelled_below(&path, &self.target.dir()).unwrap_or(&path).to_string();
        let ask = Ask::Navigate { machine: self.machine.read(cx).id().to_owned(), target: self.target.clone(), path, line: place.line, column: 1 };
        h_flex()
            .id("test-place")
            .test_support()
            .min_h(p.touch)
            .text_color(p.info)
            .child(div().min_w_0().truncate().child(format!("{shown}:{}", place.line)))
            .on_click(cx.listener(move |_, _, _, cx| cx.emit(ask.clone())))
            .into_any_element()
    }

    /// What `report` tells of the test.
    fn details(&self, report: &TestReport, p: &Palette, cx: &mut Context<Self>) -> AnyElement {
        let ending = report.ending.as_ref();
        let outcome = ending.map(|ending| ending.outcome);
        let place = ending.and_then(|ending| ending.place.as_ref()).map(|place| self.place(place, p, cx));
        let printed = match ending.map(|ending| &ending.details).filter(|details| !details.is_empty()) {
            None => ui::detail(without_details(outcome), p.muted_foreground).into_any_element(),
            Some(details) => ui::code(details.clone(), p).into_any_element(),
        };
        let said = v_flex().flex_1().min_w_0().child(div().font_semibold().child(report.test.name.clone())).child(ui::detail(about_test(report), p.muted_foreground)).children(place);
        v_flex().id("test-details").test_support().gap_4().child(h_flex().items_start().gap_3().child(div().pt_1().child(test_mark(outcome, Size::Small, cx))).child(said)).child(printed).into_any_element()
    }
}

impl Render for TestScreen {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = Palette::of(cx);
        let run = self.report.as_ref().filter(|report| report.runs_alone).map(|report| {
            let (icon, label) = match report.ending {
                Some(_) => (IconName::RotateCw, "Run Again"),
                None => (IconName::Play, "Run"),
            };
            let button = ui::header_button("run-test", icon, label, &p).disabled(self.running.is_some());
            button.on_click(cx.listener(|this, _, _, cx| this.run(cx))).into_any_element()
        });
        let error = self.error.clone().map(|error| ui::note(error, p.danger, &p).id("test-error").test_support());
        let loading = (self.report.is_none() && self.error.is_none()).then(|| ui::note("Loading…", p.muted_foreground, &p));
        let details = self.report.as_ref().map(|report| self.details(report, &p, cx));
        ui::screen("test", ui::header(Some(ui::back(cx)), "Test", run, &p), ui::page().children(error).children(loading).children(details))
    }
}
