//! The Tests panel: the command that tests the project, and the tests that were found; then
//! the project's test run that goes on, else the last one, with its tests, and the other runs
//! under it. The workspace finds and runs them, where the project is; the panel asks it for
//! the tests as they end. Clicking a test opens its details in a tab.

mod controls;
mod tree;

use std::collections::HashSet;
use std::time::{Duration, Instant};

use agent_chat_model::reports::local_time_ms;
use agent_chat_ui::spinner::Spinner;
use agent_chat_ui::theme::Palette;
use code_code_chat::test_runs::{TestRunState as Standing, headline, summarized};
use code_code_core::events::TestRunId;
use code_code_core::handle::WeakWorkspaceHandle;
use code_code_core::plugin::{TestGroup, TestName, TestOutcome, TestSearchNeeds};
use code_code_core::terminal::TerminalKind;
use code_code_core::workspace::{Command, FoundSummary, Reply, TestRow, TestRunEnd, TestRunState, TestRunSummary, TestSearchStatus, TestsAgain, TestsAsked};
use gpui_kit::assets::IconName as AssetIcon;
use gpui_kit::component::button::Button;
use gpui_kit::component::input::{InputEvent, InputState};
use gpui_kit::component::{ActiveTheme as _, Icon, Sizable as _, h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use crate::ui::{buttons, tree_row};
use tree::{Branch, Row};

/// How much of the panel's height the other runs take at most.
const OTHERS_HEIGHT: f32 = 0.4;

/// How often the time a command has run is drawn again.
const TICK: Duration = Duration::from_secs(1);

/// The rows whose button shows while the mouse is over them.
const ROW_GROUP: &str = "test-row";

pub enum TestsEvent {
    /// Show the details of a test: as it ended in a run, or of one that did not run there.
    Open(Option<TestRunId>, TestName),
    Stop(TestRunId),
    Run(TestsAsked),
    /// Find the project's tests.
    Find,
    StopFinding,
    /// Show what the last command printed.
    ShowOutput,
}

pub struct TestsPanel {
    /// The workspace whose tests show.
    workspace: WeakWorkspaceHandle,
    runs: Vec<TestRunSummary>,
    /// The command known to run the project's tests, if any.
    usual_command: Option<String>,
    /// The command the user runs them with: the usual one until they change it.
    command: Entity<InputState>,
    /// What is known of the tests before they run; `None` when only running them tells.
    search: Option<TestSearchStatus>,
    /// The tests found, and when the list they are of was made.
    found: Vec<TestGroup>,
    found_at: Option<i64>,
    /// Whether the workspace was asked for them.
    asking_found: bool,
    /// Whether the panel had the tests found by itself, which it does once.
    found_unasked: bool,
    /// When the workspace was last read, from which the time a command has run goes on.
    synced_at: Instant,
    /// Draws that time again and again while it shows.
    ticking: Option<Task<()>>,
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
    /// The test opened last.
    opened: Option<TestName>,
    focus: FocusHandle,
    scroll: UniformListScrollHandle,
    _command_events: Subscription,
}

impl EventEmitter<TestsEvent> for TestsPanel {}

impl TestsPanel {
    pub fn new(workspace: WeakWorkspaceHandle, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let command = cx.new(|cx| InputState::new(window, cx).placeholder("The command that runs the tests"));
        let command_events = cx.subscribe(&command, |this, _, event: &InputEvent, cx| match event {
            InputEvent::PressEnter { .. } => this.run_all(cx),
            _ => cx.notify(),
        });
        Self {
            workspace,
            runs: Vec::new(),
            usual_command: None,
            command,
            search: None,
            found: Vec::new(),
            found_at: None,
            asking_found: false,
            found_unasked: false,
            synced_at: Instant::now(),
            ticking: None,
            chosen: None,
            shown: None,
            tests: Vec::new(),
            asking: false,
            toggled: HashSet::new(),
            rows: Vec::new(),
            opened: None,
            focus: cx.focus_handle(),
            scroll: UniformListScrollHandle::new(),
            _command_events: command_events,
        }
    }

    /// Whether there is something to show: runs, or a command for one.
    pub fn has_tests(&self) -> bool {
        self.usual_command.is_some() || !self.runs.is_empty()
    }

    /// How many tests of the run shown failed.
    pub fn failed(&self) -> usize {
        self.run_shown().map_or(0, |run| run.counts.failed)
    }

    pub fn focus(&self, window: &mut Window, cx: &mut App) {
        self.focus.focus(window, cx);
    }

    /// Follow the workspace's runs and its search for the tests, and ask it for those that
    /// ended or were found since.
    pub fn sync(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(workspace) = self.workspace.upgrade() else {
            return;
        };
        let (runs, usual, search) = {
            let workspace = workspace.read();
            (workspace.test_runs_shown(), workspace.test_commands_shown().into_iter().next(), workspace.test_search_shown())
        };
        if usual != self.usual_command {
            self.follow_usual_command(usual, window, cx);
        }
        if runs != self.runs || search != self.search {
            (self.runs, self.search) = (runs, search);
            self.synced_at = Instant::now();
            self.show_current();
            self.tick(cx);
            cx.notify();
        }
        self.ask_for_more(cx);
        self.ask_for_found(cx);
    }

    /// The project's usual command is `usual` now: so is the one typed, unless the user
    /// changed it.
    fn follow_usual_command(&mut self, usual: Option<String>, window: &mut Window, cx: &mut Context<Self>) {
        let is_usual = self.typed_command(cx).is_none();
        self.usual_command = usual;
        if is_usual {
            let command = self.usual_command.clone().unwrap_or_default();
            self.command.update(cx, |input, cx| input.set_value(command, window, cx));
        }
        cx.notify();
    }

    /// The command the user typed in place of the usual one.
    fn typed_command(&self, cx: &App) -> Option<String> {
        let typed = self.command.read(cx).value().trim().to_string();
        (!typed.is_empty() && Some(&typed) != self.usual_command.as_ref()).then_some(typed)
    }

    fn found_summary(&self) -> Option<&FoundSummary> {
        self.search.as_ref()?.found.as_ref()
    }

    /// Have the tests found when that takes nothing but a moment, once, for they show now.
    pub fn find_unasked(&mut self, cx: &mut Context<Self>) {
        let is_wanted = self.search.as_ref().is_some_and(|search| {
            search.needs == TestSearchNeeds::Nothing && search.stage.is_none() && search.failure.is_none() && search.found.is_none()
        });
        if is_wanted && !self.found_unasked {
            self.found_unasked = true;
            cx.emit(TestsEvent::Find);
        }
    }

    /// Draw the time a command has run each second, while one shows.
    fn tick(&mut self, cx: &mut Context<Self>) {
        if self.command_progress().is_none() {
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
        let found_at = self.found_summary().map(|found| found.at_ms);
        if self.asking_found || found_at == self.found_at || found_at.is_none() {
            return;
        }
        let Some(request) = self.workspace.upgrade().map(|workspace| workspace.send(Command::FoundTests)) else {
            return;
        };
        self.asking_found = true;
        cx.spawn(async move |this, cx| {
            let answer = request.await;
            let _ = this.update(cx, |this, cx| {
                this.asking_found = false;
                if let Ok(Reply::FoundTests(found)) = answer {
                    (this.found, this.found_at) = (found, found_at);
                    this.rebuild_rows();
                    cx.notify();
                    this.ask_for_found(cx);
                }
            });
        })
        .detach();
    }

    /// Show the run the user chose, while it is kept, else the one that goes on, else the last.
    fn show_current(&mut self) {
        self.chosen = self.chosen.filter(|chosen| self.runs.iter().any(|run| run.id == *chosen));
        let going_on = || self.runs.iter().find(|run| !run.state.has_ended()).or(self.runs.last()).map(|run| run.id);
        let current = self.chosen.or_else(going_on);
        if current != self.shown {
            self.shown = current;
            self.tests.clear();
        }
        self.rebuild_rows();
    }

    fn run_shown(&self) -> Option<&TestRunSummary> {
        self.runs.iter().find(|run| Some(run.id) == self.shown)
    }

    fn rebuild_rows(&mut self) {
        let running = self.run_shown().is_some_and(|run| run.state == TestRunState::Running);
        self.rows = tree::rows(&self.found, &self.tests, running, &self.toggled);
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
        self.scroll.scroll_to_item(0, ScrollStrategy::Top);
        self.ask_for_more(cx);
        cx.notify();
    }

    /// Run tests, and show that run once it is there.
    fn run(&mut self, asked: TestsAsked, cx: &mut Context<Self>) {
        self.chosen = None;
        cx.emit(TestsEvent::Run(asked));
    }

    /// Run all the tests of the command typed.
    fn run_all(&mut self, cx: &mut Context<Self>) {
        self.run(TestsAsked::Of { command: self.typed_command(cx), group: None, test: None }, cx);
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
            Row::Test(ix) => self.open(self.shown, self.tests[ix].test.clone(), cx),
            Row::Found(group, test) => self.open(None, self.found_test(group, test), cx),
        }
        cx.notify();
    }

    /// Show `test` in a tab, as it ended in `run`, or last when `None`.
    fn open(&mut self, run: Option<TestRunId>, test: TestName, cx: &mut Context<Self>) {
        self.opened = Some(test.clone());
        cx.emit(TestsEvent::Open(run, test));
    }

    /// The test `test` of the group `group` of those found.
    fn found_test(&self, group: usize, test: usize) -> TestName {
        let group = &self.found[group];
        TestName { group: group.name.clone(), name: group.tests[test].clone() }
    }

    /// The run shown: how it stands over its command, and what can be done with it.
    fn render_header(&self, run: &TestRunSummary, cx: &mut Context<Self>) -> Div {
        let muted = cx.theme().muted_foreground;
        let palette = Palette::of(cx);
        let described = summarized(run);
        let before = (run.state == TestRunState::Queued && run.before > 0).then(|| format!(" · {} before it", run.before));
        let id = run.id;
        let action = match run.state.has_ended() {
            true => buttons::icon_button("tests-again", AssetIcon::RotateCw, "Run Again", cx)
                .on_click(cx.listener(move |this, _, _, cx| this.run(TestsAsked::Again(id, TestsAgain::All), cx))),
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
                        div().id("tests-headline").test_support().truncate().text_sm().child(format!("{}{}", headline(&described), before.unwrap_or_default())),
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
            .group(ROW_GROUP)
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
            Row::Branch { branch, count: under, open, waits } => {
                let (icon, label) = match &branch {
                    Branch::Package(package) if waits => (test_mark(None, &palette), package.clone()),
                    Branch::Failed => (test_mark(Some(TestOutcome::Failed), &palette), "Failed".to_string()),
                    Branch::Running => (mark(Standing::Running, &palette), "Running".to_string()),
                    Branch::Package(package) => (test_mark(Some(TestOutcome::Passed), &palette), package.clone()),
                };
                let run = match &branch {
                    Branch::Package(package) => self.render_run_group(ix, package, cx),
                    Branch::Failed | Branch::Running => None,
                };
                base.pl(tree_row::indent(0))
                    .child(tree_row::disclosure((under > 0).then_some(open), muted))
                    .child(icon)
                    .child(name(label))
                    .when(branch == Branch::Failed, |row| row.children(self.render_failed_again(cx)))
                    .children(run)
                    .when(branch != Branch::Running && under > 0, |row| row.child(count(under.to_string())))
                    .into_any_element()
            }
            Row::Package { name: package, ended } => base
                .pl(tree_row::indent(2))
                .child(mark(Standing::Running, &palette))
                .child(name(package))
                .child(div().flex_none().text_xs().text_color(muted).child(format!("{ended} so far")))
                .into_any_element(),
            Row::Test(test) => {
                let TestRow { test, outcome } = self.tests[test].clone();
                let is_opened = self.opened.as_ref() == Some(&test);
                let TestName { group, name: test_name } = test;
                base.pl(tree_row::indent(2))
                    .when(is_opened, |row| row.bg(active))
                    .child(test_mark(Some(outcome), &palette))
                    .child(name(test_name).when(outcome == TestOutcome::Ignored, |name| name.text_color(muted)))
                    .when(outcome == TestOutcome::Failed, |row| row.child(div().flex_none().text_xs().text_color(muted).child(group)))
                    .when(outcome == TestOutcome::Ignored, |row| row.child(count("ignored".to_string())))
                    .into_any_element()
            }
            Row::Found(group, test) => {
                let test = self.found_test(group, test);
                let is_opened = self.opened.as_ref() == Some(&test);
                let run = self.found_summary().is_some_and(|found| found.runs_single_tests).then(|| self.render_row_run(ix, test.group, Some(test.name.clone()), cx));
                base.pl(tree_row::indent(2)).when(is_opened, |row| row.bg(active)).child(test_mark(None, &palette)).child(name(test.name)).children(run).into_any_element()
            }
        }
    }

    /// The button that runs the tests of `package`, when they were found and can run alone.
    fn render_run_group(&self, ix: usize, package: &str, cx: &mut Context<Self>) -> Option<Div> {
        let can_run = self.found_summary().is_some_and(|found| found.runs_groups) && self.found.iter().any(|group| group.name == package);
        can_run.then(|| self.render_row_run(ix, package.to_string(), None, cx))
    }

    /// The button of row `ix`, while the mouse is over it, that runs `group`, or `test` of it.
    fn render_row_run(&self, ix: usize, group: String, test: Option<String>, cx: &mut Context<Self>) -> Div {
        let button = buttons::ghost_button(Button::new(("run-test-row", ix)), cx).xsmall().icon(AssetIcon::Play).label("Run");
        div().flex_none().ml_auto().invisible().group_hover(ROW_GROUP, |style| style.visible()).child(button.on_click(cx.listener(move |this, _, _, cx| {
            cx.stop_propagation();
            let command = this.typed_command(cx);
            this.run(TestsAsked::Of { command, group: Some(group.clone()), test: test.clone() }, cx);
        })))
    }

    /// The button that runs the failed tests again, once the run ended, when its command can
    /// run only some of its tests.
    fn render_failed_again(&self, cx: &mut Context<Self>) -> Option<Button> {
        let run = self.run_shown().filter(|run| run.state.has_ended() && run.runs_single_tests)?;
        let id = run.id;
        let button = buttons::ghost_button(Button::new("failed-tests-again"), cx).xsmall().icon(AssetIcon::RotateCw).label("Run These Again");
        Some(button.ml_auto().on_click(cx.listener(move |this, _, _, cx| {
            cx.stop_propagation();
            this.run(TestsAsked::Again(id, TestsAgain::Failed), cx);
        })))
    }

    /// What stands in place of the tests while there are none.
    fn render_without_tests(&self, run: &TestRunSummary, cx: &mut Context<Self>) -> Div {
        if let Some(progress) = &run.starting {
            return self.render_command_progress("No test ended yet; the command may build first…", progress, cx);
        }
        let text: SharedString = match &run.state {
            TestRunState::Queued => "The tests show here once the run starts.".into(),
            TestRunState::Running => "The tests show here as they end. The command may build first.".into(),
            TestRunState::Ended(TestRunEnd::NotStarted(reason)) => reason.clone().into(),
            TestRunState::Ended(TestRunEnd::Stopped) => "It was stopped before a test ended.".into(),
            TestRunState::Ended(_) => "code-code found no tests in what this command printed.".into(),
        };
        let is_last = self.runs.last().is_some_and(|last| last.id == run.id);
        let output = (is_last && run.state.has_ended()).then(|| self.render_show_output(cx)).flatten();
        note(text, cx).children(output.map(|output| div().pt_2().child(output)))
    }

    /// What shows what the last command printed, while a tab of the terminal panel has it.
    fn render_show_output(&self, cx: &mut Context<Self>) -> Option<Button> {
        let workspace = self.workspace.upgrade()?;
        let has_output = workspace.read().terminal_tabs().iter().any(|tab| tab.kind == TerminalKind::Tests);
        let button = buttons::filled_button(Button::new("show-test-output"), cx).small().icon(AssetIcon::FlaskConical).label("Show Output");
        has_output.then(|| button.on_click(cx.listener(|_, _, _, cx| cx.emit(TestsEvent::ShowOutput))))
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

    /// The rows of the tests.
    fn render_tests(&self, cx: &mut Context<Self>) -> AnyElement {
        let entity = cx.entity();
        uniform_list("tests", self.rows.len(), move |range, _, cx| entity.update(cx, |this, cx| range.map(|ix| this.render_row(ix, cx)).collect::<Vec<_>>()))
            .track_scroll(&self.scroll)
            .flex_1()
            .min_h_0()
            .py_1()
            .text_sm()
            .into_any_element()
    }
}

/// What says at a glance how a run stands.
fn mark(state: Standing, p: &Palette) -> AnyElement {
    let (icon, color) = match state {
        Standing::Running => return Spinner::new().into_any_element(),
        Standing::Queued => (AssetIcon::Clock, p.muted_foreground),
        Standing::Passed => (AssetIcon::Check, p.success),
        Standing::Failed | Standing::NotStarted => (AssetIcon::CircleX, p.danger),
        Standing::Stopped => (AssetIcon::CircleAlert, p.warning),
    };
    Icon::new(icon).small().text_color(color).into_any_element()
}

/// What says at a glance how a test ended, or that it did not run.
pub fn test_mark(outcome: Option<TestOutcome>, p: &Palette) -> AnyElement {
    let (icon, color) = test_icon(outcome, p);
    Icon::new(icon).xsmall().flex_none().text_color(color).into_any_element()
}

/// The icon of a test that ended so, or did not run, and its color.
pub fn test_icon(outcome: Option<TestOutcome>, p: &Palette) -> (AssetIcon, Hsla) {
    match outcome {
        None => (AssetIcon::Circle, p.muted_foreground),
        Some(TestOutcome::Passed) => (AssetIcon::Check, p.success),
        Some(TestOutcome::Failed) => (AssetIcon::CircleX, p.danger),
        Some(TestOutcome::Ignored) => (AssetIcon::Minus, p.muted_foreground),
    }
}

/// A sentence in place of a list.
fn note(text: impl Into<SharedString>, cx: &App) -> Div {
    div().px_3().py_3().text_sm().text_color(cx.theme().muted_foreground).child(text.into())
}

impl Render for TestsPanel {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let panel = v_flex().size_full().track_focus(&self.focus).child(self.render_controls(cx)).children(self.render_search(cx));
        let tests = (!self.rows.is_empty()).then(|| self.render_tests(cx));
        let Some(run) = self.run_shown() else {
            let found = self.found_summary().map(|found| self.render_found(found, cx));
            let nothing = (found.is_none() && tests.is_none()).then(|| self.render_nothing_known(cx));
            return panel.children(found).children(tests).children(nothing);
        };
        let header = self.render_header(run, cx).border_t_1().border_color(cx.theme().border);
        let progress = self.render_progress(run, cx);
        // Tests that were found show from the start; what the command does meanwhile, over them.
        let without = (self.tests.is_empty()).then(|| self.render_without_tests(run, cx).flex_none());
        let filler = tests.is_none().then(|| div().flex_1());
        let others = self.render_others(cx);
        panel.child(header).child(progress).children(without).children(tests).children(filler).children(others)
    }
}
