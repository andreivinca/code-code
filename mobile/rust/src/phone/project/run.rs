//! A project's Run tab: the desktop's run toolbar (what runs and how, Run and
//! Debug, or Restart and Stop), and the last lines its program wrote, read again
//! every few seconds while the tab is shown. A project with nothing to run (a
//! plain folder) says so, and has no toolbar. Beside it, for a project that has
//! some, its tests ([`tests`]), on which one with nothing to run opens.

mod menu;
mod tests;

use std::time::Duration;

use anyhow::Result;
use code_code_remote_client::Session;
use code_code_remote_protocol::TERMINAL_WATCH;
use code_code_touch_kit::pressable;
use code_code_view_ui::colors;
use gpui_kit::assets::IconName;
use gpui_kit::component::{Icon, Sizable as _, StyledExt as _, h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    AnyElement, App, AppContext as _, Context, Div, Entity, EventEmitter, InteractiveElement as _, IntoElement, ParentElement as _, Render, SharedString, Styled as _, Task, TestSupportExt as _, Window, div, px, rgb,
};
use gpui_kit_material::icons::Icon as MaterialIcon;

use self::tests::TestsView;
use crate::machine::Machine;
use crate::phone::colors::Palette;
use crate::phone::{Ask, ui};
use crate::tools::{self, Output, Programs, Run, RunState, RunStatus, Target, Terminal};

/// How often the shown tab reads the run again.
const POLL: Duration = Duration::from_secs(2);

/// The project's run.
pub(super) struct RunView {
    machine: Entity<Machine>,
    target: Target,
    /// The run as last read; `None` before the first read.
    status: Option<RunStatus>,
    output: Output,
    /// Whether the project's apps run under the debugger.
    debugging: bool,
    /// The connection the run was last read through, which Start and Stop go through.
    seen: Option<Session>,
    /// Why the run couldn't be read the last time.
    read_error: Option<String>,
    /// Why the last Start or Stop failed.
    action_error: Option<String>,
    /// Whether the user sees the tab.
    shown: bool,
    /// What reads the run, at once and every [`POLL`] after, one read at a
    /// time, while the tab is shown.
    polling: Option<Task<()>>,
    /// The Start or Stop on its way.
    changing: Option<Task<()>>,
    /// The project's terminals, as last read.
    terminals: Vec<Terminal>,
    /// The shell being opened.
    opening: Option<Task<()>>,
    tests: Entity<TestsView>,
    /// What the user chose to see; `None` for what the project has.
    chosen: Option<Part>,
}

/// What the page shows.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Part {
    Run,
    Tests,
}

#[derive(Clone)]
enum Action {
    /// Build and start, under the debugger when `debug`.
    Start { debug: bool },
    /// Stop, then start again as it ran.
    Restart,
    Stop,
    Select(String, String),
}

impl EventEmitter<Ask> for RunView {}

impl RunView {
    pub(super) fn new(machine: Entity<Machine>, target: Target, cx: &mut Context<Self>) -> Self {
        let tests = cx.new(|_| TestsView::new(machine.clone(), target.clone()));
        cx.subscribe(&tests, |_, _, ask: &Ask, cx| cx.emit(ask.clone())).detach();
        cx.observe(&tests, |this, _, cx| this.tests_changed(cx)).detach();
        Self {
            machine,
            target,
            status: None,
            output: Output::default(),
            debugging: false,
            seen: None,
            read_error: None,
            action_error: None,
            shown: false,
            polling: None,
            changing: None,
            terminals: Vec::new(),
            opening: None,
            tests,
            chosen: None,
        }
    }

    /// What shows: what the user chose, else the tests of a project with nothing to run but
    /// them, else the run.
    fn part(&self, cx: &App) -> Part {
        let has_nothing_to_run = self.status.as_ref().is_some_and(|status| status.run.is_none());
        match self.chosen {
            _ if !self.tests.read(cx).are_any() => Part::Run,
            Some(chosen) => chosen,
            None if has_nothing_to_run => Part::Tests,
            None => Part::Run,
        }
    }

    fn choose(&mut self, part: Part, cx: &mut Context<Self>) {
        self.chosen = Some(part);
        self.tests_changed(cx);
    }

    /// The tests changed, or what shows did: have them found when they show and that takes
    /// only a moment.
    fn tests_changed(&mut self, cx: &mut Context<Self>) {
        if self.shown && self.part(cx) == Part::Tests {
            self.tests.update(cx, |tests, cx| tests.find_unasked(cx));
        }
        cx.notify();
    }

    /// The user sees the tab, or no longer: read the run while they do.
    pub(super) fn set_shown(&mut self, shown: bool, cx: &mut Context<Self>) {
        self.shown = shown;
        self.tests.update(cx, |tests, cx| tests.set_shown(shown, cx));
        match shown {
            true if self.polling.is_none() => self.poll(cx),
            true => {}
            false => self.polling = None,
        }
    }

    /// Read the run now and every [`POLL`] after, each read once the one before has ended.
    fn poll(&mut self, cx: &mut Context<Self>) {
        self.polling = Some(cx.spawn(async move |this, cx| {
            loop {
                let Ok(reading) = this.update(cx, |run, cx| run.read(cx)) else {
                    return;
                };
                reading.await;
                cx.background_executor().timer(POLL).await;
            }
        }));
    }

    /// Read the run again now, as the user asks.
    fn refresh(&mut self, cx: &mut Context<Self>) {
        if self.shown {
            self.poll(cx);
        }
    }

    /// Read how the project runs, what it wrote, and its terminals.
    fn read(&self, cx: &mut Context<Self>) -> Task<()> {
        let target = self.target.clone();
        let reading = self.machine.read(cx).with_session(move |session| async move {
            let status = tools::run_status(session.clone(), target.clone()).await?;
            let programs = tools::programs(session.clone(), target).await?;
            Ok(Read { status, programs, session })
        });
        cx.spawn(async move |this, cx| {
            let read = reading.await;
            let _ = this.update(cx, |this, cx| this.read_done(read, cx));
        })
    }

    /// A read ended with `read`.
    fn read_done(&mut self, read: Result<Read>, cx: &mut Context<Self>) {
        match read {
            Ok(Read { status, programs, session }) => {
                self.status = Some(status);
                self.output = programs.output;
                self.terminals = programs.terminals;
                self.debugging = programs.debugging;
                self.seen = Some(session);
                self.read_error = None;
            }
            Err(err) => self.read_error = Some(format!("{err:#}")),
        }
        cx.notify();
    }

    /// Change the selection or start or stop the program through the
    /// connection the run was read through; then read the run again, which
    /// says how it went even when the answer was lost.
    fn change(&mut self, action: Action, cx: &mut Context<Self>) {
        let Some(seen) = self.seen.clone() else {
            return;
        };
        if self.changing.is_some() {
            return;
        }
        let (target, debugging) = (self.target.clone(), self.debugging);
        let changing = self.machine.read(cx).change(&seen, move |session| async move {
            match action {
                Action::Select(section, choice) => tools::select_run(session, target, section, choice).await,
                Action::Start { debug } => tools::start(session, target, debug).await,
                Action::Restart => tools::restart(session, target, debugging).await,
                Action::Stop => tools::stop(session, target).await,
            }
        });
        self.action_error = None;
        self.changing = Some(cx.spawn(async move |this, cx| {
            let changed = changing.await;
            let _ = this.update(cx, |this, cx| {
                this.changing = None;
                this.action_error = changed.err().map(|err| format!("{err:#}"));
                this.refresh(cx);
                cx.notify();
            });
        }));
        cx.notify();
    }

    /// Open a shell in the project, through the connection the run was read
    /// through, and show it; one at a time.
    fn open_shell(&mut self, cx: &mut Context<Self>) {
        let (Some(seen), None) = (self.seen.clone(), &self.opening) else {
            return;
        };
        let target = self.target.clone();
        let opening = self.machine.read(cx).change(&seen, move |session| tools::open_shell(session, target));
        self.action_error = None;
        self.opening = Some(cx.spawn(async move |this, cx| {
            let opened = opening.await;
            let _ = this.update(cx, |this, cx| {
                this.opening = None;
                match opened {
                    Ok(terminal) => this.show_terminal(terminal, cx),
                    Err(err) => this.action_error = Some(format!("{err:#}")),
                }
                this.refresh(cx);
                cx.notify();
            });
        }));
        cx.notify();
    }

    /// Show `terminal` on a screen of its own.
    fn show_terminal(&self, terminal: Terminal, cx: &mut Context<Self>) {
        let machine = self.machine.read(cx).id().to_owned();
        cx.emit(Ask::Terminal { machine, target: self.target.clone(), terminal });
    }

    /// The project's terminals, each opening on a screen of its own, under the
    /// row that opens another.
    fn terminals(&self, p: &Palette, cx: &mut Context<Self>) -> AnyElement {
        if !self.seen.as_ref().is_some_and(|seen| seen.welcome().peer.speaks(TERMINAL_WATCH)) {
            return ui::note("Update code-code on the computer to use interactive terminals.", p.muted_foreground, p).into_any_element();
        }
        let open = ui::row("open-terminal", IconName::Plus, "Open terminal", ("", p.muted_foreground), p, cx.listener(|this, _, _, cx| this.open_shell(cx)));
        let rows = self.terminals.iter().map(|terminal| {
            let shown = terminal.clone();
            let id = SharedString::from(format!("terminal-{}", terminal.id));
            ui::row(id, IconName::SquareTerminal, terminal.title.clone(), ("", p.muted_foreground), p, cx.listener(move |this, _, _, cx| this.show_terminal(shown.clone(), cx)))
        });
        v_flex().child(ui::section("Terminals", p)).child(ui::group(std::iter::once(open).chain(rows), p)).into_any_element()
    }

    /// How the project's `run` is, over its toolbar.
    fn run(&self, run: &Run, p: &Palette, cx: &mut Context<Self>) -> AnyElement {
        let (label, color) = match run.state {
            RunState::Running => ("Running", p.success),
            RunState::Building => ("Building", p.warning),
            RunState::Idle => ("Not running", p.muted_foreground),
            RunState::Unknown => ("…", p.muted_foreground),
        };
        let summary = h_flex()
            .gap_2()
            .child(div().text_color(color).font_semibold().child(label))
            .children(self.status.as_ref().map(|status| div().text_sm().text_color(p.muted_foreground).child(status.status.clone())));
        let toolbar = h_flex().w_full().gap_2().child(self.run_target(run, p, cx)).children(self.buttons(run.state, p, cx));
        v_flex().gap_3().child(summary).child(toolbar).into_any_element()
    }

    /// The chip saying what runs and how, as the desktop's; it opens the run menu
    /// when there is something to choose.
    fn run_target(&self, run: &Run, p: &Palette, cx: &mut Context<Self>) -> AnyElement {
        let chip = h_flex()
            .w_full()
            .h(p.touch)
            .px_3()
            .gap_2()
            .rounded(px(12.))
            .bg(p.elevated)
            .text_size(px(15.))
            .text_color(p.foreground)
            .child(Icon::new(IconName::Frame).with_size(px(18.)).flex_none().text_color(rgb(colors::ACCENT)))
            .child(div().min_w_0().truncate().child(run.starts.clone()))
            .when(!run.how.is_empty(), |chip| {
                chip.child(div().w_px().h(px(18.)).flex_none().bg(p.muted_foreground.opacity(0.5)))
                    .child(div().min_w_0().truncate().text_color(p.muted_foreground).child(run.how.clone()))
            });
        let place = div().flex_1().min_w_0();
        if run.options.is_empty() {
            return place.child(chip).into_any_element();
        }
        let chip = chip.child(div().flex_1()).child(Icon::new(IconName::ChevronDown).with_size(px(16.)).flex_none().text_color(p.muted_foreground));
        let run = run.clone();
        let choose = cx.listener(move |_, _, window, cx| {
            let view = cx.entity().downgrade();
            let pick = move |section, choice, _: &mut Window, cx: &mut App| {
                let _ = view.update(cx, |this, cx| this.change(Action::Select(section, choice), cx));
            };
            menu::open(&run, pick, window, cx);
        });
        place.child(pressable("run-target", chip, p.touch, p.foreground, choose)).into_any_element()
    }

    /// What can be done while the run is in `state`, in the desktop's icons and colors:
    /// Run and Debug, or Restart and Stop; nothing in a state the app doesn't know.
    fn buttons(&self, state: RunState, p: &Palette, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let (running, error) = (rgb(colors::RUNNING).into(), rgb(colors::ERROR).into());
        let buttons = match state {
            RunState::Idle if !self.debugging => [
                (ui::colored_button("start", IconName::Play, running, "Start without debugging", p), Action::Start { debug: false }),
                (ui::colored_button("debug", IconName::Bug, running, "Start debugging", p), Action::Start { debug: true }),
            ],
            RunState::Idle | RunState::Building | RunState::Running => [
                (ui::header_button("restart", IconName::RotateCw, "Restart", p), Action::Restart),
                (ui::colored_button("stop", IconName::Square, error, "Stop", p), Action::Stop),
            ],
            RunState::Unknown => return Vec::new(),
        };
        let changing = self.changing.is_some();
        buttons.map(|(button, action)| button.disabled(changing).on_click(cx.listener(move |this, _, _, cx| this.change(action.clone(), cx))).into_any_element()).into()
    }
}

/// What a read of the run found, and the connection it went through.
struct Read {
    status: RunStatus,
    programs: Programs,
    session: Session,
}

impl RunView {
    /// The run, its output and the project's terminals.
    fn program(&self, p: &Palette, cx: &mut Context<Self>) -> Div {
        let state = match self.status.as_ref().map(|status| status.run.clone()) {
            None => ui::note("Loading…", p.muted_foreground, p).into_any_element(),
            Some(None) => {
                ui::note(format!("{} has nothing to run.", self.target.project.name), p.muted_foreground, p).id("nothing-to-run").test_support().into_any_element()
            }
            Some(Some(run)) => self.run(&run, p, cx),
        };
        let shown_lines = self.output.text.lines().count();
        let more = self.output.total_lines.saturating_sub(shown_lines);
        let output = v_flex()
            .when(!self.output.title.is_empty(), |d| d.child(ui::section(self.output.title.to_uppercase(), p)))
            .when(more > 0, |d| d.child(ui::note(format!("The last {shown_lines} lines of {}.", self.output.total_lines), p.muted_foreground, p)))
            .when(!self.output.text.is_empty(), |d| d.child(ui::code(self.output.text.clone(), p)));
        let errors = [self.action_error.clone(), self.read_error.clone()].into_iter().flatten().map(|error| ui::note(error, p.danger, p).id("run-error").test_support());
        let terminals = self.seen.is_some().then(|| self.terminals(p, cx));
        ui::page().child(state).children(errors).child(output).children(terminals)
    }

    /// The switch between the run and the tests, for a project that has some. While the run
    /// shows, a mark on the button of the tests says that some go on.
    fn parts(&self, part: Part, cx: &mut Context<Self>) -> Option<AnyElement> {
        let parts = [(Part::Run, "show-run", icon(IconName::Play), "Run"), (Part::Tests, "show-tests", icon(IconName::FlaskConical), "Tests")];
        let choose = cx.listener(|this, part: &Part, _, cx| this.choose(*part, cx));
        let tests = self.tests.read(cx);
        let mark = |of: Part| {
            let under_way = tests.under_way(cx).filter(|_| of == Part::Tests && part == Part::Run)?;
            Some(div().id("tests-under-way").test_support().child(under_way).into_any_element())
        };
        tests.are_any().then(|| ui::marked_icon_segments("run-parts", "What to show", part, parts, mark, choose).into_any_element())
    }
}

/// `icon` as Material's buttons take it.
fn icon(icon: IconName) -> MaterialIcon {
    MaterialIcon::new(icon.path())
}

impl Render for RunView {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = Palette::of(cx);
        let part = self.part(cx);
        let name = match part {
            Part::Run => "Run",
            Part::Tests => "Tests",
        };
        // The tests need no Refresh: they are read again each second or two.
        let refresh = (part == Part::Run).then(|| {
            let refresh = ui::header_button("refresh-run", IconName::RefreshCw, "Refresh", &p);
            refresh.on_click(cx.listener(|this, _, _, cx| this.refresh(cx))).into_any_element()
        });
        let end = refresh.into_iter().chain(self.parts(part, cx));
        let header = ui::header(Some(ui::back(cx)), format!("{} · {name}", self.target.project.name), end, &p);
        match part {
            Part::Run => ui::screen("run", header, self.program(&p, cx)),
            Part::Tests => v_flex().size_full().child(header).child(div().flex_1().min_h_0().child(self.tests.clone())),
        }
    }
}
