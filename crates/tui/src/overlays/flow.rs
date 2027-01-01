//! A remote plugin's steps ("Add Remote code-code Machine..."), each in a palette: the
//! answer to one gives the next, until the last gives what was found.

use std::rc::Rc;

use code_code_core::plugin::remote::{self, FlowAnswer, FlowStep};
use code_code_core::runtime::LocalFuture;

use super::{Overlay, Palette, Prompt};
use crate::app::App;

/// A flow the user is led through.
#[derive(Clone)]
pub struct Flow {
    /// The kind of the remote plugin whose flow it is.
    plugin: &'static str,
    steps: Rc<dyn remote::Flow>,
}

impl Flow {
    /// Lead the user through `steps` of the plugin of kind `plugin`.
    pub fn start(app: &mut App, plugin: &'static str, steps: Box<dyn remote::Flow>) {
        let first = steps.start();
        Self { plugin, steps: Rc::from(steps) }.wait_for(app, first, "Starting...");
    }

    /// Go on with `answer` to the step shown, saying `working` meanwhile.
    pub fn answer(&self, app: &mut App, answer: FlowAnswer, working: &str) {
        let next = self.steps.answer(answer);
        self.clone().wait_for(app, next, working);
    }

    /// Show `working` until `step` is known, then show the step. Closing the palette
    /// meanwhile ends the flow.
    fn wait_for(self, app: &mut App, step: LocalFuture<FlowStep>, working: &str) {
        let (palette, serial) = Palette::working(working);
        app.open_palette(palette);
        app.after(step, move |app, step| {
            if !app.is_waiting_in_palette(serial) {
                return;
            }
            match step {
                FlowStep::Pick(pick) => app.open_palette(Palette::pick(self, pick)),
                FlowStep::Ask(question) => {
                    app.close_palette();
                    app.ask(Prompt::text(question.prompt, "", move |app, typed| self.answer(app, FlowAnswer::Typed(typed), &question.working)));
                }
                FlowStep::Done(found) => {
                    app.close_palette();
                    let added = app.ide().update(|ide| ide.add_found(self.plugin, found));
                    if let Err(error) = added {
                        app.tell("Could not add it", format!("{error:#}"));
                    }
                }
                FlowStep::Chosen(_) => app.close_palette(),
            }
        });
    }
}

impl App {
    fn close_palette(&mut self) {
        self.set_overlay(None);
    }

    /// Whether the palette open is the one that waits as `serial`.
    fn is_waiting_in_palette(&self, serial: u64) -> bool {
        matches!(self.overlay(), Some(Overlay::Palette(palette)) if palette.waits_as(serial))
    }
}
