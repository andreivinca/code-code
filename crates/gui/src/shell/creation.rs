//! Adding a project its plugin makes from a form rather than from files (a SQL server),
//! on this machine or on one added here: the menu entries of the plugins that do, and
//! the dialog that asks for the values. The same dialog edits such a project.

use std::future::ready;
use std::rc::Rc;

use code_code_core::plugin::view::{Form, FormValues};
use gpui_kit::*;

use super::Shell;
use super::form_dialog::{FormDialog, FormEvent, FormTest};
use super::projects::ProjectKey;
use crate::ui::popup;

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
    Edit(ProjectKey),
}

impl Shell {
    /// The kinds of project made from a form on `machine` (this one for `None`), with
    /// their forms.
    pub(crate) fn creation_forms(&self, machine: Option<&str>) -> Vec<(String, Form)> {
        self.ide.read().creation_forms(machine)
    }

    /// Open the dialog that adds a project of `kind` on `machine` (this one for `None`).
    pub(crate) fn open_creation_form(&mut self, machine: Option<String>, kind: String, window: &mut Window, cx: &mut Context<Self>) {
        let Some((_, form)) = self.creation_forms(machine.as_deref()).into_iter().find(|(form_kind, _)| *form_kind == kind) else {
            return;
        };
        let test = self.form_test(machine.clone(), kind.clone());
        self.open_form(form, test, Purpose::Create { machine, kind }, window, cx);
    }

    /// Open the dialog that edits the project at `ix`, filled in with what it was made
    /// from, once its machine gave the form; a toast says why when it cannot be.
    pub(crate) fn open_edit_form(&mut self, ix: usize, window: &mut Window, cx: &mut Context<Self>) {
        let (asking, kind, project) = {
            let ide = self.ide.read();
            let Some(project) = ide.projects().get(ix) else {
                return;
            };
            (ide.edit_form(ix), project.kind().to_string(), ProjectKey { machine: project.machine(), path: project.path().to_path_buf() })
        };
        cx.spawn_in(window, async move |this, cx| {
            let form = asking.await;
            let _ = this.update_in(cx, |this, window, cx| match form {
                Ok(form) => {
                    let test = this.form_test(project.machine.clone(), kind);
                    this.open_form(form, test, Purpose::Edit(project), window, cx);
                }
                Err(error) => this.show_error("Cannot edit the project", &format!("{error:#}"), cx),
            });
        })
        .detach();
    }

    /// What tries the values of a form of `kind`, on `machine` (this one for `None`).
    fn form_test(&self, machine: Option<String>, kind: String) -> FormTest {
        let ide = self.ide.clone();
        Rc::new(move |values: &FormValues| ide.read().test_form(machine.as_deref(), &kind, values))
    }

    /// Open the dialog of `form`, which `test` tries, its values for `purpose`.
    fn open_form(&mut self, form: Form, test: FormTest, purpose: Purpose, window: &mut Window, cx: &mut Context<Self>) {
        let dialog = cx.new(|cx| FormDialog::new(form, test, window, cx));
        let subscription = cx.subscribe_in(&dialog, window, |this, dialog, event: &FormEvent, window, cx| match event {
            FormEvent::Submit(values) => this.submit_form(dialog, values, window, cx),
            FormEvent::Dismissed => this.close_form(cx),
        });
        dialog.update(cx, |dialog, cx| dialog.focus(window, cx));
        self.form = Some(OpenForm { purpose, dialog, _subscription: subscription });
        cx.notify();
    }

    /// Add or change the project `dialog` describes, on its machine, and close the
    /// dialog once done; it stays open, saying why, when that fails.
    fn submit_form(&mut self, dialog: &Entity<FormDialog>, values: &FormValues, window: &mut Window, cx: &mut Context<Self>) {
        let Some(open) = &self.form else {
            return;
        };
        let done = match &open.purpose {
            Purpose::Create { machine, kind } => self.ide.update(|ide| ide.create_project(machine.as_deref(), kind, values)),
            Purpose::Edit(project) => self.ide.update(|ide| match ide.project_at(project.machine.as_deref(), &project.path) {
                Some(ix) => ide.edit_project(ix, values),
                None => Box::pin(ready(Err(anyhow::anyhow!("The project was removed")))),
            }),
        };
        let dialog = dialog.clone();
        cx.spawn_in(window, async move |this, cx| {
            let done = done.await;
            let _ = this.update_in(cx, |this, window, cx| match done {
                Ok(()) => {
                    if this.form.as_ref().is_some_and(|open| open.dialog == dialog) {
                        this.close_form(cx);
                    }
                    this.sync(window, cx);
                }
                Err(error) => dialog.update(cx, |dialog, cx| dialog.show_error(format!("{error:#}"), cx)),
            });
        })
        .detach();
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
