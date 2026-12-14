//! Adding a project its plugin makes from a form rather than from files (a SQL server):
//! the menu entries of the plugins that do, and the dialog that asks for the values. The
//! same dialog edits such a project.

use std::path::PathBuf;
use std::rc::Rc;

use code_code_core::plugin::view::{Form, FormValues};
use gpui_kit::*;

use super::Shell;
use super::form_dialog::{FormDialog, FormEvent, FormTest};
use crate::ui::popup;

/// The dialog open, with the subscription that hears what it asks.
pub(super) struct OpenForm {
    purpose: Purpose,
    dialog: Entity<FormDialog>,
    _subscription: Subscription,
}

/// What the dialog's values are for.
enum Purpose {
    /// A new project of this kind.
    Create(&'static str),
    /// The project of this machine at this path.
    Edit(PathBuf),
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
        self.open_form(form, kind, Purpose::Create(kind), window, cx);
    }

    /// Open the dialog that edits the project at `ix`, filled in with what it was made
    /// from; a toast says why when it cannot be.
    pub(crate) fn open_edit_form(&mut self, ix: usize, window: &mut Window, cx: &mut Context<Self>) {
        let opened = {
            let ide = self.ide.read();
            let Some(project) = ide.projects().get(ix) else {
                return;
            };
            let kind = ide.plugins().by_kind(project.kind()).map(|plugin| plugin.kind());
            ide.edit_form(ix).map(|form| (form, kind, project.path().to_path_buf()))
        };
        match opened {
            Ok((form, Some(kind), path)) => self.open_form(form, kind, Purpose::Edit(path), window, cx),
            Ok((_, None, _)) => {}
            Err(error) => self.show_error("Cannot edit the project", &format!("{error:#}"), cx),
        }
    }

    /// Open the dialog of `form`, which the plugin of `kind` tries, its values for `purpose`.
    fn open_form(&mut self, form: Form, kind: &'static str, purpose: Purpose, window: &mut Window, cx: &mut Context<Self>) {
        let ide = self.ide.clone();
        let test: FormTest = Rc::new(move |values: &FormValues| match ide.read().plugins().by_kind(kind) {
            Some(plugin) => plugin.test_form(values),
            None => Box::pin(async move { anyhow::bail!("code-code has no plugin for {kind} projects") }),
        });
        let dialog = cx.new(|cx| FormDialog::new(form, test, window, cx));
        let subscription = cx.subscribe_in(&dialog, window, |this, _, event: &FormEvent, window, cx| match event {
            FormEvent::Submit(values) => this.submit_form(values, window, cx),
            FormEvent::Dismissed => this.close_form(cx),
        });
        dialog.update(cx, |dialog, cx| dialog.focus(window, cx));
        self.form = Some(OpenForm { purpose, dialog, _subscription: subscription });
        cx.notify();
    }

    /// Add or change the project the open dialog describes, and close the dialog; it
    /// stays open, saying why, when that fails.
    fn submit_form(&mut self, values: &FormValues, window: &mut Window, cx: &mut Context<Self>) {
        let Some(open) = &self.form else {
            return;
        };
        let done = match &open.purpose {
            Purpose::Create(kind) => self.ide.update(|ide| ide.create_project(kind, values).map(|_| ())),
            Purpose::Edit(path) => self.ide.update(|ide| {
                let ix = ide.projects().iter().position(|project| !project.is_remote() && project.path() == path.as_path());
                let ix = ix.ok_or_else(|| anyhow::anyhow!("The project was removed"))?;
                ide.edit_project(ix, values)
            }),
        };
        match done {
            Ok(()) => {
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
