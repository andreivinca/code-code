//! A project's Run tab: how it runs, Start and Stop, and the last lines its
//! program wrote, read again every few seconds while the tab is shown.

use std::time::Duration;

use agent_chat_ui::theme::Palette;
use code_code_core::plugin::remote::RemoteProjectInfo;
use gpui_kit::assets::IconName;
use gpui_kit::component::{StyledExt as _, h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{Context, Entity, EventEmitter, IntoElement, ParentElement as _, Render, Styled as _, Task, Window, div};

use crate::machine::Machine;
use crate::phone::{Ask, ui};
use crate::tools::{self, Output, RunStatus};

/// How often the shown tab reads the run again.
const POLL: Duration = Duration::from_secs(2);

/// The project's run.
pub(super) struct RunView {
    machine: Entity<Machine>,
    project: RemoteProjectInfo,
    status: Option<RunStatus>,
    output: Output,
    /// Why the run couldn't be read or changed.
    error: Option<String>,
    /// What reads the run again while the tab is shown.
    polling: Option<Task<()>>,
}

impl EventEmitter<Ask> for RunView {}

impl RunView {
    pub(super) fn new(machine: Entity<Machine>, project: RemoteProjectInfo) -> Self {
        Self { machine, project, status: None, output: Output::default(), error: None, polling: None }
    }

    /// The tab is shown, or no longer: read the run while it is.
    pub(super) fn set_shown(&mut self, shown: bool, cx: &mut Context<Self>) {
        if !shown {
            self.polling = None;
            return;
        }
        if self.polling.is_none() {
            self.polling = Some(cx.spawn(async move |this, cx| {
                loop {
                    cx.background_executor().timer(POLL).await;
                    if this.update(cx, |run, cx| run.load(cx)).is_err() {
                        return;
                    }
                }
            }));
        }
    }

    /// Read how the project runs and what it wrote.
    pub(super) fn load(&mut self, cx: &mut Context<Self>) {
        let path = self.project.path.clone();
        let reading = self.machine.read(cx).with_session(move |session| async move {
            let status = tools::run_status(session.clone(), path.clone()).await?;
            let output = tools::output(session, path).await?;
            Ok((status, output))
        });
        cx.spawn(async move |this, cx| {
            let read = reading.await;
            let _ = this.update(cx, |this, cx| {
                match read {
                    Ok((status, output)) => {
                        this.status = Some(status);
                        this.output = output;
                        this.error = None;
                    }
                    Err(err) => this.error = Some(format!("{err:#}")),
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// Start the project's program when `start`, else stop it, then read the run again.
    fn change(&mut self, start: bool, cx: &mut Context<Self>) {
        let path = self.project.path.clone();
        let changing = self.machine.read(cx).with_session(move |session| async move {
            match start {
                true => tools::start(session, path).await,
                false => tools::stop(session, path).await,
            }
        });
        cx.spawn(async move |this, cx| {
            let changed = changing.await;
            let _ = this.update(cx, |this, cx| {
                this.error = changed.err().map(|err| format!("{err:#}"));
                this.load(cx);
            });
        })
        .detach();
    }
}

impl Render for RunView {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = Palette::of(cx);
        let state = self.status.as_ref().map_or("…", |status| status.run.state.as_str());
        let idle = state == "idle";
        let (label, color) = match state {
            "running" => ("Running", p.success),
            "building" => ("Building", p.warning),
            "idle" => ("Not running", p.muted_foreground),
            _ => ("…", p.muted_foreground),
        };
        let button = match idle {
            true => ui::action("start", "Start", true, &p).icon(IconName::Play).on_click(cx.listener(|this, _, _, cx| this.change(true, cx))),
            false => ui::action("stop", "Stop", false, &p).icon(IconName::Square).on_click(cx.listener(|this, _, _, cx| this.change(false, cx))),
        };
        let summary = h_flex()
            .gap_2()
            .child(div().text_color(color).font_semibold().child(label))
            .children(self.status.as_ref().map(|status| div().text_sm().text_color(p.muted_foreground).child(status.status.clone())));
        let shown_lines = self.output.text.lines().count();
        let more = self.output.total_lines.saturating_sub(shown_lines);
        let output = v_flex()
            .when(!self.output.title.is_empty(), |d| d.child(ui::section(self.output.title.to_uppercase(), &p)))
            .when(more > 0, |d| d.child(ui::note(format!("The last {shown_lines} lines of {}.", self.output.total_lines), p.muted_foreground, &p)))
            .when(!self.output.text.is_empty(), |d| d.child(ui::code(self.output.text.clone(), &p)));
        let body = ui::page()
            .child(v_flex().gap_3().child(summary).child(ui::actions().child(button)))
            .children(self.error.clone().map(|error| ui::note(error, p.danger, &p)))
            .child(output);
        let refresh = ui::header_button("refresh-run", IconName::RefreshCw, &p).on_click(cx.listener(|this, _, _, cx| this.load(cx)));
        let header = ui::header(Some(ui::back(cx)), format!("{} · Run", self.project.name), Some(refresh.into_any_element()), &p);
        ui::screen("run", header, body)
    }
}
