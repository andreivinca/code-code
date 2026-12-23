//! Adding a project its plugin makes from a form rather than from files (a SQL server), on
//! this machine or on one added here, and editing such a project.

use code_code_core::plugin::view;
use code_code_core::plugin::view::PluginFuture;

use super::App;
use crate::overlays::{Form, Overlay};

impl App {
    /// The form open over the panels.
    pub fn form(&mut self) -> Option<&mut Form> {
        match &mut self.overlay {
            Some(Overlay::Form(form)) => Some(form),
            _ => None,
        }
    }

    /// Open the form that adds a project of `kind` on `machine` (this one for `None`).
    pub(super) fn open_creation_form(&mut self, machine: Option<String>, kind: String) {
        let form = self.ide.read().creation_forms(machine.as_deref()).into_iter().find(|(form_kind, _)| *form_kind == kind);
        let Some((_, form)) = form else {
            return;
        };
        let (on, made) = (machine.clone(), kind.clone());
        let form = Form::new(form, move |app, values, serial| {
            let creating = app.ide.update(|ide| ide.create_project(on.as_deref(), &made, &values));
            app.finish_project(serial, creating);
        });
        self.open_project_form(form, machine, kind);
    }

    /// Open the form that edits the project at `ix`, filled in with what it was made from,
    /// once its machine gave it.
    pub(super) fn open_edit_form(&mut self, ix: usize) {
        let (asking, kind, generation) = {
            let ide = self.ide.read();
            let Some(project) = ide.projects().get(ix) else {
                return;
            };
            (ide.edit_form(ix), project.kind().to_string(), project.generation())
        };
        self.after(asking, move |app, form: anyhow::Result<view::Form>| {
            let form = match form {
                Ok(form) => form,
                Err(error) => return app.tell("Cannot edit the project", format!("{error:#}")),
            };
            let machine = {
                let ide = app.ide.read();
                let Ok(ix) = ide.project_by_generation(generation) else {
                    return;
                };
                ide.projects()[ix].machine()
            };
            let form = Form::new(form, move |app, values, serial| {
                let ix = app.ide.read().project_by_generation(generation);
                match ix {
                    Ok(ix) => {
                        let editing = app.ide.update(|ide| ide.edit_project(ix, &values));
                        app.finish_project(serial, editing);
                    }
                    Err(error) => app.finish_form(serial, Err(error)),
                }
            });
            app.open_project_form(form, machine, kind);
        });
    }

    /// Open `form`, whose values are tried as those of a project of `kind` on `machine`.
    fn open_project_form(&mut self, form: Form, machine: Option<String>, kind: String) {
        let form = form.tried_by(move |app, values| app.ide.read().test_form(machine.as_deref(), &kind, values));
        self.overlay = Some(Overlay::Form(Box::new(form)));
    }

    /// Close the form numbered `serial` once `done` added or changed the project it
    /// describes; it stays open, saying why, when that fails.
    fn finish_project(&mut self, serial: u64, done: PluginFuture<()>) {
        self.after(done, move |app, done| {
            app.finish_form(serial, done);
            app.sync();
        });
    }
}
