//! Remote plugins' flows ("Add Remote code-code Project..."): each step of a flow
//! shows in the palette, and the project it ends with goes to the shell.

use std::rc::Rc;

use code_code_core::plugin::remote::{Flow, FlowStep, LocalFuture};
use gpui_kit::*;

use super::{WorkspaceEvent, WorkspaceView};
use crate::panels::flow_palette::FlowPalette;

/// A remote plugin's entry in the menus and the command palette.
#[derive(Clone, Copy)]
pub struct RemoteCommand {
    /// The plugin's kind.
    pub kind: &'static str,
    /// "Add Remote code-code Project..."
    pub label: &'static str,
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
        self.show_palette(FlowPalette::working(working), |_, _, _, _| {}, window, cx);
        let waiting = self.open_palette();
        cx.spawn_in(window, async move |this, cx| {
            let step = step.await;
            let _ = this.update_in(cx, |this, window, cx| {
                if this.open_palette() == waiting {
                    this.show_step(kind, flow, step, window, cx);
                }
            });
        })
        .detach();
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
            FlowStep::Done(project) => {
                self.close_palette(window, cx);
                cx.emit(WorkspaceEvent::AddRemoteProject { plugin: kind, project });
            }
        }
    }
}
