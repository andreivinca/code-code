//! Adding a project its plugin makes from a form rather than from files (a SQL server):
//! the menu entries of the plugins that do, and the dialog that asks for the values.

use std::rc::Rc;

use code_code_core::plugin::view::{Form, FormValues};
use gpui_kit::*;

use super::Shell;
use super::form_dialog::{FormDialog, FormEvent, FormTest};
use crate::ui::popup;

/// The dialog open, with the subscription that hears what it asks.
pub(super) struct OpenForm {
    kind: &'static str,
    dialog: Entity<FormDialog>,
    _subscription: Subscription,
}

impl Shell {
    /// The plugins whose projects are made from a form, with their forms.
    pub(crate) fn creation_forms(&self) -> Vec<(&'static str, Form)> {
        self.ide.read().plugins().creation_forms()
    }

    /// Open the dialog that adds a project of `kind`.
    pub(crate) fn open_creation_form(&mut self, kind: &'static str, window: &mut Window, cx: &mut Context<Self>) {
        let Some(form) = self.ide.read().plugins().by_kind(kind).and_then(|plugin| plugin.creation_form()) else {
            return;
        };
        let ide = self.ide.clone();
        let test: FormTest = Rc::new(move |values: &FormValues| match ide.read().plugins().by_kind(kind) {
            Some(plugin) => plugin.test_form(values),
            None => Box::pin(async move { anyhow::bail!("code-code has no plugin for {kind} projects") }),
        });
        let dialog = cx.new(|cx| FormDialog::new(form, test, window, cx));
        let subscription = cx.subscribe_in(&dialog, window, |this, _, event: &FormEvent, window, cx| match event {
            FormEvent::Submit(values) => this.create_project(values, window, cx),
            FormEvent::Dismissed => this.close_form(cx),
        });
        dialog.update(cx, |dialog, cx| dialog.focus(window, cx));
        self.form = Some(OpenForm { kind, dialog, _subscription: subscription });
        cx.notify();
    }

    /// Add the project the open dialog describes, and close the dialog; it stays open,
    /// saying why, when the project cannot be added.
    fn create_project(&mut self, values: &FormValues, window: &mut Window, cx: &mut Context<Self>) {
        let Some(open) = &self.form else {
            return;
        };
        let kind = open.kind;
        match self.ide.update(|ide| ide.create_project(kind, values)) {
            Ok(_) => {
                self.close_form(cx);
                self.sync(window, cx);
            }
            Err(error) => open.dialog.update(cx, |dialog, cx| dialog.show_error(format!("{error:#}"), cx)),
        }
    }

    fn close_form(&mut self, cx: &mut Context<Self>) {
        self.form = None;
        cx.notify();
    }

    /// The open dialog, over the window; a click outside it closes it.
    pub(super) fn render_form(&self, cx: &mut Context<Self>) -> Option<Stateful<Div>> {
        let open = self.form.as_ref()?;
        let dismiss = cx.listener(|this, _, _, cx| this.close_form(cx));
        Some(popup::backdrop("form-backdrop", dismiss).flex().flex_col().items_center().pt(px(80.)).child(open.dialog.clone()))
    }
}
