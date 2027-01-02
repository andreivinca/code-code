//! The Tests panel: what tests the project, and a bar that opens all the tests that were found; then
//! the project's test run that goes on, else the last one, with its tests, and the other runs
//! under it. The workspace finds and runs them, where the project is; the panel asks it for
//! the tests as they end. Clicking a test opens its details in a tab.

mod commands;
mod controls;

use std::time::Duration;

use agent_chat_model::reports::local_time_ms;
use agent_chat_ui::theme::Palette;
use code_code_chat::test_runs::{ProjectTests, TestRunState as Standing, headline, summarized};
use code_code_core::Ide;
use code_code_core::events::TestRunId;
use code_code_core::handle::WeakWorkspaceHandle;
use code_code_core::plugin::{TestName, TestOutcome};
use code_code_core::runtime::Model;
use code_code_core::state::TestCommandChange;
use code_code_core::workspace::{Command, Reply, TestRow, TestRunState, TestRunSummary, TestsAgain, TestsAsked};
use code_code_view_ui::test_runs::{Branch, Row, TestList, badge, card_fill, count, free_up_label, mark, test_mark, without_tests};
use gpui_kit::assets::IconName as AssetIcon;
use gpui_kit::component::button::Button;
use gpui_kit::component::scroll::{Scrollbar, ScrollbarMode};
use gpui_kit::component::{ActiveTheme as _, Icon, Sizable as _, Size, StyledExt as _, h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use crate::ui::{buttons, tree_row};

/// How much of the panel's height the other runs take at most.
const OTHERS_HEIGHT: f32 = 0.4;

/// The height of a row of the tests, and the room over the bar of a group.
const ROW_HEIGHT: Pixels = px(28.);
const BAR_GAP: Pixels = px(3.);

/// The height of the bar that opens all the tests.
const ALL_HEIGHT: Pixels = px(32.);

/// The width of the circle around a run's mark.
const BADGE_SIZE: Pixels = px(26.);

/// How often the time a command has run is drawn again.
const TICK: Duration = Duration::from_secs(1);

/// The rows whose button shows while the mouse is over them.
const ROW_GROUP: &str = "test-row";

pub enum TestsEvent {
    /// Show the details of a test: as it ended in a run, or of one that did not run there.
    Open(Option<TestRunId>, TestName),
    Stop(TestRunId),
    Run(TestsAsked),
    /// Run the project's tests on this test machine from now on, by its name from the project's
    /// machine; on that one for `None`.
    ChooseMachine(Option<String>),
    /// Change the commands that test the project, or choose among them.
    ChangeCommands(TestCommandChange),
    /// Find the project's tests.
    Find,
    StopFinding,
    /// Show what the command of a run or of a search for the tests printed.
    ShowOutput(TestRunId),
    /// Delete the copy of the project this test machine keeps, by its name from the project's
    /// machine.
    DeleteCopy(String),
}

pub struct TestsPanel {
    /// The workspace whose tests show.
    workspace: WeakWorkspaceHandle,
    /// The engine, which knows the machines.
    ide: Model<Ide>,
    list: TestList,
    /// Whether the workspace was asked for the tests found.
    asking_found: bool,
    /// Draws the time a command has run again and again while it shows.
    ticking: Option<Task<()>>,
    /// Whether the workspace was asked for more of the tests of the run shown.
    asking: bool,
    /// The test opened last.
    opened: Option<TestName>,
    focus: FocusHandle,
    scroll: UniformListScrollHandle,
    /// Where the lists of the runs that go on and of those that ended are scrolled to.
    going_on_scroll: ScrollHandle,
    ended_scroll: ScrollHandle,
}

impl EventEmitter<TestsEvent> for TestsPanel {}

impl TestsPanel {
    pub fn new(workspace: WeakWorkspaceHandle, ide: Model<Ide>, cx: &mut Context<Self>) -> Self {
        Self {
            workspace,
            ide,
            list: TestList::default(),
            asking_found: false,
            ticking: None,
            asking: false,
            opened: None,
            focus: cx.focus_handle(),
            scroll: UniformListScrollHandle::new(),
            going_on_scroll: ScrollHandle::new(),
            ended_scroll: ScrollHandle::new(),
        }
    }

    /// Whether there is something to show: runs, or a command for one.
    pub fn has_tests(&self) -> bool {
        self.list.known().are_any()
    }

    /// How many tests of the run shown failed.
    pub fn failed(&self) -> usize {
        self.list.run_shown().map_or(0, |run| run.counts.failed)
    }

    /// What says how the run stands that waits or runs, while one does.
    pub fn under_way(&self, cx: &App) -> Option<AnyElement> {
        self.list.run_under_way().map(|run| mark(summarized(run).progress.state, cx))
    }

    pub fn focus(&self, window: &mut Window, cx: &mut App) {
        self.focus.focus(window, cx);
    }

    /// Follow the workspace's runs and its search for the tests, and ask it for those that
    /// ended or were found since.
    pub fn sync(&mut self, cx: &mut Context<Self>) {
        let Some(workspace) = self.workspace.upgrade() else {
            return;
        };
        let known = ProjectTests::of(&*workspace.read());
        if self.list.know(known) {
            self.tick(cx);
            cx.notify();
        }
        self.ask_for_more(cx);
        self.ask_for_found(cx);
    }

    /// Have the tests found when that takes nothing but a moment, once, for they show now.
    pub fn find_unasked(&mut self, cx: &mut Context<Self>) {
        if self.list.is_to_find() {
            cx.emit(TestsEvent::Find);
        }
    }

    /// Draw the time a command has run each second, while one shows.
    fn tick(&mut self, cx: &mut Context<Self>) {
        if self.list.command_progress().is_none() {
            self.ticking = None;
        } else if self.ticking.is_none() {
            self.ticking = Some(cx.spawn(async move |this, cx| {
                loop {
                    cx.background_executor().timer(TICK).await;
                    if this.update(cx, |_, cx| cx.notify()).is_err() {
                        return;
                    }
                }
            }));
        }
    }

    /// Ask the workspace for the tests it found, when they are another list than the one here.
    fn ask_for_found(&mut self, cx: &mut Context<Self>) {
        let Some(found_at) = self.list.lacks_found().filter(|_| !self.asking_found) else {
            return;
        };
        let Some(request) = self.workspace.upgrade().map(|workspace| workspace.send(Command::FoundTests)) else {
            return;
        };
        self.asking_found = true;
        cx.spawn(async move |this, cx| {
            let answer = request.await;
            let _ = this.update(cx, |this, cx| {
                this.asking_found = false;
                if let Ok(Reply::FoundTests(found)) = answer {
                    this.list.take_found(found, found_at);
                    cx.notify();
                    this.ask_for_found(cx);
                }
            });
        })
        .detach();
    }

    fn ask_for_more(&mut self, cx: &mut Context<Self>) {
        let Some((id, from)) = self.list.lacks_tests().filter(|_| !self.asking) else {
            return;
        };
        let Some(request) = self.workspace.upgrade().map(|workspace| workspace.send(Command::Tests { id, from })) else {
            return;
        };
        self.asking = true;
        cx.spawn(async move |this, cx| {
            let answer = request.await;
            let _ = this.update(cx, |this, cx| {
                this.asking = false;
                let Ok(Reply::Tests(more)) = answer else {
                    return;
                };
                let told = !more.is_empty();
                if this.list.take_tests((id, from), more) {
                    cx.notify();
                }
                if told {
                    this.ask_for_more(cx);
                }
            });
        })
        .detach();
    }

    fn choose(&mut self, id: TestRunId, cx: &mut Context<Self>) {
        self.list.choose(Some(id));
        self.scroll.scroll_to_item(0, ScrollStrategy::Top);
        self.ask_for_more(cx);
        cx.notify();
    }

    /// Find the tests, and show them all.
    fn find(&mut self, cx: &mut Context<Self>) {
        self.open_all(true, cx);
        cx.emit(TestsEvent::Find);
    }

    /// Show all the tests found, or those of the run when not `open`.
    fn open_all(&mut self, open: bool, cx: &mut Context<Self>) {
        self.list.open_all(open);
        self.scroll.scroll_to_item(0, ScrollStrategy::Top);
        cx.notify();
    }

    /// Run tests, and show that run once it is there.
    fn run(&mut self, asked: TestsAsked, cx: &mut Context<Self>) {
        self.list.choose(None);
        cx.emit(TestsEvent::Run(asked));
    }

    /// Run all the tests of the command chosen.
    fn run_all(&mut self, cx: &mut Context<Self>) {
        self.run(TestsAsked::Of { command: None, group: None, test: None }, cx);
    }

    fn click(&mut self, row: Row, cx: &mut Context<Self>) {
        match row {
            Row::Branch { branch, .. } => self.list.toggle(branch),
            Row::Package { .. } => {}
            Row::Test(ix) => self.open(self.list.run_shown().map(|run| run.id), self.list.test(ix).test.clone(), cx),
            Row::Found(group, test) => self.open(None, self.list.found_test(group, test), cx),
        }
        cx.notify();
    }

    /// Show `test` in a tab, as it ended in `run`, or last when `None`.
    fn open(&mut self, run: Option<TestRunId>, test: TestName, cx: &mut Context<Self>) {
        self.opened = Some(test.clone());
        cx.emit(TestsEvent::Open(run, test));
    }

    /// A run, the one shown or another: how it stands, over where it runs and when it ended,
    /// and what can be done with it.
    fn render_run_row(&self, run: &TestRunSummary, cx: &mut Context<Self>) -> Div {
        let palette = Palette::of(cx);
        let described = summarized(run);
        let before = (run.state == TestRunState::Queued && run.before > 0).then(|| format!(" · {} before it", run.before));
        let id = run.id;
        let action = match run.state.has_ended() {
            true => buttons::icon_button("tests-again", AssetIcon::RotateCw, "Run Again", cx)
                .on_click(cx.listener(move |this, _, _, cx| {
                    cx.stop_propagation();
                    this.run(TestsAsked::Again(id, TestsAgain::All), cx);
                })),
            false => buttons::icon_button("tests-stop", Icon::new(AssetIcon::Square).text_color(palette.danger), "Stop", cx)
                .on_click(cx.listener(move |_, _, _, cx| {
                    cx.stop_propagation();
                    cx.emit(TestsEvent::Stop(id));
                })),
        };
        let output = run.has_output.then(|| {
            buttons::icon_button("test-run-output", AssetIcon::ScrollText, "Show Output", cx).on_click(cx.listener(move |_, _, _, cx| {
                cx.stop_propagation();
                cx.emit(TestsEvent::ShowOutput(id));
            }))
        });
        let free_up = run.on.clone().filter(|_| run.leaves_copy).map(|machine| {
            let label = free_up_label(&self.place(Some(&machine)).1);
            buttons::icon_button("test-run-free-up", AssetIcon::BrushCleaning, label, cx).on_click(cx.listener(move |_, _, _, cx| {
                cx.stop_propagation();
                cx.emit(TestsEvent::DeleteCopy(machine.clone()));
            }))
        });
        h_flex()
            .flex_none()
            .px_3()
            .py_2()
            .gap_2p5()
            .child(badge(described.progress.state, BADGE_SIZE, cx))
            .child(
                v_flex()
                    .flex_1()
                    .min_w_0()
                    .child(div().truncate().text_sm().font_semibold().child(format!("{}{}", headline(&described), before.unwrap_or_default())))
                    .child(self.render_place(run, cx)),
            )
            .children(free_up)
            .children(output)
            .child(action)
    }

    /// The run over the others, on a card of the color of how it stands. While all the tests are
    /// open, it opens its own in their place.
    fn render_shown(&self, run: &TestRunSummary, cx: &mut Context<Self>) -> Div {
        let (fill, all_are_open) = (card_fill(summarized(run).progress.state, cx), self.list.all_are_open());
        let card = self.render_run_row(run, cx).id("test-run-shown").test_support().rounded_lg().bg(fill);
        let card = card.when(all_are_open, |card| card.cursor_pointer().on_click(cx.listener(|this, _, _, cx| this.open_all(false, cx))));
        div().flex_none().px_2().pt_2().pb_1().child(card)
    }

    /// The machine `run` runs on, and when it ended.
    fn render_place(&self, run: &TestRunSummary, cx: &App) -> impl IntoElement + use<> {
        let (icon, place) = self.place(run.on.as_deref());
        h_flex()
            .id(SharedString::from(format!("test-run-place-{}", run.id)))
            .role(Role::Label)
            .aria_label(place.clone())
            .test_support()
            .min_w_0()
            .gap_1()
            .text_xs()
            .text_color(cx.theme().muted_foreground)
            .child(Icon::new(icon).xsmall().flex_none())
            .child(div().min_w_0().truncate().child(place))
            .children(run.ended_at_ms.and_then(local_time_ms).map(|time| div().flex_none().child(format!("· {time}"))))
    }

    fn render_row(&self, ix: usize, cx: &mut Context<Self>) -> AnyElement {
        let (muted, hover, active) = (cx.theme().muted_foreground, cx.theme().list_hover, cx.theme().list_active);
        let row = self.list.rows()[ix].clone();
        let clicked = row.clone();
        let base = div()
            .id(("test-row", ix))
            .test_support()
            .group(ROW_GROUP)
            .h(ROW_HEIGHT)
            .w_full()
            .px_2()
            .cursor_pointer()
            .on_click(cx.listener(move |this, _, _, cx| this.click(clicked.clone(), cx)));
        let line = || h_flex().size_full().pr_2().gap_1p5().rounded_md().group_hover(ROW_GROUP, |style| style.bg(hover));
        let name = |name: String| div().flex_1().min_w_0().truncate().child(name);
        let said = |said: String| div().flex_none().text_xs().text_color(muted).child(said);
        match row {
            Row::Branch { branch, count: under, open, waits } => {
                let (icon, label) = match &branch {
                    Branch::Package(package) if waits => (test_mark(None, Size::XSmall, cx), package.clone()),
                    Branch::Failed => (test_mark(Some(TestOutcome::Failed), Size::XSmall, cx), "Failed".to_string()),
                    Branch::Running => (mark(Standing::Running, cx), "Running".to_string()),
                    Branch::Package(package) => (test_mark(Some(TestOutcome::Passed), Size::XSmall, cx), package.clone()),
                };
                let run = match &branch {
                    Branch::Package(package) => self.render_run_group(ix, package, cx),
                    Branch::Failed | Branch::Running => None,
                };
                let bar = line()
                    .pl(tree_row::indent(0))
                    .bg(cx.theme().muted)
                    .child(tree_row::disclosure((under > 0).then_some(open), muted))
                    .child(icon)
                    .child(name(label).font_medium())
                    .when(branch == Branch::Failed, |row| row.children(self.render_failed_again(cx)))
                    .children(run)
                    .when(branch != Branch::Running && under > 0, |row| row.child(count(under, cx)));
                base.pt(BAR_GAP).child(bar).into_any_element()
            }
            Row::Package { name: package, ended } => {
                let line = line().pl(tree_row::indent(2)).child(mark(Standing::Running, cx)).child(name(package)).child(said(format!("{ended} so far")));
                base.child(line).into_any_element()
            }
            Row::Test(test) => {
                let TestRow { test, outcome } = self.list.test(test).clone();
                let is_opened = self.opened.as_ref() == Some(&test);
                let TestName { group, name: test_name } = test;
                let run = self.list.runs_found_tests().then(|| self.render_row_run(ix, group.clone(), Some(test_name.clone()), cx));
                let line = line()
                    .pl(tree_row::indent(2))
                    .when(is_opened, |row| row.bg(active))
                    .child(test_mark(Some(outcome), Size::XSmall, cx))
                    .child(name(test_name).when(outcome == TestOutcome::Ignored, |name| name.text_color(muted)))
                    .when(outcome == TestOutcome::Failed, |row| row.child(said(group)))
                    .when(outcome == TestOutcome::Ignored, |row| row.child(said("ignored".to_string())))
                    .children(run);
                base.child(line).into_any_element()
            }
            Row::Found(group, test) => {
                let test = self.list.found_test(group, test);
                let is_opened = self.opened.as_ref() == Some(&test);
                let run = self.list.runs_found_tests().then(|| self.render_row_run(ix, test.group, Some(test.name.clone()), cx));
                let line = line().pl(tree_row::indent(2)).when(is_opened, |row| row.bg(active)).child(test_mark(None, Size::XSmall, cx)).child(name(test.name)).children(run);
                base.child(line).into_any_element()
            }
        }
    }

    /// The button that runs the tests of `package`, when they were found and can run alone.
    fn render_run_group(&self, ix: usize, package: &str, cx: &mut Context<Self>) -> Option<Div> {
        self.list.runs_package(package).then(|| self.render_row_run(ix, package.to_string(), None, cx))
    }

    /// The button of row `ix`, while the mouse is over it, that runs `group`, or `test` of it.
    fn render_row_run(&self, ix: usize, group: String, test: Option<String>, cx: &mut Context<Self>) -> Div {
        let button = buttons::ghost_button(Button::new(("run-test-row", ix)), cx).xsmall().icon(AssetIcon::Play).label("Run");
        div().flex_none().invisible().group_hover(ROW_GROUP, |style| style.visible()).child(button.on_click(cx.listener(move |this, _, _, cx| {
            cx.stop_propagation();
            this.run(TestsAsked::Of { command: None, group: Some(group.clone()), test: test.clone() }, cx);
        })))
    }

    /// The button that runs the failed tests again, once the run ended, when its command can
    /// run only some of its tests.
    fn render_failed_again(&self, cx: &mut Context<Self>) -> Option<Button> {
        let id = self.list.run_to_repeat_failed()?;
        let button = buttons::ghost_button(Button::new("failed-tests-again"), cx).xsmall().icon(AssetIcon::RotateCw).label("Run These Again");
        Some(button.on_click(cx.listener(move |this, _, _, cx| {
            cx.stop_propagation();
            this.run(TestsAsked::Again(id, TestsAgain::Failed), cx);
        })))
    }

    /// What stands in place of the tests while there are none.
    fn render_without_tests(&self, run: &TestRunSummary, cx: &mut Context<Self>) -> Div {
        if let Some(progress) = &run.starting {
            return self.render_command_progress("No test ended yet; the command may build first…", progress, cx);
        }
        let output = (run.has_output && run.state.has_ended()).then(|| self.render_show_output(run.id, cx));
        note(without_tests(run), cx).children(output.map(|output| div().pt_2().child(output)))
    }

    /// What shows what the command of run or search `id` printed.
    fn render_show_output(&self, id: TestRunId, cx: &mut Context<Self>) -> Button {
        let button = buttons::filled_button(Button::new("show-test-output"), cx).small().icon(AssetIcon::FlaskConical).label("Show Output");
        button.on_click(cx.listener(move |_, _, _, cx| cx.emit(TestsEvent::ShowOutput(id))))
    }

    /// The runs to choose among: those that wait or run, then those that ended, the latest first.
    fn render_others(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let (going_on, ended) = self.list.runs_to_choose();
        if ended.is_empty() && going_on.is_empty() {
            return None;
        }
        let going_on = self.render_runs("Under Way", going_on, &self.going_on_scroll, cx);
        let ended = self.render_runs("Earlier", ended, &self.ended_scroll, cx);
        Some(v_flex().id("other-test-runs").flex_none().max_h(relative(OTHERS_HEIGHT)).children(going_on).children(ended).into_any_element())
    }

    /// The list `runs`, which scrolls under its `title`; `None` without any.
    fn render_runs(&self, title: &'static str, runs: Vec<&TestRunSummary>, scroll: &ScrollHandle, cx: &mut Context<Self>) -> Option<Div> {
        if runs.is_empty() {
            return None;
        }
        let rows = runs.into_iter().map(|run| self.render_other(run, cx)).collect::<Vec<_>>();
        let list = v_flex().id(title).min_h_0().overflow_y_scroll().track_scroll(scroll).children(rows);
        let bar = Scrollbar::vertical(scroll).mode(ScrollbarMode::Always);
        let title = div().flex_none().px_3().py_1p5().border_b_1().border_color(cx.theme().border).text_xs().text_color(cx.theme().muted_foreground).child(title);
        Some(v_flex().min_h_0().child(title).child(v_flex().relative().min_h_0().child(list).child(bar)))
    }

    /// A run of a list, over a line that parts it from the next; the one shown is marked.
    fn render_other(&self, run: &TestRunSummary, cx: &mut Context<Self>) -> AnyElement {
        let (hover, active, border) = (cx.theme().list_hover, cx.theme().list_active, cx.theme().border);
        let id = run.id;
        self.render_run_row(run, cx)
            .border_b_1()
            .border_color(border)
            .when(self.list.is_shown(run) && !self.list.all_are_open(), |row| row.bg(active))
            .id(SharedString::from(format!("test-run-{id}")))
            .test_support()
            .cursor_pointer()
            .hover(|style| style.bg(hover))
            .on_click(cx.listener(move |this, _, _, cx| this.choose(id, cx)))
            .into_any_element()
    }

    /// The rows of the tests.
    fn render_tests(&self, cx: &mut Context<Self>) -> AnyElement {
        let entity = cx.entity();
        let list = uniform_list("tests", self.list.rows().len(), move |range, _, cx| entity.update(cx, |this, cx| range.map(|ix| this.render_row(ix, cx)).collect::<Vec<_>>()))
            .track_scroll(&self.scroll)
            .size_full()
            .py_1()
            .text_sm();
        let bar = Scrollbar::vertical(&self.scroll).mode(ScrollbarMode::Always);
        div().relative().flex_1().min_h_0().child(list).child(bar).into_any_element()
    }
}

/// A sentence in place of a list.
fn note(text: impl Into<SharedString>, cx: &App) -> Div {
    div().px_3().py_3().text_sm().text_color(cx.theme().muted_foreground).child(text.into())
}

impl Render for TestsPanel {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let tests = (!self.list.rows().is_empty()).then(|| self.render_tests(cx));
        let all = self.list.known().found().map(|found| self.render_all(found, cx));
        let border = cx.theme().border;
        // The first is under the header's line.
        let sections = [self.render_first_find(cx), self.render_search(cx), all];
        let sections = sections.into_iter().flatten().enumerate().map(|(ix, section)| section.flex_none().when(ix > 0, |section| section.border_t_1().border_color(border)));
        let panel = v_flex().size_full().track_focus(&self.focus).child(self.render_controls(cx)).children(sections);
        let Some(run) = self.list.run_shown() else {
            let nothing = self.list.known().found().is_none().then(|| self.render_nothing_known(cx)).flatten();
            return panel.children(tests).children(nothing);
        };
        let filler = tests.is_none().then(|| div().flex_1());
        let (shown, others) = (self.render_shown(run, cx), self.render_others(cx));
        if self.list.all_are_open() {
            return panel.children(tests).children(filler).child(shown).children(others);
        }
        let without = (!self.list.has_ended_tests()).then(|| self.render_without_tests(run, cx).flex_none());
        panel.child(shown).children(without).children(tests).children(filler).children(others)
    }
}
