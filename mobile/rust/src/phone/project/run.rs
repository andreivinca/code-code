//! A project's Run tab: how it runs, Start and Stop, and the last lines its
//! program wrote, read again every few seconds while the tab is shown. A
//! project with nothing to run (a plain folder) says so, and offers neither.

use std::time::Duration;

use anyhow::Result;
use code_code_core::plugin::make;
use code_code_remote_client::Session;
use code_code_remote_protocol::TERMINAL_WATCH;
use gpui_kit::assets::IconName;
use gpui_kit::component::Sizable as _;
use gpui_kit::component::button::Button;
use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::component::{Disableable as _, StyledExt as _, h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    AnyElement, Context, Entity, EventEmitter, InteractiveElement as _, IntoElement, ParentElement as _, Render, SharedString, Styled as _, Task, TestSupportExt as _, Window, div,
};
use gpui_kit::{AppContext as _, Subscription};

use crate::machine::Machine;
use crate::phone::colors::Palette;
use crate::phone::{Ask, ui};
use crate::tools::{self, Output, Run, RunState, RunStatus, Target, Terminal};

/// How often the shown tab reads the run again.
const POLL: Duration = Duration::from_secs(2);

/// The project's run.
pub(super) struct RunView {
    filter: Entity<InputState>,
    _filtered: Subscription,
    picking: Option<String>,
    machine: Entity<Machine>,
    target: Target,
    /// The run as last read; `None` before the first read.
    status: Option<RunStatus>,
    output: Output,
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
}

enum Action {
    Start,
    Stop,
    Select(String, String),
}

impl EventEmitter<Ask> for RunView {}

impl RunView {
    pub(super) fn new(machine: Entity<Machine>, target: Target, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let filter = cx.new(|cx| InputState::new(window, cx).placeholder("Filter Make targets"));
        let filtered = cx.subscribe(&filter, |_, _, event: &InputEvent, cx| {
            if let InputEvent::Change = event {
                cx.notify();
            }
        });
        Self {
            filter,
            _filtered: filtered,
            picking: None,
            machine,
            target,
            status: None,
            output: Output::default(),
            seen: None,
            read_error: None,
            action_error: None,
            shown: false,
            polling: None,
            changing: None,
            terminals: Vec::new(),
            opening: None,
        }
    }

    /// The user sees the tab, or no longer: read the run while they do.
    pub(super) fn set_shown(&mut self, shown: bool, cx: &mut Context<Self>) {
        self.shown = shown;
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
            let (output, terminals) = tools::program_output(session.clone(), target).await?;
            Ok(Read { status, output, terminals, session })
        });
        cx.spawn(async move |this, cx| {
            let read = reading.await;
            let _ = this.update(cx, |this, cx| this.read_done(read, cx));
        })
    }

    /// A read ended with `read`.
    fn read_done(&mut self, read: Result<Read>, cx: &mut Context<Self>) {
        match read {
            Ok(Read { status, output, terminals, session }) => {
                self.status = Some(status);
                self.output = output;
                self.terminals = terminals;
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
        let target = self.target.clone();
        let changing = self.machine.read(cx).change(&seen, move |session| async move {
            match action {
                Action::Select(section, choice) => tools::select_run(session, target, section, choice).await,
                Action::Start => tools::start(session, target).await,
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
        let machine = self.machine.read(cx).profile().id.clone();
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

    /// What the project's `run` is, and the button that changes it, when its
    /// state is one the app knows.
    fn run(&self, run: &Run, p: &Palette, cx: &mut Context<Self>) -> Vec<AnyElement> {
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
        let starts = [run.starts.as_str(), run.how.as_str()].into_iter().filter(|part| !part.is_empty()).collect::<Vec<_>>().join(" · ");
        let button: Option<Button> = match run.state {
            RunState::Idle => Some(ui::action("start", "Start", true, p).icon(IconName::Play).on_click(cx.listener(|this, _, _, cx| this.change(Action::Start, cx)))),
            RunState::Building | RunState::Running => {
                Some(ui::action("stop", "Stop", false, p).icon(IconName::Square).on_click(cx.listener(|this, _, _, cx| this.change(Action::Stop, cx))))
            }
            RunState::Unknown => None,
        };
        let about = v_flex().gap_1().child(summary).when(!starts.is_empty(), |d| d.child(ui::detail(starts, p.muted_foreground)));
        let button = button.map(|button| ui::actions().child(button.disabled(self.changing.is_some())));
        let mut content = vec![v_flex().gap_3().child(about).children(button).into_any_element()];
        if run.state != RunState::Idle {
            return content;
        }
        for option in run.options.iter().filter(|o| matches!(o.section.as_str(), make::TASK | make::STOP)) {
            let section = option.section.clone();
            let open = self.picking.as_ref() == Some(&section);
            let name = section.clone();
            let label = option.choices.iter().find(|c| c.selected).map_or("Choose…", |c| c.label.as_str());
            let toggle = ui::row(
                SharedString::from(section.clone()),
                IconName::List,
                section.clone(),
                (label.to_owned(), p.muted_foreground),
                p,
                cx.listener(move |this, _, window, cx| {
                    this.picking = (!open).then(|| name.clone());
                    this.filter.update(cx, |input, cx| input.set_value("", window, cx));
                    cx.notify();
                }),
            );
            content.push(ui::group([toggle], p).into_any_element());
            if open {
                let query = self.filter.read(cx).value().trim().to_lowercase();
                content.push(Input::new(&self.filter).large().cleanable(true).into_any_element());
                let rows = option.choices.iter().filter(|c| c.label.to_lowercase().contains(&query)).map(|choice| {
                    let pick = (section.clone(), choice.id.clone());
                    ui::row(
                        SharedString::from(format!("make-{}", choice.id)),
                        if choice.selected {
                            IconName::Check
                        } else {
                            IconName::Play
                        },
                        choice.label.clone(),
                        ("", p.muted_foreground),
                        p,
                        cx.listener(move |this, _, _, cx| {
                            this.picking = None;
                            this.change(Action::Select(pick.0.clone(), pick.1.clone()), cx);
                        }),
                    )
                });
                content.push(ui::group(rows, p).into_any_element());
            }
        }
        content
    }
}

/// What a read of the run found, and the connection it went through.
struct Read {
    status: RunStatus,
    output: Output,
    terminals: Vec<Terminal>,
    session: Session,
}

impl Render for RunView {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = Palette::of(cx);
        let state: Vec<AnyElement> = match self.status.as_ref().map(|status| status.run.clone()) {
            None => vec![ui::note("Loading…", p.muted_foreground, &p).into_any_element()],
            Some(None) => {
                vec![ui::note(format!("{} has nothing to run.", self.target.project.name), p.muted_foreground, &p).id("nothing-to-run").test_support().into_any_element()]
            }
            Some(Some(run)) => self.run(&run, &p, cx),
        };
        let shown_lines = self.output.text.lines().count();
        let more = self.output.total_lines.saturating_sub(shown_lines);
        let output = v_flex()
            .when(!self.output.title.is_empty(), |d| d.child(ui::section(self.output.title.to_uppercase(), &p)))
            .when(more > 0, |d| d.child(ui::note(format!("The last {shown_lines} lines of {}.", self.output.total_lines), p.muted_foreground, &p)))
            .when(!self.output.text.is_empty(), |d| d.child(ui::code(self.output.text.clone(), &p)));
        let errors = [self.action_error.clone(), self.read_error.clone()].into_iter().flatten().map(|error| ui::note(error, p.danger, &p).id("run-error").test_support());
        let terminals = self.seen.is_some().then(|| self.terminals(&p, cx));
        let body = ui::page().children(state).children(errors).child(output).children(terminals);
        let refresh = ui::header_button("refresh-run", IconName::RefreshCw, "Refresh", &p).on_click(cx.listener(|this, _, _, cx| this.refresh(cx)));
        let header = ui::header(Some(ui::back(cx)), format!("{} · Run", self.target.project.name), Some(refresh.into_any_element()), &p);
        ui::screen("run", header, body)
    }
}
