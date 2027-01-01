//! What the window asks the user whatever project shows, in a palette over the view
//! shown: the steps of a remote plugin's flow ("Add Remote code-code Machine...", opening
//! a project on a machine), and a question asked meanwhile (ssh's password), which takes
//! the palette's place; the flow goes on there once it is answered. A thread's new name is
//! asked for there too.

use std::path::PathBuf;
use std::rc::Rc;

use agent_chat_ui::renaming::ThreadRename;
use code_code_core::events::Question;
use code_code_core::plugin::remote::{Flow, FlowAnswer, FlowStep};
use code_code_core::runtime::LocalFuture;
use gpui_kit::*;
use smol::channel::Sender;

use super::Shell;
use crate::palettes::flow::FlowPalette;
use crate::palettes::question::QuestionPalette;
use crate::palettes::rename::RenamePalette;
use crate::ui::palette::{Palette, PaletteDelegate, PaletteEvent};
use crate::ui::popup;

/// The palette of the flow that runs, or of the question asked.
#[derive(Default)]
pub(super) struct Flows {
    palette: Option<OpenPalette>,
    /// The wait for the flow's next step; closing the palette ends it.
    waiting: Option<Waiting>,
    /// How many steps were waited for, which tells one wait from another.
    waits: u64,
}

impl Flows {
    /// Whether a palette is open.
    pub(super) fn is_open(&self) -> bool {
        self.palette.is_some()
    }
}

/// The palette open, with the subscription that hears what the user chose.
struct OpenPalette {
    view: AnyView,
    focus: FocusHandle,
    _subscription: Subscription,
}

/// A flow waiting for its next step.
struct Waiting {
    serial: u64,
    /// What the palette says meanwhile ("Connecting...").
    working: String,
}

/// A flow the user is led through.
#[derive(Clone)]
struct RunningFlow {
    /// The kind of the remote plugin whose flow it is.
    plugin: &'static str,
    flow: Rc<dyn Flow>,
    /// Where the folder goes that a flow choosing one ends with; closed when the flow
    /// ends without one.
    chosen: Option<Sender<PathBuf>>,
}

impl Shell {
    /// Lead the user through `flow` of the remote plugin of its kind, when there is one.
    /// A folder it ends with goes to `chosen`.
    pub(super) fn run_flow(&mut self, flow: Option<(&'static str, Box<dyn Flow>)>, chosen: Option<Sender<PathBuf>>, window: &mut Window, cx: &mut Context<Self>) {
        let Some((plugin, flow)) = flow else {
            return;
        };
        let first = flow.start();
        self.await_step(RunningFlow { plugin, flow: Rc::from(flow), chosen }, first, "Starting...".to_string(), window, cx);
    }

    /// Ask `question`. A flow waiting for its next step goes on once it is answered;
    /// closing the question ends it.
    pub(super) fn ask(&mut self, question: Question, window: &mut Window, cx: &mut Context<Self>) {
        let asking = QuestionPalette::new(&question.prompt, question.secret);
        let on_answer = move |this: &mut Self, answer: &String, window: &mut Window, cx: &mut Context<Self>| {
            question.answer(Some(answer.clone()));
            match this.flows.waiting.is_some() {
                true => this.show_waiting(window, cx),
                false => this.close_flow(window, cx),
            }
        };
        self.show_flow_palette(asking, on_answer, window, cx);
    }

    /// Ask for the new name of the thread of `rename`, starting from the one it has.
    pub(super) fn ask_to_rename(&mut self, rename: ThreadRename, window: &mut Window, cx: &mut Context<Self>) {
        let Some(current) = rename.current(cx) else {
            return;
        };
        let asking = RenamePalette::new(current.clone());
        let on_answer = move |this: &mut Self, typed: &String, window: &mut Window, cx: &mut Context<Self>| {
            this.close_flow(window, cx);
            rename.answer(&current, typed, window, cx);
        };
        self.show_flow_palette(asking, on_answer, window, cx);
    }

    /// Give the keyboard to the flow's palette while one is open, else to the view shown.
    pub(super) fn focus_shown(&self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(open) = &self.flows.palette {
            open.focus.focus(window, cx);
        } else if let Some(view) = self.current_view() {
            view.update(cx, |view, cx| view.focus_default(window, cx));
        }
    }

    /// Show `working` until `step` of `running` is ready, then show the step.
    fn await_step(&mut self, running: RunningFlow, step: LocalFuture<FlowStep>, working: String, window: &mut Window, cx: &mut Context<Self>) {
        self.flows.waits += 1;
        let serial = self.flows.waits;
        self.flows.waiting = Some(Waiting { serial, working });
        self.show_waiting(window, cx);
        cx.spawn_in(window, async move |this, cx| {
            let step = step.await;
            let _ = this.update_in(cx, |this, window, cx| {
                if this.flows.waiting.as_ref().is_some_and(|waiting| waiting.serial == serial) {
                    this.flows.waiting = None;
                    this.show_step(running, step, window, cx);
                }
            });
        })
        .detach();
    }

    /// Show what the waiting flow does.
    fn show_waiting(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(waiting) = &self.flows.waiting {
            self.show_flow_palette(FlowPalette::working(waiting.working.clone()), |_, _, _, _| {}, window, cx);
        }
    }

    /// Show `step` of `running`: what to pick or to type, or what it ends with.
    fn show_step(&mut self, running: RunningFlow, step: FlowStep, window: &mut Window, cx: &mut Context<Self>) {
        match step {
            FlowStep::Pick(pick) => {
                let working = pick.working.clone();
                let on_choice = move |this: &mut Self, answer: &_, window: &mut Window, cx: &mut Context<Self>| {
                    let next = running.flow.answer(Clone::clone(answer));
                    this.await_step(running.clone(), next, working.clone(), window, cx);
                };
                self.show_flow_palette(FlowPalette::pick(pick), on_choice, window, cx);
            }
            FlowStep::Ask(question) => {
                let asking = QuestionPalette::new(&question.prompt, false);
                let on_answer = move |this: &mut Self, typed: &String, window: &mut Window, cx: &mut Context<Self>| {
                    let next = running.flow.answer(FlowAnswer::Typed(typed.clone()));
                    this.await_step(running.clone(), next, question.working.clone(), window, cx);
                };
                self.show_flow_palette(asking, on_answer, window, cx);
            }
            FlowStep::Done(found) => {
                self.close_flow(window, cx);
                self.add_found(running.plugin, found, window, cx);
            }
            FlowStep::Chosen(folder) => {
                self.close_flow(window, cx);
                if let Some(chosen) = running.chosen {
                    let _ = chosen.try_send(folder);
                }
            }
        }
    }

    /// Show a palette in place of the one open; `on_choice` runs with what the user
    /// picked, and closing it ends the flow.
    fn show_flow_palette<D: PaletteDelegate>(
        &mut self,
        delegate: D,
        on_choice: impl Fn(&mut Self, &D::Choice, &mut Window, &mut Context<Self>) + 'static,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(view) = self.current_view() {
            view.update(cx, |view, cx| view.close_palette(window, cx));
        }
        let palette = cx.new(|cx| Palette::new(delegate, window, cx));
        let subscription = cx.subscribe_in(&palette, window, move |this, _, event: &PaletteEvent<D::Choice>, window, cx| match event {
            PaletteEvent::Chosen(choice) => on_choice(this, choice, window, cx),
            PaletteEvent::Dismissed => this.close_flow(window, cx),
        });
        let focus = palette.focus_handle(cx);
        self.flows.palette = Some(OpenPalette { view: palette.into(), focus, _subscription: subscription });
        self.focus_shown(window, cx);
        cx.notify();
    }

    /// Close the palette, ending the flow that waits in it.
    fn close_flow(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.flows.palette = None;
        self.flows.waiting = None;
        self.focus_shown(window, cx);
        cx.notify();
    }

    /// The palette open, over the window; a click outside it closes it.
    pub(super) fn render_flow(&self, cx: &mut Context<Self>) -> Option<Stateful<Div>> {
        let open = self.flows.palette.as_ref()?;
        let dismiss = cx.listener(|this, _, window, cx| this.close_flow(window, cx));
        Some(popup::palette_backdrop("flow-backdrop", dismiss).child(open.view.clone()))
    }
}
