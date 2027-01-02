//! The project's tests, on its Run page, laid out as the desktop's Tests panel: where they run
//! and what runs them; then the run that goes on, else the last one, with its tests, and the
//! other runs under it. Read again every second or two while the page is shown. A test opens on
//! a screen of its own, and so does what a command printed.

mod commands;

use std::time::Duration;

use agent_chat_model::items::human_duration;
use agent_chat_model::reports::local_time_ms;
use anyhow::Result;
use code_code_chat::test_runs::{TestRunState as Standing, TestsPage, ToolCall, changing_commands, choosing_machine, deleting_copy, headline, running, summarized};
use code_code_core::events::TestRunId;
use code_code_core::plugin::{TestName, TestOutcome};
use code_code_core::state::TestCommandChange;
use code_code_core::workspace::{CommandProgress, FoundSummary, TestRow, TestRunState, TestRunSummary, TestSearchStage, TestSearchStatus, TestsAgain, TestsAsked};
use code_code_remote_client::Session;
use code_code_touch_kit::{ContextSheetExt as _, SheetHeader, open_menu, pressable};
use code_code_view_ui::buttons::{BUTTON_RADIUS, icon_button};
use code_code_view_ui::test_runs::{ALL_TESTS, Branch, Row, TestList, badge, card_fill, count, counted, find_label, finding, free_up_label, mark, nothing_known, place, place_to_choose, run_label, search_failed, test_mark, without_tests};
use gpui_kit::assets::IconName;
use gpui_kit::component::button::{Button, ButtonCustomVariant, ButtonVariants as _};
use gpui_kit::component::menu::PopupMenuItem;
use gpui_kit::component::scroll::{Scrollbar, ScrollbarMode};
use gpui_kit::component::{Disableable as _, Icon, Sizable as _, Size, StyledExt as _, h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    AnyElement, App, Context, Div, Entity, EventEmitter, InteractiveElement as _, IntoElement, ParentElement as _, Pixels, Render, ScrollHandle, ScrollStrategy, SharedString, StatefulInteractiveElement as _, Styled as _, Task,
    TestSupportExt as _, UniformListScrollHandle, Window, div, px, relative, uniform_list,
};

use crate::machine::Machine;
use crate::phone::colors::Palette;
use crate::phone::{Ask, ui};
use crate::tools::{Target, test_runs};

/// How often the page reads the tests again, and while a run or a search goes on.
const POLL: Duration = Duration::from_secs(2);
const BUSY_POLL: Duration = Duration::from_secs(1);

/// How much of the page's height the other runs take at most.
const OTHERS_HEIGHT: f32 = 0.3;

/// How much of the accent is under the run shown, in the list of them.
const SHOWN_OPACITY: f32 = 0.14;

/// The width of the circle around a run's mark.
const BADGE_SIZE: Pixels = px(36.);

/// How tall the buttons are that run the tests and choose their command.
const RUN_HEIGHT: Pixels = px(36.);

/// How round the card of the run shown is.
const CARD_RADIUS: Pixels = px(12.);

/// How round the bar of a group of tests is, and the room over it.
const BAR_RADIUS: Pixels = px(8.);
const BAR_GAP: Pixels = px(4.);

/// The project's tests.
pub(super) struct TestsView {
    machine: Entity<Machine>,
    target: Target,
    list: TestList,
    /// The test machines the tests can run on, by their names from the project's machine, and
    /// what people call them.
    machines: Vec<(String, String)>,
    /// The connection the tests were last read through, which what changes them goes through.
    seen: Option<Session>,
    /// Why the tests couldn't be read the last time.
    read_error: Option<String>,
    /// Why what was last asked of them failed.
    action_error: Option<String>,
    /// Reads the tests, at once and again and again after, while the page is shown.
    polling: Option<Task<()>>,
    /// What was asked of them and is on its way.
    changing: Option<Task<()>>,
    scroll: UniformListScrollHandle,
    /// Where the lists of the runs that go on and of those that ended are scrolled to.
    going_on_scroll: ScrollHandle,
    ended_scroll: ScrollHandle,
}

#[derive(Clone)]
enum Action {
    Call(ToolCall),
    Stop(TestRunId),
    Find,
    StopFinding,
}

impl EventEmitter<Ask> for TestsView {}

impl TestsView {
    pub(super) fn new(machine: Entity<Machine>, target: Target) -> Self {
        Self {
            machine,
            target,
            list: TestList::default(),
            machines: Vec::new(),
            seen: None,
            read_error: None,
            action_error: None,
            polling: None,
            changing: None,
            scroll: UniformListScrollHandle::new(),
            going_on_scroll: ScrollHandle::new(),
            ended_scroll: ScrollHandle::new(),
        }
    }

    /// Whether the project has tests to show, or a command for them, as far as it is known.
    pub(super) fn are_any(&self) -> bool {
        self.list.known().are_any()
    }

    /// What says how the run stands that waits or runs, while one does.
    pub(super) fn under_way(&self, cx: &App) -> Option<AnyElement> {
        self.list.run_under_way().map(|run| mark(summarized(run).progress.state, cx))
    }

    /// The user sees the Run page, or no longer: read the tests while they do.
    pub(super) fn set_shown(&mut self, shown: bool, cx: &mut Context<Self>) {
        match shown {
            true if self.polling.is_none() => self.poll(cx),
            true => {}
            false => self.polling = None,
        }
    }

    /// Read the tests now, and again and again after.
    fn poll(&mut self, cx: &mut Context<Self>) {
        self.polling = Some(cx.spawn(async move |this, cx| {
            loop {
                let Ok(reading) = this.update(cx, |tests, cx| tests.read(cx)) else {
                    return;
                };
                reading.await;
                let Ok(wait) = this.read_with(cx, |tests, _| tests.time_to_next_read()) else {
                    return;
                };
                cx.background_executor().timer(wait).await;
            }
        }));
    }

    fn time_to_next_read(&self) -> Duration {
        let known = self.list.known();
        let is_busy = known.runs.iter().any(|run| !run.state.has_ended()) || known.search.as_ref().is_some_and(|search| search.stage.is_some());
        match is_busy {
            true => BUSY_POLL,
            false => POLL,
        }
    }

    /// Read what is known of the tests, then those the page lacks.
    fn read(&self, cx: &mut Context<Self>) -> Task<()> {
        let target = self.target.clone();
        let reading = self.machine.read(cx).with_session(move |session| async move { Ok((test_runs::page(session.clone(), target).await?, session)) });
        cx.spawn(async move |this, cx| {
            let read = reading.await;
            let Ok((tests, found)) = this.update(cx, |this, cx| {
                this.take_page(read, cx);
                (this.read_tests(cx), this.read_found(cx))
            }) else {
                return;
            };
            tests.await;
            found.await;
        })
    }

    fn take_page(&mut self, read: Result<(TestsPage, Session)>, cx: &mut Context<Self>) {
        match read {
            Ok((page, session)) => {
                let is_first = self.seen.replace(session).is_none();
                let is_new = self.list.know(page.tests) || page.machines != self.machines || self.read_error.is_some();
                self.machines = page.machines;
                self.read_error = None;
                if is_first || is_new {
                    cx.notify();
                }
            }
            Err(error) => {
                self.read_error = Some(format!("{error:#}"));
                cx.notify();
            }
        }
    }

    /// Read the tests of the run shown that the page lacks.
    fn read_tests(&self, cx: &mut Context<Self>) -> Task<()> {
        let Some(lacked) = self.list.lacks_tests() else {
            return Task::ready(());
        };
        let target = self.target.clone();
        let reading = self.machine.read(cx).with_session(move |session| test_runs::ended(session, target, lacked.0, lacked.1));
        cx.spawn(async move |this, cx| {
            if let Ok(more) = reading.await {
                let _ = this.update(cx, |this, cx| {
                    if this.list.take_tests(lacked, more) {
                        cx.notify();
                    }
                });
            }
        })
    }

    /// Read the tests found, when they are another list than the one here.
    fn read_found(&self, cx: &mut Context<Self>) -> Task<()> {
        let Some(found_at) = self.list.lacks_found() else {
            return Task::ready(());
        };
        let target = self.target.clone();
        let reading = self.machine.read(cx).with_session(move |session| test_runs::found(session, target));
        cx.spawn(async move |this, cx| {
            if let Ok(found) = reading.await {
                let _ = this.update(cx, |this, cx| {
                    this.list.take_found(found, found_at);
                    cx.notify();
                });
            }
        })
    }

    /// Have the tests found when that takes nothing but a moment, once, for they show now.
    pub(super) fn find_unasked(&mut self, cx: &mut Context<Self>) {
        if self.seen.is_some() && self.changing.is_none() && self.list.is_to_find() {
            self.change(Action::Find, cx);
        }
    }

    /// Do `action` through the connection the tests were read through; then read them again,
    /// which says how it went even when the answer was lost.
    fn change(&mut self, action: Action, cx: &mut Context<Self>) {
        let (Some(seen), None) = (self.seen.clone(), &self.changing) else {
            return;
        };
        let target = self.target.clone();
        let changing = self.machine.read(cx).change(&seen, move |session| async move {
            match action {
                Action::Call(call) => test_runs::change(session, target, call).await,
                Action::Stop(id) => test_runs::stop(session, target, id).await,
                Action::Find => test_runs::find(session, target).await,
                Action::StopFinding => test_runs::stop_finding(session, target).await,
            }
        });
        self.action_error = None;
        self.changing = Some(cx.spawn(async move |this, cx| {
            let changed = changing.await;
            let _ = this.update(cx, |this, cx| {
                this.changing = None;
                this.action_error = changed.err().map(|error| format!("{error:#}"));
                if this.polling.is_some() {
                    this.poll(cx);
                }
                cx.notify();
            });
        }));
        cx.notify();
    }

    /// Find the tests, and show them all.
    fn find(&mut self, cx: &mut Context<Self>) {
        self.open_all(true, cx);
        self.change(Action::Find, cx);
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
        self.change(Action::Call(running(asked)), cx);
    }

    fn change_commands(&mut self, change: TestCommandChange, cx: &mut Context<Self>) {
        self.change(Action::Call(changing_commands(change)), cx);
    }

    fn choose(&mut self, id: TestRunId, cx: &mut Context<Self>) {
        self.list.choose(Some(id));
        self.scroll.scroll_to_item(0, ScrollStrategy::Top);
        self.read_tests(cx).detach();
        cx.notify();
    }

    /// Show `test` on its screen: as it ended in `run`, or last when `None`.
    fn open(&self, run: Option<TestRunId>, test: TestName, cx: &mut Context<Self>) {
        cx.emit(Ask::Test { machine: self.machine.read(cx).id().to_owned(), target: self.target.clone(), run, test });
    }

    /// Show what the `command` of run or search `id` printed.
    fn show_output(&self, id: TestRunId, command: String, cx: &mut Context<Self>) {
        cx.emit(Ask::TestOutput { machine: self.machine.read(cx).id().to_owned(), target: self.target.clone(), id, command });
    }

    /// Where the tests run, then what runs them, in one row as the desktop's.
    fn controls(&self, p: &Palette, cx: &mut Context<Self>) -> Div {
        h_flex()
            .flex_none()
            .pl_1()
            .pr(p.gutter)
            .pb_2()
            .gap_1()
            .border_b_1()
            .border_color(p.border)
            .child(h_flex().flex_1().min_w_0().child(self.chosen_machine(p, cx)))
            .child(self.run_buttons(p, cx))
    }

    /// The machine the tests run on, by its name alone, for the row has little room; it offers
    /// the others they can.
    fn chosen_machine(&self, p: &Palette, cx: &mut Context<Self>) -> AnyElement {
        let (icon, name) = self.place(self.list.known().machine.as_deref(), cx);
        let machine = h_flex()
            .max_w_full()
            .h(p.touch)
            .px_3()
            .gap_2()
            .rounded(BUTTON_RADIUS)
            .child(Icon::new(icon).with_size(px(18.)).flex_none())
            .child(div().min_w_0().truncate().child(name))
            .child(Icon::new(IconName::ChevronDown).with_size(px(16.)).flex_none().text_color(p.muted_foreground));
        pressable("tests-machine", machine, p.touch, p.foreground, cx.listener(|this, _, window, cx| this.offer_machines(window, cx)))
    }

    /// What `machine`, a test machine by its name from the project's (the project's own for
    /// `None`), is called, and its icon.
    fn place(&self, machine: Option<&str>, cx: &App) -> (IconName, String) {
        place(machine, Some(self.machine.read(cx).name()), &self.machines)
    }

    /// What `machine`, a test machine by its name from the project's (the project's own for
    /// `None`), is called where the user chooses one, and its icon.
    fn place_to_choose(&self, machine: Option<&str>, cx: &App) -> (IconName, String) {
        place_to_choose(machine, Some(self.machine.read(cx).name()), &self.machines)
    }

    fn offer_machines(&self, window: &mut Window, cx: &mut Context<Self>) {
        let chosen = self.list.known().machine.clone();
        let machines = std::iter::once(None).chain(self.machines.iter().map(|(name, _)| Some(name.clone())));
        let mut items: Vec<PopupMenuItem> = machines
            .map(|machine| {
                let (icon, label) = self.place_to_choose(machine.as_deref(), cx);
                let item = PopupMenuItem::new(label).icon(Icon::new(icon)).checked(machine == chosen);
                item.on_click(cx.listener(move |this, _, _, cx| this.change(Action::Call(choosing_machine(machine.as_deref())), cx)))
            })
            .collect();
        if self.machines.is_empty() {
            items.extend([PopupMenuItem::separator(), PopupMenuItem::new("No test machine is connected").disabled(true)]);
        }
        open_menu(SheetHeader::new("Where the Tests Run", IconName::FlaskConical), items, |_| {}, window, cx);
    }

    /// The button that runs all the tests of the command chosen, joined to the one that offers
    /// the commands.
    fn run_buttons(&self, p: &Palette, cx: &mut Context<Self>) -> Div {
        let style = ButtonCustomVariant::new(cx).color(p.accent).foreground(p.foreground).hover(p.accent.opacity(0.3)).active(p.accent.opacity(0.4));
        let button = |id: &'static str, icon: IconName| Button::new(id).custom(style).h(RUN_HEIGHT).rounded(BUTTON_RADIUS).icon(icon);
        let run = button("run-tests", IconName::FlaskConical).px_3().rounded_r(px(0.)).label(run_label(self.list.known())).disabled(self.changing.is_some());
        let run = run.on_click(cx.listener(|this, _, _, cx| this.run(TestsAsked::Of { command: None, group: None, test: None }, cx)));
        let commands = button("tests-commands", IconName::ChevronDown).px_0().w(RUN_HEIGHT).rounded_l(px(0.)).tooltip("Choose the Command");
        let commands = commands.on_click(cx.listener(|_, _, window, cx| commands::open(cx.entity(), window, cx)));
        h_flex().flex_none().gap_px().child(run).child(commands)
    }

    /// What finds the tests again, or stops that.
    fn find_again(&self, search: &TestSearchStatus, p: &Palette, cx: &mut Context<Self>) -> AnyElement {
        if search.stage.is_some() {
            let stop = tool_button("stop-finding-tests", Icon::new(IconName::Square).text_color(p.danger), "Stop", p, cx);
            return stop.on_click(cx.listener(|this, _, _, cx| this.change(Action::StopFinding, cx))).into_any_element();
        }
        let find = tool_button("find-tests", Icon::new(IconName::RotateCw), find_label(search.needs), p, cx);
        find.disabled(self.changing.is_some()).on_click(cx.listener(|this, _, _, cx| this.find(cx))).into_any_element()
    }

    /// The button that finds the tests, or stops that, until they were found.
    fn first_find(&self, p: &Palette, cx: &mut Context<Self>) -> Option<Div> {
        let search = self.list.known().search.as_ref().filter(|search| search.found.is_none())?;
        let (id, icon, label, action) = match search.stage.is_some() {
            true => ("stop-finding-tests", Icon::new(IconName::Square).text_color(p.danger), "Stop", Action::StopFinding),
            false => ("find-tests", Icon::new(IconName::Search), find_label(search.needs), Action::Find),
        };
        let button = ui::action(id, label, false, p).icon(icon).disabled(self.changing.is_some()).on_click(cx.listener(move |this, _, _, cx| match &action {
            Action::Find => this.find(cx),
            action => this.change(action.clone(), cx),
        }));
        Some(h_flex().px(p.gutter).py_2().child(button))
    }

    /// How the search for the tests stands while it goes on, or why it did not find them all.
    fn search(&self, p: &Palette, cx: &mut Context<Self>) -> Option<Div> {
        let search = self.list.known().search.as_ref()?;
        match (&search.stage, &search.failure) {
            (Some(TestSearchStage::Waiting(before)), _) => {
                let waits = format!("Waiting for its turn · {before} before it");
                Some(h_flex().px(p.gutter).py_2().gap_2().child(mark(Standing::Queued, cx)).child(waits))
            }
            (Some(TestSearchStage::Searching(progress)), _) => Some(self.command_progress(finding(search.needs), progress, p, cx)),
            (None, Some(failure)) => {
                let reason = ui::detail(failure.lines().next().unwrap_or_default().to_string(), p.muted_foreground).truncate();
                let output = search.output.map(|id| {
                    let show = tool_button("find-tests-output", Icon::new(IconName::ScrollText), "Show Output", p, cx);
                    show.on_click(cx.listener(move |this, _, _, cx| this.show_output(id, String::new(), cx)))
                });
                let said = v_flex().id("find-tests-failure").test_support().flex_1().min_w_0().child(div().truncate().child(search_failed(search))).child(reason);
                Some(h_flex().px(p.gutter).py_2().gap_2().child(mark(Standing::Stopped, cx)).child(said).children(output))
            }
            (None, None) => None,
        }
    }

    /// What a command does before it tells of a test: `doing`, for how long, over its last line.
    fn command_progress(&self, doing: &str, progress: &CommandProgress, p: &Palette, cx: &App) -> Div {
        let ran = human_duration(self.list.ran(progress).as_secs() as i64 * 1000);
        v_flex()
            .px(p.gutter)
            .py_2()
            .gap_1()
            .child(h_flex().gap_2().child(mark(Standing::Running, cx)).child(div().flex_1().min_w_0().child(format!("{doing} {ran}"))))
            .child(ui::detail(progress.last_line.trim().to_string(), p.muted_foreground).truncate().font_family(p.mono.clone()))
    }

    /// A run, the one shown or another: how it stands, over where it runs and when it ended,
    /// and what can be done with it.
    fn run_row(&self, run: &TestRunSummary, p: &Palette, cx: &mut Context<Self>) -> Div {
        let described = summarized(run);
        let before = (run.state == TestRunState::Queued && run.before > 0).then(|| format!(" · {} before it", run.before));
        let (id, command) = (run.id, run.command.clone());
        let action = match run.state.has_ended() {
            true => tool_button("tests-again", Icon::new(IconName::RotateCw), "Run Again", p, cx).on_click(cx.listener(move |this, _, _, cx| {
                cx.stop_propagation();
                this.run(TestsAsked::Again(id, TestsAgain::All), cx);
            })),
            false => tool_button("tests-stop", Icon::new(IconName::Square).text_color(p.danger), "Stop", p, cx).on_click(cx.listener(move |this, _, _, cx| {
                cx.stop_propagation();
                this.change(Action::Stop(id), cx);
            })),
        };
        let output = run.has_output.then(|| {
            let show = tool_button("test-run-output", Icon::new(IconName::ScrollText), "Show Output", p, cx);
            show.on_click(cx.listener(move |this, _, _, cx| {
                cx.stop_propagation();
                this.show_output(id, command.clone(), cx);
            }))
        });
        let (icon, place) = self.place(run.on.as_deref(), cx);
        let free_up = run.on.clone().filter(|_| run.leaves_copy).map(|machine| {
            let free_up = tool_button("test-run-free-up", Icon::new(IconName::BrushCleaning), free_up_label(&place), p, cx).disabled(self.changing.is_some());
            free_up.on_click(cx.listener(move |this, _, _, cx| {
                cx.stop_propagation();
                this.change(Action::Call(deleting_copy(&machine)), cx);
            }))
        });
        let place = h_flex().gap_1().min_w_0().child(Icon::new(icon).xsmall().flex_none().text_color(p.muted_foreground)).child(ui::detail(place, p.muted_foreground).min_w_0().truncate());
        let ended = run.ended_at_ms.and_then(local_time_ms).map(|time| ui::detail(format!("· {time}"), p.muted_foreground).flex_none());
        h_flex()
            .flex_none()
            .px(p.gutter)
            .py_2()
            .gap_3()
            .child(badge(described.progress.state, BADGE_SIZE, cx))
            .child(
                v_flex()
                    .flex_1()
                    .min_w_0()
                    .child(div().truncate().font_semibold().child(format!("{}{}", headline(&described), before.unwrap_or_default())))
                    .child(place.children(ended)),
            )
            .child(h_flex().flex_none().children(free_up).children(output).child(action.disabled(self.changing.is_some())))
    }

    /// The bar over the tests, which opens all those `found` in place of those of the run, or
    /// closes them; what finds them again is at its end.
    fn all(&self, found: &FoundSummary, p: &Palette, cx: &mut Context<Self>) -> Div {
        let open = self.list.all_are_open();
        let find = self.list.known().search.as_ref().map(|search| self.find_again(search, p, cx));
        let opens = h_flex()
            .h(p.touch)
            .pl(p.gutter)
            .gap_2()
            .child(ui::disclosure(Some(open), p))
            .child(div().flex_none().font_medium().child(ALL_TESTS))
            .child(ui::detail(counted(found), p.muted_foreground).flex_1().min_w_0().truncate().text_right());
        let opens = pressable("all-tests", opens, p.touch, p.foreground, cx.listener(move |this, _, _, cx| this.open_all(!open, cx)));
        h_flex().flex_none().pr_1().gap_1().border_b_1().border_color(p.border).child(div().flex_1().min_w_0().child(opens)).children(find)
    }

    /// The run over the others, on a card of the color of how it stands. While all the tests are
    /// open, it opens its own in their place.
    fn shown(&self, run: &TestRunSummary, p: &Palette, cx: &mut Context<Self>) -> Div {
        let (fill, all_are_open) = (card_fill(summarized(run).progress.state, cx), self.list.all_are_open());
        let card = self.run_row(run, p, cx).id("test-run-shown").test_support().pl_3().pr_1().rounded(CARD_RADIUS).bg(fill);
        let card = card.when(all_are_open, |card| card.on_click(cx.listener(|this, _, _, cx| this.open_all(false, cx))));
        div().flex_none().px(p.gutter).py_2().child(card)
    }

    fn row(&self, ix: usize, p: &Palette, cx: &mut Context<Self>) -> AnyElement {
        let row = self.list.rows()[ix].clone();
        let name = |name: String| div().flex_1().min_w_0().truncate().child(name);
        let said = |said: String| ui::detail(said, p.muted_foreground).flex_none();
        let base = |depth: usize| ui::tree_row(("test-row", ix), depth, p).test_support().w_full();
        match row {
            Row::Branch { branch, count: under, open, waits } => {
                let (icon, label) = match &branch {
                    Branch::Package(package) if waits => (test_mark(None, Size::Small, cx), package.clone()),
                    Branch::Failed => (test_mark(Some(TestOutcome::Failed), Size::Small, cx), "Failed".to_string()),
                    Branch::Running => (mark(Standing::Running, cx), "Running".to_string()),
                    Branch::Package(package) => (test_mark(Some(TestOutcome::Passed), Size::Small, cx), package.clone()),
                };
                let again = self.list.run_to_repeat_failed().filter(|_| branch == Branch::Failed).map(|id| {
                    let again = Button::new("failed-tests-again").ghost().small().icon(IconName::RotateCw).label("Run These Again");
                    again.on_click(cx.listener(move |this, _, _, cx| {
                        cx.stop_propagation();
                        this.run(TestsAsked::Again(id, TestsAgain::Failed), cx);
                    }))
                });
                let package = match &branch {
                    Branch::Package(package) if self.list.runs_package(package) => Some(package.clone()),
                    _ => None,
                };
                let is_counted = branch != Branch::Running && under > 0 && again.is_none();
                let bar = h_flex()
                    .size_full()
                    .px_3()
                    .gap_2()
                    .rounded(BAR_RADIUS)
                    .bg(p.elevated)
                    .child(ui::disclosure((under > 0).then_some(open), p))
                    .child(icon)
                    .child(name(label).font_medium())
                    .children(again)
                    .when(is_counted, |row| row.child(count(under, cx)));
                base(0)
                    .h(p.touch)
                    .pt(BAR_GAP)
                    .child(bar)
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.list.toggle(branch.clone());
                        cx.notify();
                    }))
                    .when_some(package, |row, package| row.context_sheet(self.run_menu(package, None, cx)))
                    .into_any_element()
            }
            Row::Package { name: package, ended } => base(1).child(mark(Standing::Running, cx)).child(name(package)).child(said(format!("{ended} so far"))).into_any_element(),
            Row::Test(test) => {
                let TestRow { test, outcome } = self.list.test(test).clone();
                let run = self.list.run_shown().map(|run| run.id);
                let TestName { group, name: test_name } = test.clone();
                let alone = self.list.runs_found_tests().then(|| test.clone());
                base(1)
                    .child(test_mark(Some(outcome), Size::Small, cx))
                    .child(name(test_name).when(outcome == TestOutcome::Ignored, |name| name.text_color(p.muted_foreground)))
                    .when(outcome == TestOutcome::Failed, |row| row.child(said(group)))
                    .when(outcome == TestOutcome::Ignored, |row| row.child(said("ignored".to_string())))
                    .on_click(cx.listener(move |this, _, _, cx| this.open(run, test.clone(), cx)))
                    .when_some(alone, |row, test| row.context_sheet(self.run_menu(test.group, Some(test.name), cx)))
                    .into_any_element()
            }
            Row::Found(group, test) => {
                let test = self.list.found_test(group, test);
                let alone = self.list.runs_found_tests().then(|| test.clone());
                base(1)
                    .child(test_mark(None, Size::Small, cx))
                    .child(name(test.name.clone()))
                    .on_click(cx.listener(move |this, _, _, cx| this.open(None, test.clone(), cx)))
                    .when_some(alone, |row, test| row.context_sheet(self.run_menu(test.group, Some(test.name), cx)))
                    .into_any_element()
            }
        }
    }

    /// The menu a long press opens on a row: Run, of `group`, or of `test` of it.
    fn run_menu(&self, group: String, test: Option<String>, cx: &mut Context<Self>) -> impl Fn(&mut Window, &mut App) + 'static {
        let view = cx.weak_entity();
        move |window, cx| {
            let (view, asked) = (view.clone(), TestsAsked::Of { command: None, group: Some(group.clone()), test: test.clone() });
            let header = SheetHeader::new("Tests", IconName::FlaskConical).subtitle(None, test.clone().unwrap_or_else(|| group.clone()));
            let run = PopupMenuItem::new("Run").icon(IconName::Play).on_click(move |_, _, cx| {
                let _ = view.update(cx, |this, cx| this.run(asked.clone(), cx));
            });
            open_menu(header, vec![run], |_| {}, window, cx);
        }
    }

    /// What stands in place of the tests of `run` while there are none.
    fn without_tests(&self, run: &TestRunSummary, p: &Palette, cx: &App) -> Div {
        match &run.starting {
            Some(progress) => self.command_progress("No test ended yet; the command may build first…", progress, p, cx),
            None => ui::note(without_tests(run), p.muted_foreground, p),
        }
    }

    /// The runs to choose among: those that wait or run, then those that ended, the latest first.
    fn others(&self, p: &Palette, cx: &mut Context<Self>) -> Option<AnyElement> {
        let (going_on, ended) = self.list.runs_to_choose();
        if ended.is_empty() && going_on.is_empty() {
            return None;
        }
        let going_on = self.runs("Under Way", going_on, &self.going_on_scroll, p, cx);
        let ended = self.runs("Earlier", ended, &self.ended_scroll, p, cx);
        Some(v_flex().id("other-test-runs").test_support().flex_none().max_h(relative(OTHERS_HEIGHT)).children(going_on).children(ended).into_any_element())
    }

    /// The list `runs`, which scrolls under its `title`; `None` without any.
    fn runs(&self, title: &'static str, runs: Vec<&TestRunSummary>, scroll: &ScrollHandle, p: &Palette, cx: &mut Context<Self>) -> Option<Div> {
        if runs.is_empty() {
            return None;
        }
        let rows = runs.into_iter().map(|run| self.other(run, p, cx)).collect::<Vec<_>>();
        let list = v_flex().id(title).min_h_0().overflow_y_scroll().track_scroll(scroll).children(rows);
        let bar = Scrollbar::vertical(scroll).mode(ScrollbarMode::Always);
        let title = ui::detail(title, p.muted_foreground).flex_none().px(p.gutter).py_1p5().border_b_1().border_color(p.border);
        Some(v_flex().min_h_0().child(title).child(v_flex().relative().min_h_0().child(list).child(bar)))
    }

    /// A run of a list, over a line that parts it from the next; the one shown is marked.
    fn other(&self, run: &TestRunSummary, p: &Palette, cx: &mut Context<Self>) -> AnyElement {
        let id = run.id;
        let row = self.run_row(run, p, cx).border_b_1().border_color(p.border).when(self.list.is_shown(run) && !self.list.all_are_open(), |row| row.bg(p.accent.opacity(SHOWN_OPACITY)));
        pressable(SharedString::from(format!("test-run-{id}")), row, p.touch, p.foreground, cx.listener(move |this, _, _, cx| this.choose(id, cx)))
    }

    /// The rows of the tests.
    fn rows(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let count = self.list.rows().len();
        let entity = cx.entity();
        let rows = move |range: std::ops::Range<usize>, _: &mut Window, cx: &mut App| {
            entity.update(cx, |this, cx| {
                let p = Palette::of(cx);
                range.map(|ix| this.row(ix, &p, cx)).collect::<Vec<_>>()
            })
        };
        let bar = Scrollbar::vertical(&self.scroll).mode(ScrollbarMode::Always);
        (count > 0).then(|| div().relative().flex_1().min_h_0().child(uniform_list("tests", count, rows).track_scroll(&self.scroll).size_full()).child(bar).into_any_element())
    }
}

/// A button of only an `icon`, as the desktop's panels have them, large enough for a finger.
fn tool_button(id: &'static str, icon: Icon, label: impl Into<SharedString>, p: &Palette, cx: &App) -> Button {
    icon_button(id, icon, label, cx).with_size(Size::Large).size(p.touch).p_0()
}

impl Render for TestsView {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = Palette::of(cx);
        let errors = [self.action_error.clone(), self.read_error.clone()].into_iter().flatten().map(|error| ui::note(error, p.danger, &p).id("tests-error").test_support());
        let page = v_flex().size_full().text_size(px(15.)).child(self.controls(&p, cx)).children(errors).children(self.first_find(&p, cx)).children(self.search(&p, cx));
        let found = self.list.known().found();
        let page = page.children(found.map(|found| self.all(found, &p, cx)));
        let rows = self.rows(cx);
        let Some(run) = self.list.run_shown() else {
            let nothing = nothing_known(self.list.known().search.as_ref()).filter(|_| found.is_none()).map(|text| ui::note(text, p.muted_foreground, &p));
            return page.children(rows).children(nothing);
        };
        let filler = rows.is_none().then(|| div().flex_1());
        let (shown, others) = (self.shown(run, &p, cx), self.others(&p, cx));
        if self.list.all_are_open() {
            return page.children(rows).children(filler).child(shown).children(others);
        }
        let without = (!self.list.has_ended_tests()).then(|| self.without_tests(run, &p, cx).flex_none());
        page.child(shown).children(without).children(rows).children(filler).children(others)
    }
}
