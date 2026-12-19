//! The other machines added to the engine: the list of them, whose Lead shows, and
//! keeping the project list in step with the projects each has open and the
//! machines each added.

use std::rc::Rc;

use smol::channel::Receiver;

use super::{Ide, MachineEntry, ProjectEntry};
use crate::events::Events;
use crate::paths::same_path;
use crate::plugin::Plugins;
use crate::plugin::remote::{AgentTools, Found, RemoteMachine, RemotePlugin, RemoteProject, is_within, reached_through, through_all};
use crate::runtime::{self, Model, WeakModel};
use crate::state::{SavedRemote, is_under};

impl Ide {
    /// Show the Lead of the machine added as `machine` in the Lead panel (this
    /// machine's for `None`), connecting to it, and the panel when it is hidden;
    /// remembered. When the project shown is neither on that machine nor on one reached
    /// through it, the first project there shows instead.
    pub fn show_lead(&mut self, machine: Option<&str>) -> anyhow::Result<()> {
        self.select_lead_machine(machine)?;
        self.set_lead_panel_visible(true);
        Ok(())
    }

    /// Navigate the Projects tree without changing the Lead panel's visibility.
    pub fn select_lead_machine(&mut self, machine: Option<&str>) -> anyhow::Result<()> {
        if let Some(name) = machine {
            anyhow::ensure!(self.machine(name).is_some(), "No machine {name} is added");
        }
        self.set_lead_machine(machine.map(str::to_string));
        self.show_project_on(machine)
    }

    /// Show the first project listed on `machine` (this one for `None`), unless the
    /// project shown is on it or on a machine reached through it already (the Projects
    /// panel still lists it), or none is.
    fn show_project_on(&mut self, machine: Option<&str>) -> anyhow::Result<()> {
        let location = |project: &ProjectEntry| project.remote().map(|remote| remote.location());
        let is_on_machine = |project: &ProjectEntry| location(project).as_deref() == machine;
        if self.active.is_some_and(|ix| is_under(location(&self.projects[ix]).as_deref(), machine)) {
            return Ok(());
        }
        match self.projects.iter().position(is_on_machine) {
            Some(ix) => self.activate(ix),
            None => Ok(()),
        }
    }

    /// Show the Lead of `machine`, one added (this machine's for `None`), and remember it.
    fn set_lead_machine(&mut self, machine: Option<String>) {
        {
            let mut state = self.state.borrow_mut();
            state.lead_machine = machine;
            state.save_or_report(&self.events);
        }
        self.connect_shown();
        self.changed();
    }

    /// The other machines added, in the order they were added.
    pub fn machines(&self) -> &[MachineEntry] {
        &self.machines
    }

    /// The machine added as `name`.
    pub fn machine(&self, name: &str) -> Option<&Rc<dyn RemoteMachine>> {
        self.machine_entry(name).map(|entry| &entry.machine)
    }

    /// The entry of the machine added as `name`.
    pub(super) fn machine_entry(&self, name: &str) -> Option<&MachineEntry> {
        self.machines.iter().find(|entry| entry.name() == name)
    }

    /// The machine whose Lead the Lead panel shows; `None` for this one.
    pub fn lead_machine(&self) -> Option<&Rc<dyn RemoteMachine>> {
        self.state.borrow().lead_machine.as_deref().and_then(|name| self.machine(name))
    }

    /// Connect to the machine whose Lead shows: to the machine it is reached through
    /// while it is not known yet, which then says which machines it added.
    pub(super) fn connect_shown(&self) {
        let Some(lead) = self.state.borrow().lead_machine.clone() else {
            return;
        };
        let Some(machine) = self.machine(&lead) else {
            let known = through_all(&lead).find_map(|name| self.machine(name));
            if let Some(machine) = known {
                machine.connect();
            }
            return;
        };
        machine.connect();
    }

    /// Let the remote plugins serve this engine's projects to others; `tools` runs the
    /// MCP tools they call. Fails at the first plugin that cannot.
    pub fn serve_remotes(ide: &Model<Ide>, tools: Rc<dyn AgentTools>) -> anyhow::Result<()> {
        let this = ide.read();
        this.plugins.remotes().iter().try_for_each(|plugin| plugin.serve(ide, tools.clone()))
    }

    /// Add `projects`, which remote plugin `plugin` found, to the list (those not
    /// there yet) and show the first.
    pub fn add_remote_projects(&mut self, plugin: &str, projects: Vec<RemoteProject>) -> anyhow::Result<()> {
        let listed: Vec<usize> = projects.into_iter().map(|project| self.list_remote(plugin, project)).collect();
        match listed.first() {
            Some(&ix) => self.activate(ix),
            None => Ok(()),
        }
    }

    /// Add what remote plugin `plugin` found: a machine, whose projects and Lead show
    /// from now on, or projects of a machine added, the first of which shows.
    pub fn add_found(&mut self, plugin: &str, found: Found) -> anyhow::Result<()> {
        match found {
            Found::Machine(machine) => {
                self.add_machine(plugin, machine);
                Ok(())
            }
            Found::Projects(projects) => self.add_remote_projects(plugin, projects),
        }
    }

    /// Add `machine` of remote plugin `plugin`, unless one of its name is there, and
    /// show its Lead.
    pub fn add_machine(&mut self, plugin: &str, machine: Rc<dyn RemoteMachine>) {
        let name = machine.name();
        if self.machine(&name).is_none() {
            self.take_machine(plugin, machine);
            self.persist();
        }
        self.set_lead_machine(Some(name));
    }

    /// Remove the machine added as `name`, with the machines it added, and their projects
    /// from the list; they go on there. Showing its Lead, the Lead panel shows this
    /// machine's instead.
    pub fn remove_machine(&mut self, name: &str) -> anyhow::Result<()> {
        anyhow::ensure!(self.machine(name).is_some(), "No machine {name} is added");
        anyhow::ensure!(reached_through(name).is_none(), "{name} was added by another machine; remove it there");
        self.drop_machine(name);
        let lead = self.state.borrow().lead_machine.clone();
        if lead.is_some_and(|lead| is_within(&lead, name)) {
            self.state.borrow_mut().lead_machine = None;
        }
        self.state.borrow_mut().projects_view.expanded.retain(|expanded| !is_within(expanded, name));
        self.persist();
        self.changed();
        Ok(())
    }

    /// Take `machine` of remote plugin `plugin` into the list, following its projects
    /// and the machines it added.
    fn take_machine(&mut self, plugin: &str, machine: Rc<dyn RemoteMachine>) {
        follow_machine(self.this.clone(), &machine);
        self.machines.push(MachineEntry { plugin: plugin.to_string(), machine });
    }

    /// Take machine `name` out of the list, with the machines reached through it and
    /// the projects of them all, disconnecting from them.
    fn drop_machine(&mut self, name: &str) {
        let (gone, kept): (Vec<MachineEntry>, Vec<MachineEntry>) = std::mem::take(&mut self.machines).into_iter().partition(|entry| is_within(&entry.name(), name));
        self.machines = kept;
        for entry in gone {
            entry.machine.disconnect();
            let on_it: Vec<usize> = self.projects_on(&entry.name()).collect();
            for ix in on_it.into_iter().rev() {
                self.detach_project(ix);
            }
        }
    }

    /// Machine `through` has added `machines` now: take in those not in the list yet,
    /// and drop those it removed.
    fn sync_machines_of(&mut self, through: &str, machines: Vec<Rc<dyn RemoteMachine>>) {
        let Some(plugin) = self.machine_entry(through).map(|entry| entry.plugin.clone()) else {
            return;
        };
        let removed: Vec<String> = self
            .machines
            .iter()
            .map(MachineEntry::name)
            .filter(|name| reached_through(name) == Some(through) && !machines.iter().any(|machine| machine.name() == *name))
            .collect();
        for name in removed {
            self.drop_machine(&name);
        }
        for machine in machines {
            if self.machine(&machine.name()).is_none() {
                self.take_machine(&plugin, machine);
            }
        }
        self.connect_shown();
        self.changed();
    }

    /// The indexes of the projects of machine `name`.
    fn projects_on<'a>(&'a self, name: &'a str) -> impl Iterator<Item = usize> + 'a {
        self.projects.iter().enumerate().filter(move |(_, p)| p.remote().is_some_and(|remote| remote.location() == name)).map(|(ix, _)| ix)
    }

    /// Machine `name` has `projects` open now: list those not listed yet, and take
    /// those it closed out of the list.
    fn sync_projects_of(&mut self, name: &str, projects: Vec<RemoteProject>) {
        let Some(plugin) = self.machine_entry(name).map(|entry| entry.plugin.clone()) else {
            return;
        };
        let open = |p: &ProjectEntry| projects.iter().any(|project| same_path(&project.info.path, &p.path));
        let closed: Vec<usize> = self.projects_on(name).filter(|&ix| !open(&self.projects[ix])).collect();
        for ix in closed.into_iter().rev() {
            self.detach_project(ix);
        }
        for project in projects {
            self.list_remote(&plugin, project);
        }
        self.persist();
        self.changed();
    }

    /// The index of `project` of remote plugin `plugin` in the list, added at the end
    /// when it is not there.
    fn list_remote(&mut self, plugin: &str, project: RemoteProject) -> usize {
        let location = project.workspace.location();
        let listed = |p: &ProjectEntry| p.remote().is_some_and(|r| r.location() == location) && same_path(&p.path, &project.info.path);
        match self.projects.iter().position(listed) {
            Some(ix) => ix,
            None => {
                self.projects.push(ProjectEntry::from_remote(plugin, project));
                self.projects.len() - 1
            }
        }
    }
}

/// Follow `machine`: its projects and the machines it added.
pub(super) fn follow_machine(ide: WeakModel<Ide>, machine: &Rc<dyn RemoteMachine>) {
    follow_projects(ide.clone(), machine);
    follow_machines(ide, machine);
}

/// Keep the list in step with the projects `machine` has open, for as long as the
/// engine and the machine are there.
fn follow_projects(ide: WeakModel<Ide>, machine: &Rc<dyn RemoteMachine>) {
    follow(ide, machine.name(), machine.projects(), Ide::sync_projects_of);
}

/// Keep the list of machines in step with those `machine` added, for as long as the
/// engine and the machine are there.
fn follow_machines(ide: WeakModel<Ide>, machine: &Rc<dyn RemoteMachine>) {
    follow(ide, machine.name(), machine.machines(), Ide::sync_machines_of);
}

/// Hand the engine each list `updates` gives of machine `name`, with `apply`, until
/// the engine is gone or the machine gives no more.
fn follow<T: 'static>(ide: WeakModel<Ide>, name: String, updates: Receiver<T>, apply: fn(&mut Ide, &str, T)) {
    runtime::spawn(async move {
        while let Ok(update) = updates.recv().await {
            let Some(ide) = ide.upgrade() else {
                break;
            };
            ide.update(|ide| apply(ide, &name, update));
        }
    })
    .detach();
}

/// The machine `saved`, unless its plugin is gone or cannot read what it saved.
pub(super) fn restore_machine(plugins: &Plugins, saved: &SavedRemote, events: &Events) -> anyhow::Result<MachineEntry> {
    let machine = saved_by(plugins, saved)?.restore_machine(&saved.data, events)?;
    Ok(MachineEntry { plugin: saved.plugin.clone(), machine })
}

/// The entry of a remote project as `saved`, unless its plugin is gone or cannot
/// read what it saved.
pub(super) fn restore_remote(plugins: &Plugins, saved: &SavedRemote, events: &Events) -> anyhow::Result<ProjectEntry> {
    let project = saved_by(plugins, saved)?.restore(&saved.data, events)?;
    Ok(ProjectEntry::from_remote(&saved.plugin, project))
}

/// The remote plugin that saved `saved`.
fn saved_by<'a>(plugins: &'a Plugins, saved: &SavedRemote) -> anyhow::Result<&'a dyn RemotePlugin> {
    plugins.remotes().by_kind(&saved.plugin).ok_or_else(|| anyhow::anyhow!("This code-code has no {} plugin", saved.plugin))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn back_from_a_remote_preserves_lead_visibility() {
        let ide = Ide::in_memory(Plugins::new(Vec::new(), Vec::new()));
        ide.update(|ide| {
            for visible in [false, true] {
                ide.state.borrow_mut().lead_machine = Some("remote".into());
                ide.set_lead_panel_visible(visible);
                ide.select_lead_machine(None).unwrap();
                assert!(ide.state.borrow().lead_machine.is_none());
                assert_eq!(ide.lead_panel_visible(), visible);
            }
            ide.set_lead_panel_visible(false);
            ide.show_lead(None).unwrap();
            assert!(ide.lead_panel_visible());
        });
    }
}
