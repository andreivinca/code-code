//! Adding a project its plugin makes from a form rather than from files (a SQL server),
//! on this machine or on one added here, and editing such a project.

use std::rc::Rc;

use code_code_core::plugin::view::{Form, FormValues};
use code_code_core::runtime::LocalFuture;
use gpui_kit::*;

use super::Purpose;
use super::dialog::{FormDialog, FormTest};
use crate::shell::Shell;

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
        let (asking, kind, generation) = {
            let ide = self.ide.read();
            let Some(project) = ide.projects().get(ix) else {
                return;
            };
            (ide.edit_form(ix), project.kind().to_string(), project.generation())
        };
        cx.spawn_in(window, async move |this, cx| {
            let form = asking.await;
            let _ = this.update_in(cx, |this, window, cx| match form {
                Ok(form) => {
                    let machine = {
                        let ide = this.ide.read();
                        let Ok(ix) = ide.project_by_generation(generation) else {
                            return;
                        };
                        ide.projects()[ix].machine()
                    };
                    let test = this.form_test(machine, kind);
                    this.open_form(form, test, Purpose::Edit { generation }, window, cx);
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

    /// Close `dialog` once `done` added or changed the project it describes, on its
    /// machine; it stays open, saying why, when that fails.
    pub(super) fn finish_project(&mut self, dialog: &Entity<FormDialog>, done: LocalFuture<anyhow::Result<()>>, window: &mut Window, cx: &mut Context<Self>) {
        let dialog = dialog.clone();
        cx.spawn_in(window, async move |this, cx| {
            let done = done.await;
            let _ = this.update_in(cx, |this, window, cx| match done {
                Ok(()) => {
                    this.close_if_open(Some(&dialog), cx);
                    this.sync(window, cx);
                }
                Err(error) => dialog.update(cx, |dialog, cx| dialog.show_error(format!("{error:#}"), cx)),
            });
        })
        .detach();
    }
}
