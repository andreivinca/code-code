//! Remote plugins' flows ("Add Remote code-code Machine...", opening a project on a
//! machine): each step of a flow shows in the palette, and the machine or project it
//! ends with goes to the shell. A question
//! the user must answer meanwhile (ssh's password) takes the palette's place, and
//! the flow goes on there once it is answered.

use std::rc::Rc;

use code_code_core::events::Question;
use code_code_core::plugin::remote::{Flow, FlowStep};
use code_code_core::runtime::LocalFuture;
use gpui_kit::*;

use super::{WorkspaceEvent, WorkspaceView};
use crate::panels::flow_palette::FlowPalette;
use crate::panels::question_palette::QuestionPalette;

/// A remote plugin's entry in the menus and the command palette.
#[derive(Clone, Copy)]
pub struct RemoteCommand {
    /// The plugin's kind.
    pub kind: &'static str,
    /// "Add Remote code-code Machine..."
    pub label: &'static str,
}

/// A flow waiting for its next step, with the palette saying what it does.
pub(super) struct WaitingFlow {
    /// Tells this wait from the ones before.
    serial: u64,
    /// What the palette says meanwhile ("Connecting...").
    working: String,
    /// The palette that shows the wait; closing it ends the flow.
    palette: Option<EntityId>,
}

impl WorkspaceView {
    /// Ask the shell to start the flow of remote plugin `kind`.
    pub(super) fn start_remote_flow(&mut self, kind: &'static str, cx: &mut Context<Self>) {
        cx.emit(WorkspaceEvent::StartRemoteFlow(kind));
    }

    /// Run `flow` of remote plugin `kind`, one step at a time in the palette.
    pub fn run_flow(&mut self, kind: &'static str, flow: Box<dyn Flow>, window: &mut Window, cx: &mut Context<Self>) {
        let flow: Rc<dyn Flow> = Rc::from(flow);
        let first = flow.start();
        self.await_step(kind, flow, first, "Starting...".to_string(), window, cx);
    }

    /// Show `working` until `step` is ready, then show the step. Closing the palette
    /// meanwhile ends the flow.
    fn await_step(
        &mut self,
        kind: &'static str,
        flow: Rc<dyn Flow>,
        step: LocalFuture<FlowStep>,
        working: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let serial = self.waiting_flow.as_ref().map_or(0, |waiting| waiting.serial + 1);
        self.waiting_flow = Some(WaitingFlow { serial, working, palette: None });
        self.show_waiting(window, cx);
        cx.spawn_in(window, async move |this, cx| {
            let step = step.await;
            let _ = this.update_in(cx, |this, window, cx| {
                if this.waits_in_palette(Some(serial)) {
                    this.waiting_flow = None;
                    this.show_step(kind, flow, step, window, cx);
                }
            });
        })
        .detach();
    }

    /// Show what the waiting flow does in the palette.
    fn show_waiting(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(working) = self.waiting_flow.as_ref().map(|waiting| waiting.working.clone()) else {
            return;
        };
        self.show_palette(FlowPalette::working(working), |_, _, _, _| {}, window, cx);
        self.wait_in_open_palette();
    }

    /// Make the palette open now the one the waiting flow waits in.
    fn wait_in_open_palette(&mut self) {
        let palette = self.open_palette();
        if let Some(waiting) = &mut self.waiting_flow {
            waiting.palette = palette;
        }
    }

    /// Whether a flow (the one of wait `serial`, when given) waits in the open palette.
    fn waits_in_palette(&self, serial: Option<u64>) -> bool {
        let open = self.open_palette();
        self.waiting_flow.as_ref().is_some_and(|waiting| waiting.palette == open && serial.is_none_or(|serial| serial == waiting.serial))
    }

    /// Ask `question` in the palette's place. A flow waiting there goes on once it is
    /// answered; closing the question ends it.
    pub fn ask(&mut self, question: Question, window: &mut Window, cx: &mut Context<Self>) {
        let resumes = self.waits_in_palette(None);
        let asking = QuestionPalette::new(&question);
        let on_answer = move |this: &mut Self, answer: &String, window: &mut Window, cx: &mut Context<Self>| {
            question.answer(Some(answer.clone()));
            if resumes {
                this.show_waiting(window, cx);
            } else {
                this.focus_default(window, cx);
            }
        };
        self.show_palette(asking, on_answer, window, cx);
        if resumes {
            self.wait_in_open_palette();
        }
    }

    fn show_step(&mut self, kind: &'static str, flow: Rc<dyn Flow>, step: FlowStep, window: &mut Window, cx: &mut Context<Self>) {
        match step {
            FlowStep::Pick(pick) => {
                let working = pick.working.clone();
                let on_choice = move |this: &mut Self, answer: &_, window: &mut Window, cx: &mut Context<Self>| {
                    let next = flow.answer(Clone::clone(answer));
                    this.await_step(kind, flow.clone(), next, working.clone(), window, cx);
                };
                self.show_palette(FlowPalette::pick(pick), on_choice, window, cx);
            }
            FlowStep::Done(found) => {
                self.close_palette(window, cx);
                cx.emit(WorkspaceEvent::AddFound { plugin: kind, found });
            }
            FlowStep::Chosen(folder) => {
                self.close_palette(window, cx);
                cx.emit(WorkspaceEvent::FolderChosen(folder));
            }
        }
    }
}
