//! The Tests panel: the project's test run that goes on, else the last one, with its tests;
//! the other runs under it. The workspace runs them, where the project is; the panel asks it
//! for the tests as they end. Clicking a test opens its details in a tab.

mod tree;

use std::collections::HashSet;

use agent_chat_ui::test_run::{THIS_MACHINE, headline, local_time_ms, mark};
use agent_chat_ui::theme::Palette;
use code_code_chat::test_runs::summarized;
use code_code_core::events::TestRunId;
use code_code_core::handle::WeakWorkspaceHandle;
use code_code_core::plugin::{TestName, TestOutcome};
use code_code_core::workspace::{Command, Reply, TestRow, TestRunEnd, TestRunState, TestRunSummary, TestsAgain};
use gpui_kit::assets::IconName as AssetIcon;
use gpui_kit::component::button::Button;
use gpui_kit::component::{ActiveTheme as _, Icon, Sizable as _, h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use crate::ui::{buttons, tree_row};
use tree::{Branch, Row};

/// How much of the panel's height the other runs take at most.
const OTHERS_HEIGHT: f32 = 0.4;

pub enum TestsEvent {
    /// Show the details of a test of a run.
    Open(TestRunId, TestName),
    Stop(TestRunId),
    /// Run tests: these of a run again, or the project's with its usual command.
    Run(Option<(TestRunId, TestsAgain)>),
}

pub struct TestsPanel {
    /// The workspace whose tests show.
    workspace: WeakWorkspaceHandle,
    runs: Vec<TestRunSummary>,
    /// Whether a command is known to run the project's tests.
    has_command: bool,
    /// The run the user chose to see; `None` for the one that goes on, or the last.
    chosen: Option<TestRunId>,
    /// The run shown, and its tests as far as the workspace told of them.
    shown: Option<TestRunId>,
    tests: Vec<TestRow>,
    /// Whether the workspace was asked for more of them.
    asking: bool,
    /// The branches the user opened or closed.
    toggled: HashSet<Branch>,
    rows: Vec<Row>,
    /// The test opened last, by its index among those of the run.
    opened: Option<usize>,
    focus: FocusHandle,
    scroll: UniformListScrollHandle,
}

impl EventEmitter<TestsEvent> for TestsPanel {}

impl TestsPanel {
    pub fn new(workspace: WeakWorkspaceHandle, cx: &mut Context<Self>) -> Self {
        Self {
            workspace,
            runs: Vec::new(),
            has_command: false,
            chosen: None,
            shown: None,
            tests: Vec::new(),
            asking: false,
            toggled: HashSet::new(),
            rows: Vec::new(),
            opened: None,
            focus: cx.focus_handle(),
            scroll: UniformListScrollHandle::new(),
        }
    }

    /// Whether there is something to show: runs, or a command for one.
    pub fn has_tests(&self) -> bool {
        self.has_command || !self.runs.is_empty()
    }

    /// How many tests of the run shown failed.
    pub fn failed(&self) -> usize {
        self.run_shown().map_or(0, |run| run.counts.failed)
    }

    pub fn focus(&self, window: &mut Window, cx: &mut App) {
        self.focus.focus(window, cx);
    }

    /// Follow the workspace's runs, and ask it for the tests that ended since.
    pub fn sync(&mut self, cx: &mut Context<Self>) {
        let Some(workspace) = self.workspace.upgrade() else {
            return;
        };
        let (runs, has_command) = {
            let workspace = workspace.read();
            (workspace.test_runs_shown(), !workspace.test_commands_shown().is_empty())
        };
        if runs != self.runs || has_command != self.has_command {
            (self.runs, self.has_command) = (runs, has_command);
            self.show_current();
            cx.notify();
        }
        self.ask_for_more(cx);
    }

    /// Show the run the user chose, while it is kept, else the one that goes on, else the last.
    fn show_current(&mut self) {
        self.chosen = self.chosen.filter(|chosen| self.runs.iter().any(|run| run.id == *chosen));
        let going_on = || self.runs.iter().find(|run| !run.state.has_ended()).or(self.runs.last()).map(|run| run.id);
        let current = self.chosen.or_else(going_on);
        if current != self.shown {
            self.shown = current;
            self.tests.clear();
            self.toggled.clear();
            self.opened = None;
            self.scroll.scroll_to_item(0, ScrollStrategy::Top);
        }
        self.rebuild_rows();
    }

    fn run_shown(&self) -> Option<&TestRunSummary> {
        self.runs.iter().find(|run| Some(run.id) == self.shown)
    }

    fn rebuild_rows(&mut self) {
        let running = self.run_shown().is_some_and(|run| run.state == TestRunState::Running);
        self.rows = tree::rows(&self.tests, running, &self.toggled);
    }

    fn ask_for_more(&mut self, cx: &mut Context<Self>) {
        let Some((id, ended)) = self.run_shown().map(|run| (run.id, run.counts.ended())) else {
            return;
        };
        let from = self.tests.len();
        if self.asking || ended <= from {
            return;
        }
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
                if this.shown == Some(id) {
                    this.tests.extend(more);
                    this.rebuild_rows();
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
        self.chosen = Some(id);
        self.show_current();
        self.ask_for_more(cx);
        cx.notify();
    }

    /// Run tests, and show that run once it is there.
    fn run(&mut self, again: Option<(TestRunId, TestsAgain)>, cx: &mut Context<Self>) {
        self.chosen = None;
        cx.emit(TestsEvent::Run(again));
    }

    fn click(&mut self, row: Row, cx: &mut Context<Self>) {
        match row {
            Row::Branch { branch, .. } => {
                if !self.toggled.remove(&branch) {
                    self.toggled.insert(branch);
                }
                self.rebuild_rows();
            }
            Row::Package { .. } => {}
            Row::Test(ix) => {
                self.opened = Some(ix);
                if let Some(id) = self.shown {
                    cx.emit(TestsEvent::Open(id, self.tests[ix].test.clone()));
                }
            }
        }
        cx.notify();
    }

    /// The run shown: how it stands over its command, and what can be done with it.
    fn render_header(&self, run: &TestRunSummary, cx: &mut Context<Self>) -> Div {
        let muted = cx.theme().muted_foreground;
        let palette = Palette::of(cx);
        let described = summarized(run);
        let before = (run.state == TestRunState::Queued && run.before > 0).then(|| format!(" · {} before it", run.before));
        let place = self.workspace.upgrade().and_then(|workspace| workspace.location()).unwrap_or_else(|| THIS_MACHINE.to_string());
        let id = run.id;
        let action = match run.state.has_ended() {
            true => buttons::icon_button("tests-again", AssetIcon::RotateCw, "Run Again", cx)
                .on_click(cx.listener(move |this, _, _, cx| this.run(Some((id, TestsAgain::All)), cx))),
            false => buttons::icon_button("tests-stop", Icon::new(AssetIcon::Square).text_color(palette.danger), "Stop", cx)
                .on_click(cx.listener(move |_, _, _, cx| cx.emit(TestsEvent::Stop(id)))),
        };
        h_flex()
            .flex_none()
            .px_3()
            .py_2()
            .gap_2()
            .child(mark(described.progress.state, &palette))
            .child(
                v_flex()
                    .flex_1()
                    .min_w_0()
                    .child(
                        h_flex()
                            .gap_2()
                            .text_sm()
                            .child(div().id("tests-headline").test_support().flex_none().child(format!("{}{}", headline(&described), before.unwrap_or_default())))
                            .child(div().min_w_0().truncate().text_xs().text_color(muted).child(place)),
                    )
                    .child(div().truncate().font_family(cx.theme().mono_font_family.clone()).text_xs().text_color(muted).child(run.command.clone())),
            )
            .child(action)
    }

    /// How much of the run passed and failed, as a line under its header.
    fn render_progress(&self, run: &TestRunSummary, cx: &App) -> Div {
        let all = run.expected.max(run.counts.ended());
        let palette = Palette::of(cx);
        let part = |count: usize, color: Hsla| div().h_full().w(relative(count as f32 / all.max(1) as f32)).bg(color);
        h_flex()
            .flex_none()
            .h(px(2.))
            .w_full()
            .bg(cx.theme().border)
            .child(part(run.counts.passed + run.counts.ignored, palette.success))
            .child(part(run.counts.failed, palette.danger))
    }

    fn render_row(&self, ix: usize, cx: &mut Context<Self>) -> AnyElement {
        let (muted, hover, active) = (cx.theme().muted_foreground, cx.theme().list_hover, cx.theme().list_active);
        let palette = Palette::of(cx);
        let row = self.rows[ix].clone();
        let clicked = row.clone();
        let base = h_flex()
            .id(("test-row", ix))
            .test_support()
            .h(tree_row::ROW_HEIGHT)
            .w_full()
            .pr_3()
            .gap_1p5()
            .cursor_pointer()
            .hover(|style| style.bg(hover))
            .on_click(cx.listener(move |this, _, _, cx| this.click(clicked.clone(), cx)));
        let name = |name: String| div().min_w_0().truncate().child(name);
        let count = |count: String| div().flex_none().ml_auto().text_xs().text_color(muted).child(count);
        match row {
            Row::Branch { branch, count: under, open } => {
                let (icon, label) = match &branch {
                    Branch::Failed => (outcome_mark(TestOutcome::Failed, &palette), "Failed".to_string()),
                    Branch::Running => (mark(loft_protocol::TestRunState::Running, &palette), "Running".to_string()),
                    Branch::Package(package) => (outcome_mark(TestOutcome::Passed, &palette), package.clone()),
                };
                base.pl(tree_row::indent(0))
                    .child(tree_row::disclosure(Some(open), muted))
                    .child(icon)
                    .child(name(label))
                    .when(branch == Branch::Failed, |row| row.children(self.render_failed_again(cx)))
                    .when(branch != Branch::Running, |row| row.child(count(under.to_string())))
                    .into_any_element()
            }
            Row::Package { name: package, ended } => base
                .pl(tree_row::indent(2))
                .child(mark(loft_protocol::TestRunState::Running, &palette))
                .child(name(package))
                .child(div().flex_none().text_xs().text_color(muted).child(format!("{ended} so far")))
                .into_any_element(),
            Row::Test(test) => {
                let TestRow { test: TestName { group, name: test_name }, outcome } = self.tests[test].clone();
                base.pl(tree_row::indent(2))
                    .when(self.opened == Some(test), |row| row.bg(active))
                    .child(outcome_mark(outcome, &palette))
                    .child(name(test_name).when(outcome == TestOutcome::Ignored, |name| name.text_color(muted)))
                    .when(outcome == TestOutcome::Failed, |row| row.child(div().flex_none().text_xs().text_color(muted).child(group)))
                    .when(outcome == TestOutcome::Ignored, |row| row.child(count("ignored".to_string())))
                    .into_any_element()
            }
        }
    }

    /// The button that runs the failed tests again, once the run ended, when its command can
    /// run only some of its tests.
    fn render_failed_again(&self, cx: &mut Context<Self>) -> Option<Button> {
        let run = self.run_shown().filter(|run| run.state.has_ended() && run.runs_single_tests)?;
        let id = run.id;
        let button = buttons::ghost_button(Button::new("failed-tests-again"), cx).xsmall().icon(AssetIcon::RotateCw).label("Run These Again");
        Some(button.ml_auto().on_click(cx.listener(move |this, _, _, cx| {
            cx.stop_propagation();
            this.run(Some((id, TestsAgain::Failed)), cx);
        })))
    }

    /// What stands in place of the tests while there are none.
    fn render_without_tests(&self, run: &TestRunSummary, cx: &App) -> Div {
        let text: SharedString = match &run.state {
            TestRunState::Queued => "The tests show here once the run starts.".into(),
            TestRunState::Running => "The tests show here as they end. The command may build first.".into(),
            TestRunState::Ended(TestRunEnd::NotStarted(reason)) => reason.clone().into(),
            TestRunState::Ended(TestRunEnd::Stopped) => "It was stopped before a test ended.".into(),
            TestRunState::Ended(_) => "code-code found no tests in what this command printed. The Tests tab below shows what the last run printed.".into(),
        };
        note(text, cx)
    }

    /// The runs besides the one shown: those that wait or run, then those that ended, the
    /// latest first.
    fn render_others(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let (ended, going_on): (Vec<_>, Vec<_>) = self.runs.iter().filter(|run| Some(run.id) != self.shown).partition(|run| run.state.has_ended());
        if ended.is_empty() && going_on.is_empty() {
            return None;
        }
        let muted = cx.theme().muted_foreground;
        let title = |title: &'static str| div().flex_none().px_3().py_1().text_xs().text_color(muted).child(title);
        let mut list = v_flex().id("other-test-runs").flex_none().max_h(relative(OTHERS_HEIGHT)).overflow_y_scroll().border_t_1().border_color(cx.theme().border).py_1();
        if !going_on.is_empty() {
            list = list.child(title("Under Way")).children(going_on.into_iter().map(|run| self.render_other(run, cx)));
        }
        if !ended.is_empty() {
            list = list.child(title("Earlier")).children(ended.into_iter().rev().map(|run| self.render_other(run, cx)));
        }
        Some(list.into_any_element())
    }

    fn render_other(&self, run: &TestRunSummary, cx: &mut Context<Self>) -> AnyElement {
        let (muted, hover) = (cx.theme().muted_foreground, cx.theme().list_hover);
        let described = summarized(run);
        let id = run.id;
        h_flex()
            .id(SharedString::from(format!("test-run-{id}")))
            .test_support()
            .flex_none()
            .h(tree_row::ROW_HEIGHT)
            .px_3()
            .gap_1p5()
            .text_sm()
            .cursor_pointer()
            .hover(|style| style.bg(hover))
            .child(mark(described.progress.state, &Palette::of(cx)))
            .child(div().flex_none().child(headline(&described)))
            .child(div().flex_1().min_w_0().truncate().text_xs().text_color(muted).child(run.command.clone()))
            .children(run.ended_at_ms.and_then(local_time_ms).map(|time| div().flex_none().text_xs().text_color(muted).child(time)))
            .on_click(cx.listener(move |this, _, _, cx| this.choose(id, cx)))
            .into_any_element()
    }

    /// The panel before the first run.
    fn render_no_runs(&self, cx: &mut Context<Self>) -> Div {
        let button = buttons::filled_button(Button::new("run-tests"), cx).icon(AssetIcon::FlaskConical).label("Run Tests");
        v_flex().child(note("No tests ran yet.", cx)).child(h_flex().px_3().child(button.on_click(cx.listener(|this, _, _, cx| this.run(None, cx)))))
    }
}

/// What says at a glance how a test ended.
pub fn outcome_mark(outcome: TestOutcome, p: &Palette) -> AnyElement {
    let (icon, color) = outcome_icon(outcome, p);
    Icon::new(icon).xsmall().flex_none().text_color(color).into_any_element()
}

/// The icon of a test that ended so, and its color.
pub fn outcome_icon(outcome: TestOutcome, p: &Palette) -> (AssetIcon, Hsla) {
    match outcome {
        TestOutcome::Passed => (AssetIcon::Check, p.success),
        TestOutcome::Failed => (AssetIcon::CircleX, p.danger),
        TestOutcome::Ignored => (AssetIcon::Minus, p.muted_foreground),
    }
}

/// A sentence in place of a list.
fn note(text: impl Into<SharedString>, cx: &App) -> Div {
    div().px_3().py_3().text_sm().text_color(cx.theme().muted_foreground).child(text.into())
}

impl Render for TestsPanel {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let panel = v_flex().size_full().track_focus(&self.focus);
        let Some(run) = self.run_shown() else {
            return panel.child(self.render_no_runs(cx));
        };
        let header = self.render_header(run, cx);
        let progress = self.render_progress(run, cx);
        let others = self.render_others(cx);
        let tests = match self.rows.is_empty() {
            true => self.render_without_tests(run, cx).flex_1().into_any_element(),
            false => {
                let entity = cx.entity();
                uniform_list("tests", self.rows.len(), move |range, _, cx| {
                    entity.update(cx, |this, cx| range.map(|ix| this.render_row(ix, cx)).collect::<Vec<_>>())
                })
                .track_scroll(&self.scroll)
                .flex_1()
                .min_h_0()
                .py_1()
                .text_sm()
                .into_any_element()
            }
        };
        panel.child(header).child(progress).child(tests).children(others)
    }
}
