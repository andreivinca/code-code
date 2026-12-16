//! Projects a plugin makes from a form rather than from files (a SQL server), on this
//! machine or on a machine added here, which makes them there: the forms, trying what
//! was typed, making the project, and changing it with the same form.

use std::future::ready;
use std::path::Path;

use super::{Ide, Opened, ProjectEntry};
use crate::plugin::ProjectPlugin;
use crate::plugin::remote::LocalFuture;
use crate::plugin::view::{Form, FormValues};
use crate::workspace::Workspace;

impl Ide {
    /// The kinds of project made from a form on `machine` (this one for `None`), with
    /// their forms; another machine's once it said them.
    pub fn creation_forms(&self, machine: Option<&str>) -> Vec<(String, Form)> {
        match machine {
            None => self.plugins.creation_forms().into_iter().map(|(kind, form)| (kind.to_string(), form)).collect(),
            Some(name) => self.machine(name).map(|machine| machine.creation_forms()).unwrap_or_default(),
        }
    }

    /// Try `values` of the creation form of `kind` on `machine` (this one for `None`):
    /// connect to a SQL server from there, say. The answer says what was found.
    pub fn test_form(&self, machine: Option<&str>, kind: &str, values: &FormValues) -> LocalFuture<anyhow::Result<String>> {
        match machine {
            None => match self.plugins.by_kind(kind) {
                Some(plugin) => plugin.test_form(values),
                None => failed(no_plugin(kind)),
            },
            Some(name) => match self.machine(name) {
                Some(machine) => machine.test_form(kind.to_string(), values.clone()),
                None => failed(no_machine(name)),
            },
        }
    }

    /// Make a project of `kind` on `machine` (this one for `None`) from `values` of its
    /// creation form, add it and show it.
    pub fn create_project(&mut self, machine: Option<&str>, kind: &str, values: &FormValues) -> LocalFuture<anyhow::Result<()>> {
        let Some(name) = machine else {
            return Box::pin(ready(self.create_local_project(kind, values).map(|_| ())));
        };
        let Some(entry) = self.machine_entry(name) else {
            return failed(no_machine(name));
        };
        let (creating, plugin) = (entry.machine.create_project(kind.to_string(), values.clone()), entry.plugin.clone());
        let this = self.this.clone();
        Box::pin(async move {
            let project = creating.await?;
            this.update(|ide| ide.add_remote_projects(&plugin, vec![project]))?
        })
    }

    /// Make a project of this machine of plugin `kind` from the values of its creation
    /// form, add it and show it.
    pub fn create_local_project(&mut self, kind: &str, values: &FormValues) -> anyhow::Result<Opened> {
        let opened = self.add_created_project(kind, values)?;
        self.activate(opened.index)?;
        Ok(opened)
    }

    /// Make a project of this machine of plugin `kind` from the values of its creation
    /// form, and add it; the project shown stays.
    pub fn add_created_project(&mut self, kind: &str, values: &FormValues) -> anyhow::Result<Opened> {
        let plugin = self.plugins.by_kind(kind).ok_or_else(|| no_plugin(kind))?;
        let form = plugin.creation_form().ok_or_else(|| anyhow::anyhow!("{kind} projects are opened, not created"))?;
        ensure_required(&form, values)?;
        let path = plugin.create(values)?;
        self.add_project(path)
    }

    /// Whether the project at `ix` is made from a form, which the same form changes
    /// ([`Self::edit_form`], [`Self::edit_project`]); on its machine, for a project of
    /// another one.
    pub fn is_editable(&self, ix: usize) -> bool {
        let Some(project) = self.projects.get(ix) else {
            return false;
        };
        match project.machine() {
            Some(machine) => self.creation_forms(Some(&machine)).iter().any(|(kind, _)| kind == project.kind()),
            None => self.editable_project(ix).is_ok(),
        }
    }

    /// The form that changes the project at `ix`, filled in with what it was made from;
    /// asked of its machine, for a project of another one.
    pub fn edit_form(&self, ix: usize) -> LocalFuture<anyhow::Result<Form>> {
        match self.projects.get(ix).and_then(ProjectEntry::remote) {
            Some(remote) => remote.edit_form(),
            None => Box::pin(ready(self.local_edit_form(ix))),
        }
    }

    /// The form that changes the project of this machine at `ix`, filled in with what
    /// it was made from.
    pub fn local_edit_form(&self, ix: usize) -> anyhow::Result<Form> {
        let (plugin, path) = self.editable_project(ix)?;
        plugin.edit_form(path)
    }

    /// Change the project at `ix` to the `values` of its edit form, and open it again
    /// with them; its open tabs close. A project of another machine changes and opens
    /// again there, then connects again.
    pub fn edit_project(&mut self, ix: usize, values: &FormValues) -> LocalFuture<anyhow::Result<()>> {
        let Some(remote) = self.projects.get(ix).and_then(ProjectEntry::remote) else {
            return Box::pin(ready(self.edit_local_project(ix, values)));
        };
        let (editing, location, path) = (remote.edit(values.clone()), remote.location(), self.projects[ix].path.clone());
        let this = self.this.clone();
        Box::pin(async move {
            editing.await?;
            this.update(|ide| {
                if let Some(remote) = ide.project_at(Some(&location), &path).and_then(|ix| ide.projects[ix].remote()) {
                    remote.connect();
                }
            })
        })
    }

    /// Change the project of this machine at `ix` to the `values` of its edit form, and
    /// open it again with them; its open tabs close.
    pub fn edit_local_project(&mut self, ix: usize, values: &FormValues) -> anyhow::Result<()> {
        let (plugin, path) = self.editable_project(ix)?;
        ensure_required(&plugin.edit_form(path)?, values)?;
        plugin.edit(path, values)?;
        let opened = self.plugins.open(&self.projects[ix].path, &self.projects[ix].kind)?;
        if let Some(workspace) = self.projects[ix].workspace.take() {
            workspace.update(Workspace::shutdown);
        }
        self.attach(ix, opened);
        self.persist();
        self.changed();
        Ok(())
    }

    /// The plugin and the path of the project at `ix`, when it is one of this machine
    /// made from a form.
    fn editable_project(&self, ix: usize) -> anyhow::Result<(&dyn ProjectPlugin, &Path)> {
        let project = self.projects.get(ix).ok_or_else(|| anyhow::anyhow!("No project {ix}"))?;
        anyhow::ensure!(!project.is_remote(), "{} is a project of another machine", project.name);
        let plugin = self.plugins.by_kind(&project.kind).filter(|plugin| plugin.creation_form().is_some());
        let plugin = plugin.ok_or_else(|| anyhow::anyhow!("{} is not made from a form, so it is not edited", project.name))?;
        Ok((plugin, &project.path))
    }
}

/// Fail, naming the field, when a required field of `form` that `values` show is empty.
fn ensure_required(form: &Form, values: &FormValues) -> anyhow::Result<()> {
    for field in form.fields.iter().filter(|field| field.required) {
        let shown = field.shown_when.as_ref().is_none_or(|(other, value)| values.get(other) == Some(value));
        anyhow::ensure!(!shown || values.get(&field.id).is_some_and(|value| !value.trim().is_empty()), "{} is required", field.label);
    }
    Ok(())
}

/// A future that fails with `error` at once.
fn failed<T: 'static>(error: anyhow::Error) -> LocalFuture<anyhow::Result<T>> {
    Box::pin(ready(Err(error)))
}

fn no_plugin(kind: &str) -> anyhow::Error {
    anyhow::anyhow!("code-code has no plugin for {kind} projects")
}

fn no_machine(name: &str) -> anyhow::Error {
    anyhow::anyhow!("No machine {name} is added")
}
