//! The forms the window asks for values with, one at a time in a dialog (`dialog.rs`):
//! those that add or edit a project its plugin makes from a form (`project_forms.rs`),
//! and those that ask where a person's new chat thread works (`thread_forms.rs`).

mod dialog;
mod project_forms;
mod thread_forms;

use std::future::ready;

use code_code_core::plugin::thread_workspace::CHOICE_FIELD;
use code_code_core::plugin::view::{Form, FormValues};
use gpui_kit::*;

use super::Shell;
use crate::ui::popup;
use dialog::{FormDialog, FormEvent, FormTest};
use thread_forms::NewThread;

/// The dialog open, with the subscription that hears what it asks.
pub(super) struct OpenForm {
    purpose: Purpose,
    dialog: Entity<FormDialog>,
    _subscription: Subscription,
}

/// What the dialog's values are for.
enum Purpose {
    /// A new project of kind `kind` on `machine` (this one for `None`).
    Create { machine: Option<String>, kind: String },
    /// This project.
    Edit { generation: u64 },
    /// The choice a new thread works in ([`ThreadChoices::chooser`](code_code_core::plugin::ThreadChoices::chooser)).
    ThreadChoice(NewThread),
    /// The settings of choice `1` of a new thread.
    ThreadSettings(NewThread, String),
}

impl Shell {
    /// Open the dialog of `form`, which `test` tries, its values for `purpose`.
    fn open_form(&mut self, form: Form, test: FormTest, purpose: Purpose, window: &mut Window, cx: &mut Context<Self>) {
        let dialog = cx.new(|cx| FormDialog::new(form, test, window, cx));
        let subscription = cx.subscribe_in(&dialog, window, |this, dialog, event: &FormEvent, window, cx| match event {
            FormEvent::Submit(values) => this.submit_form(dialog, values, window, cx),
            FormEvent::Dismissed => this.close_form(cx),
        });
        dialog.update(cx, |dialog, cx| dialog.focus(window, cx));
        self.close_form(cx);
        self.form = Some(OpenForm { purpose, dialog, _subscription: subscription });
        cx.notify();
    }

    /// Use the `values` of `dialog` for what it was opened for.
    fn submit_form(&mut self, dialog: &Entity<FormDialog>, values: &FormValues, window: &mut Window, cx: &mut Context<Self>) {
        let Some(open) = &self.form else {
            return;
        };
        match &open.purpose {
            Purpose::Create { machine, kind } => {
                let creating = self.ide.update(|ide| ide.create_project(machine.as_deref(), kind, values));
                self.finish_project(dialog, creating, window, cx);
            }
            Purpose::Edit { generation } => {
                let editing = self.ide.update(|ide| ide.project_by_generation(*generation).map(|ix| ide.edit_project(ix, values)));
                self.finish_project(dialog, editing.unwrap_or_else(|error| Box::pin(ready(Err(error)))), window, cx);
            }
            Purpose::ThreadChoice(thread) => {
                let (thread, choice) = (thread.clone(), values.get(CHOICE_FIELD).cloned().unwrap_or_default());
                self.form = None;
                cx.notify();
                self.choose_thread_settings(thread, choice, window, cx);
            }
            Purpose::ThreadSettings(thread, choice) => {
                let (thread, choice) = (thread.clone(), choice.clone());
                self.set_up_thread(thread, choice, values.clone(), Some(dialog.clone()), window, cx);
            }
        }
    }

    /// An earlier submission may finish while another form is already open.
    fn close_if_open(&mut self, dialog: Option<&Entity<FormDialog>>, cx: &mut Context<Self>) {
        if self.form.as_ref().is_some_and(|open| Some(&open.dialog) == dialog) {
            self.close_form(cx);
        }
    }

    fn close_form(&mut self, cx: &mut Context<Self>) {
        let Some(open) = self.form.take() else {
            return;
        };
        if let Purpose::ThreadChoice(thread) | Purpose::ThreadSettings(thread, _) = open.purpose {
            thread.cancel(cx);
        }
        cx.notify();
    }

    /// The open dialog, over the window; a click outside it closes it.
    pub(super) fn render_form(&self, cx: &mut Context<Self>) -> Option<Stateful<Div>> {
        let open = self.form.as_ref()?;
        let dismiss = cx.listener(|this, _, _, cx| this.close_form(cx));
        Some(popup::backdrop("form-backdrop", dismiss).flex().flex_col().items_center().pt(px(80.)).child(open.dialog.clone()))
    }
}
