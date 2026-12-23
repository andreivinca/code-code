//! Projects a plugin makes from a form rather than from files (a SQL server), on this
//! machine or on a machine added here, which makes them there: the forms, trying what
//! was typed, making the project, and changing it with the same form.

use std::future::ready;
use std::path::Path;

use super::{Ide, Opened, ProjectEntry};
use crate::handle::WorkspaceHandle;
use crate::machine_name::{HERE, elsewhere};
use crate::plugin::ProjectMaker;
use crate::plugin::view::{Form, FormValues};
use crate::runtime::LocalFuture;

impl Ide {
    /// The kinds of project made from a form on `machine` (this one for `None`), with
    /// their forms; another machine's once it said them.
    pub fn creation_forms(&self, machine: Option<&str>) -> Vec<(String, Form)> {
        match self.maker_of(machine) {
            None => self.plugins.creation_forms().into_iter().map(|(kind, form)| (kind.to_string(), form)).collect(),
            Some(name) => self.machine(name).map(|machine| machine.creation_forms()).unwrap_or_default(),
        }
    }

    /// Try `values` of the creation form of `kind` on `machine` (this one for `None`):
    /// connect to a SQL server from there, say. The answer says what was found.
    pub fn test_form(&self, machine: Option<&str>, kind: &str, values: &FormValues) -> LocalFuture<anyhow::Result<String>> {
        match self.maker_of(machine) {
            None => match self.maker(kind) {
                Ok(maker) => maker.test_form(values),
                Err(error) => failed(error),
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
        let Some(name) = self.maker_of(machine) else {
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
        let maker = self.maker(kind)?;
        maker.creation_form().ensure_required(values)?;
        let path = maker.create(values)?;
        self.add_project(path)
    }

    /// The engine that makes projects on `machine` (this one for `None`), by its machine's
    /// name; `None` for this engine itself.
    fn maker_of<'a>(&self, machine: Option<&'a str>) -> Option<&'a str> {
        machine.or(self.core().map(|_| HERE))
    }

    /// What makes this machine's projects of `kind`, which are made from a form.
    fn maker(&self, kind: &str) -> anyhow::Result<&dyn ProjectMaker> {
        self.plugins.of_kind(kind)?.maker().ok_or_else(|| anyhow::anyhow!("{kind} projects are opened, not created"))
    }

    /// Whether the project at `ix` is made from a form, which the same form changes
    /// ([`Self::edit_form`], [`Self::edit_project`]); on its machine, for a project of
    /// another one.
    pub fn is_editable(&self, ix: usize) -> bool {
        let Some(project) = self.projects.get(ix) else {
            return false;
        };
        match project.remote() {
            Some(remote) => self.creation_forms(elsewhere(remote.location()).as_deref()).iter().any(|(kind, _)| kind == project.kind()),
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
        let (maker, path) = self.editable_project(ix)?;
        maker.edit_form(path)
    }

    /// Change the project at `ix` to the `values` of its edit form, and open it again
    /// with them; its open tabs close. A project of another machine changes and opens
    /// again there, then connects again, its threads' workspaces too.
    pub fn edit_project(&mut self, ix: usize, values: &FormValues) -> LocalFuture<anyhow::Result<()>> {
        let Some(remote) = self.projects.get(ix).and_then(ProjectEntry::remote) else {
            return Box::pin(ready(self.edit_local_project(ix, values)));
        };
        let (editing, project) = (remote.edit(values.clone()), self.projects[ix].reference());
        let this = self.this.clone();
        Box::pin(async move {
            editing.await?;
            this.update(|ide| {
                let Ok(ix) = ide.index_of(&project) else {
                    return;
                };
                for workspace in ide.projects[ix].handles(ide.frontend) {
                    if let WorkspaceHandle::Remote(remote) = workspace {
                        remote.connect();
                    }
                }
            })
        })
    }

    /// Change the project of this machine at `ix` to the `values` of its edit form, and
    /// open it again with them, for the threads working in a model of their own too; its
    /// open tabs close.
    pub fn edit_local_project(&mut self, ix: usize, values: &FormValues) -> anyhow::Result<()> {
        let (maker, path) = self.editable_project(ix)?;
        maker.edit_form(path)?.ensure_required(values)?;
        maker.edit(path, values)?;
        self.open_again(ix)?;
        self.persist();
        self.changed();
        Ok(())
    }

    /// What made the project at `ix`, and its path, when it is one of this machine made
    /// from a form.
    fn editable_project(&self, ix: usize) -> anyhow::Result<(&dyn ProjectMaker, &Path)> {
        let project = self.projects.get(ix).ok_or_else(|| anyhow::anyhow!("No project {ix}"))?;
        anyhow::ensure!(!project.is_remote(), "{} is a project of another machine", project.name);
        let maker = self.plugins.of_kind(&project.kind)?.maker();
        let maker = maker.ok_or_else(|| anyhow::anyhow!("{} is not made from a form, so it is not edited", project.name))?;
        Ok((maker, &project.path))
    }
}

/// A future that fails with `error` at once.
fn failed<T: 'static>(error: anyhow::Error) -> LocalFuture<anyhow::Result<T>> {
    Box::pin(ready(Err(error)))
}

fn no_machine(name: &str) -> anyhow::Error {
    anyhow::anyhow!("No machine {name} is added")
}

#[cfg(test)]
mod tests {
    use crate::ide::thread_workspaces::OwnWorkspace;
    use crate::ide::{Ide, RemoteDestination, WorkspaceKey};
    use crate::plugin::Plugins;
    use crate::plugin::remote::RemoteProject;
    use crate::plugin::view::FormValues;
    use crate::runtime;
    use crate::testing::RemoteStub;

    #[test]
    fn a_project_changed_on_its_machine_connects_again_with_its_threads_workspaces() {
        let ide = Ide::in_memory(Plugins::new(Vec::new(), Vec::new()));
        let (original, thread) = (RemoteStub::new("workpc"), RemoteStub::new("workpc"));
        ide.update(|ide| {
            let project = RemoteProject { workspace: original.clone(), ..RemoteStub::project("workpc", "/srv/crm") };
            ide.add_remote_projects("remote", vec![project]).unwrap();
            let key = WorkspaceKey::Remote(RemoteDestination::Instance("t1".into()));
            ide.projects[0].registry.insert_child(key, OwnWorkspace::Remote(thread.clone()));
        });
        let before = (original.connects(), thread.connects());

        let editing = ide.update(|ide| ide.edit_project(0, &FormValues::new()));
        runtime::block_on(editing).unwrap();

        assert_eq!((original.connects(), thread.connects()), (before.0 + 1, before.1 + 1));
    }
}
