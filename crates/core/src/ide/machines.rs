//! The other machines added to the engine: the list of them, whose Lead shows, and
//! keeping the project list in step with the projects each has open and the
//! machines each added.

use std::future::ready;
use std::rc::Rc;

use smol::channel::Receiver;

use super::attached::is_core;
use super::{Ide, MachineEntry, ProjectEntry};
use crate::core_seat::CoreSeat;
use crate::events::{Event, Events};
use crate::paths::same_path;
use crate::plugin::Plugins;
use crate::plugin::remote::{AgentTools, Dismissal, Found, MachineChange, MachineLoad, RemoteMachine, RemotePlugin, RemoteProject};
use crate::machine_name::{added_by, elsewhere, is_under, is_within, own_name, reached_through, renamed, through_all};
use crate::runtime::{self, LocalFuture, Model, WeakModel};
use crate::state::SavedRemote;

impl Ide {
    /// Show the Lead of the machine added as `machine` in the Lead panel (this
    /// machine's for `None`), connecting to it, and the panel when it is hidden;
    /// remembered. When the project shown is neither on that machine nor on one reached
    /// through it, the first project there shows instead.
    pub fn show_lead(&mut self, machine: Option<&str>) -> anyhow::Result<()> {
        self.select_lead_machine(machine)?;
        self.change_window(|window| window.set_lead_panel_visible(true));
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
        if self.active().is_some_and(|ix| is_under(self.projects[ix].machine().as_deref(), machine)) {
            return Ok(());
        }
        match self.projects.iter().position(|project| project.is_on(machine)) {
            Some(ix) => self.activate(ix),
            None => Ok(()),
        }
    }

    /// Show the Lead of `machine`, one added (this machine's for `None`), and remember it.
    fn set_lead_machine(&mut self, machine: Option<String>) {
        {
            let mut state = self.state.borrow_mut();
            state.window.lead_machine = machine;
            state.save_or_report(&self.events);
        }
        self.connect_shown();
        self.changed();
    }

    /// The other machines added, in the order they were added.
    pub fn machines(&self) -> &[MachineEntry] {
        &self.machines
    }

    /// The machine added as `name`; this one's own engine by the name
    /// [`HERE`](crate::machine_name::HERE), when this one shows it.
    pub fn machine(&self, name: &str) -> Option<&Rc<dyn RemoteMachine>> {
        self.machine_entry(name).map(|entry| &entry.machine)
    }

    /// The entry of the machine added as `name`.
    pub(super) fn machine_entry(&self, name: &str) -> Option<&MachineEntry> {
        if is_core(name) {
            return self.core.as_ref().map(|attached| &attached.entry);
        }
        self.machines.iter().find(|entry| entry.name() == name)
    }

    /// The machine whose Lead the Lead panel shows; `None` for this one.
    pub fn lead_machine(&self) -> Option<&Rc<dyn RemoteMachine>> {
        self.window().lead_machine.as_deref().and_then(|name| self.machine(name))
    }

    /// Connect to the machine whose Lead shows: to the machine it is reached through
    /// while it is not known yet, which then says which machines it added.
    pub(super) fn connect_shown(&self) {
        let Some(lead) = self.window().lead_machine.clone() else {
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

    /// How busy the machine this engine runs on is now, as the first remote plugin that
    /// can measure it finds; `None` when none can.
    pub fn measure_load(&self) -> LocalFuture<Option<MachineLoad>> {
        let measures: Vec<_> = self.plugins.remotes().iter().map(|plugin| plugin.measure_load()).collect();
        Box::pin(async move {
            for measure in measures {
                if let Some(load) = measure.await {
                    return Some(load);
                }
            }
            None
        })
    }

    /// Let the remote plugins serve this engine's projects to others; `tools` runs the
    /// MCP tools they call, and `seat` makes it this machine's core. Fails at the first
    /// plugin that cannot.
    pub fn serve_remotes(ide: &Model<Ide>, tools: Rc<dyn AgentTools>, seat: &CoreSeat) -> anyhow::Result<()> {
        let this = ide.read();
        this.plugins.remotes().iter().try_for_each(|plugin| plugin.serve(ide, tools.clone(), seat))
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
    /// from now on, a machine edited, in place of what it was, or projects of a machine
    /// added, the first of which shows.
    pub fn add_found(&mut self, plugin: &str, found: Found) -> anyhow::Result<()> {
        match found {
            Found::Machine(machine) => {
                self.add_machine(plugin, machine);
                Ok(())
            }
            Found::Edited { was, machine } => self.edit_machine(plugin, &was, machine),
            Found::Projects(projects) => self.add_remote_projects(plugin, projects),
        }
    }

    /// Add `machine` of remote plugin `plugin`, unless one of its name is there, and
    /// show its Lead.
    pub fn add_machine(&mut self, plugin: &str, machine: Rc<dyn RemoteMachine>) {
        let name = machine.name();
        self.list_machine(plugin, machine);
        self.set_lead_machine(Some(name));
    }

    /// Add `machine` of remote plugin `plugin`, unless one of its name is there; what
    /// shows stays.
    fn list_machine(&mut self, plugin: &str, machine: Rc<dyn RemoteMachine>) {
        if self.machine(&machine.name()).is_none() {
            self.tell_core_machines(MachineChange::Add { plugin: plugin.to_string(), saved: machine.saved() });
            self.take_machine(plugin, machine, self.machines.len());
            self.persist();
            self.changed();
        }
    }

    /// Change the machines added as a UI attached to this engine asks; what shows stays.
    pub fn change_machines(&mut self, change: MachineChange) -> anyhow::Result<()> {
        match change {
            MachineChange::Add { plugin, saved } => {
                let MachineEntry { plugin, machine } = restore_machine(&self.plugins, &SavedRemote { plugin, data: saved }, &self.events)?;
                self.list_machine(&plugin, machine);
                Ok(())
            }
            MachineChange::Edit { was, plugin, saved } => {
                let saved = SavedRemote { plugin, data: saved };
                let machine = saved_by(&self.plugins, &saved)?.restore_edited(&was, &saved.data, &self.events)?;
                self.edit_machine(&saved.plugin, &was, machine)
            }
            MachineChange::Remove { name } => self.remove_added_here(&name),
        }
    }

    /// Reach the machine added as `was` as `machine` of remote plugin `plugin` from now
    /// on: in its place in the list, expanded and its Lead shown as it was. Its projects
    /// and the machines it added are listed again once it says them. One another machine
    /// added was changed there already: the list here only keeps up.
    pub fn edit_machine(&mut self, plugin: &str, was: &str, machine: Rc<dyn RemoteMachine>) -> anyhow::Result<()> {
        let name = machine.name();
        if reached_through(was).is_none() {
            anyhow::ensure!(self.machine(was).is_some(), "No machine {was} is added");
            anyhow::ensure!(name == was || self.machine(&name).is_none(), "{name} is added already");
            self.tell_core_machines(MachineChange::Edit { was: was.to_string(), plugin: plugin.to_string(), saved: machine.saved() });
        }
        if name != was {
            if self.machine(&name).is_none() {
                let place = self.machines.iter().take_while(|entry| entry.name() != was).filter(|entry| !is_within(&entry.name(), was)).count();
                self.drop_machine(was);
                self.take_machine(plugin, machine.clone(), place);
            }
            self.move_tests(|_, machine| Some(renamed(machine, was, &name)));
            for expanded in &mut self.projects_view.expanded {
                *expanded = renamed(expanded, was, &name);
            }
            let mut state = self.state.borrow_mut();
            state.window.lead_machine = state.window.lead_machine.take().map(|lead| renamed(&lead, was, &name));
            state.window.test_machines = std::mem::take(&mut state.window.test_machines).iter().map(|machine| renamed(machine, was, &name)).collect();
        }
        machine.connect();
        self.persist();
        self.changed();
        Ok(())
    }

    /// Remove the machine added as `name`, with the machines it added, and their projects
    /// from the list; they go on there. One another machine added is removed from that
    /// machine, and from the list here once it was. Showing its Lead, the Lead panel shows
    /// that of the machine that added it instead.
    pub fn remove_machine(&mut self, name: &str) -> LocalFuture<anyhow::Result<()>> {
        let Some(through) = reached_through(name) else {
            return Box::pin(ready(self.remove_added_here(name)));
        };
        let (Some(adding), Some(_)) = (self.machine(through), self.machine(name)) else {
            return Box::pin(ready(Err(anyhow::anyhow!("No machine {name} is added"))));
        };
        let removing = adding.change_machines(MachineChange::Remove { name: own_name(name).to_string() });
        let (this, name) = (self.this.clone(), name.to_string());
        Box::pin(async move {
            removing.await?;
            this.update(|ide| ide.take_out_machine(&name))
        })
    }

    /// Remove the machine this one added as `name`, as [`Self::remove_machine`] says.
    fn remove_added_here(&mut self, name: &str) -> anyhow::Result<()> {
        anyhow::ensure!(self.machine(name).is_some(), "No machine {name} is added");
        anyhow::ensure!(reached_through(name).is_none(), "{name} was added by another machine; remove it there");
        self.tell_core_machines(MachineChange::Remove { name: name.to_string() });
        self.take_out_machine(name);
        Ok(())
    }

    /// Machine `name`, added here, removed this one from those that connect to it: take it
    /// out of the machines added, and tell the user.
    fn removed_by(&mut self, name: &str) {
        if reached_through(name).is_some() || self.machine(name).is_none() {
            return;
        }
        if let Some(core) = self.core() {
            let forgetting = core.change_machines(MachineChange::Remove { name: name.to_string() });
            // The core fails when it heard of it by a connection of its own first.
            runtime::spawn(async move { drop(forgetting.await) }).detach();
        }
        self.take_out_machine(name);
        self.events.emit(Event::Error { workspace: None, title: format!("{name} is no longer added"), message: Dismissal::Removed.reason(name) });
    }

    /// Take machine `name`, removed where it was added, out of what the window shows.
    fn take_out_machine(&mut self, name: &str) {
        self.drop_machine(name);
        self.leave_machine(name);
        self.leave_test_machines(|_, machine| is_within(machine, name));
        self.state.borrow_mut().window.test_machines.retain(|machine| !is_within(machine, name));
        self.persist();
        self.changed();
    }

    /// Disconnect from the machine added as `name`, and from those reached through it, until
    /// the user turns to it again: it stays in the list, collapsed. Showing its Lead, the
    /// Lead panel shows that of the machine that added it instead.
    pub fn disconnect_machine(&mut self, name: &str) -> anyhow::Result<()> {
        let disconnected: Vec<Rc<dyn RemoteMachine>> = self.machines.iter().filter(|entry| is_within(&entry.name(), name)).map(|entry| entry.machine.clone()).collect();
        anyhow::ensure!(!disconnected.is_empty(), "No machine {name} is added");
        self.leave_machine(name);
        for machine in disconnected {
            machine.disconnect();
        }
        self.persist();
        self.changed();
        Ok(())
    }

    /// Show nothing of machine `name`, nor of those reached through it, that would connect
    /// to them: they are collapsed, and the Lead shown is none of theirs.
    fn leave_machine(&mut self, name: &str) {
        self.projects_view.expanded.retain(|expanded| !is_within(expanded, name));
        let mut state = self.state.borrow_mut();
        if state.window.lead_machine.as_deref().is_some_and(|lead| is_within(lead, name)) {
            state.window.lead_machine = reached_through(name).map(str::to_string);
        }
    }

    /// Take `machine` of remote plugin `plugin` into the list, at index `place`, following
    /// its projects and the machines it added.
    fn take_machine(&mut self, plugin: &str, machine: Rc<dyn RemoteMachine>, place: usize) {
        follow_machine(self.this.clone(), &machine);
        self.machines.insert(place, MachineEntry { plugin: plugin.to_string(), machine });
    }

    /// Take machine `name` out of the list, with the machines reached through it and
    /// the projects of them all, disconnecting from them.
    fn drop_machine(&mut self, name: &str) {
        let (gone, kept): (Vec<MachineEntry>, Vec<MachineEntry>) = std::mem::take(&mut self.machines).into_iter().partition(|entry| is_within(&entry.name(), name));
        self.machines = kept;
        for entry in gone {
            entry.machine.forget();
            self.unfollow_machine(&entry.name());
            let on_it: Vec<usize> = self.projects_on(&entry.name()).collect();
            for ix in on_it.into_iter().rev() {
                self.detach_project(ix);
            }
        }
    }

    /// Machine `through` has added `machines` now: take in those not in the list yet,
    /// and drop those it removed. One listed again while expanded is connected to.
    fn sync_machines_of(&mut self, through: &str, machines: Vec<Rc<dyn RemoteMachine>>) {
        let Some(plugin) = self.machine_entry(through).map(|entry| entry.plugin.clone()) else {
            return;
        };
        let removed: Vec<String> = self
            .machines
            .iter()
            .map(MachineEntry::name)
            .filter(|name| added_by(name) == through && !machines.iter().any(|machine| machine.name() == *name))
            .collect();
        for name in removed {
            self.drop_machine(&name);
        }
        // One removed while this engine was not connected was not in the list.
        let is_listed = |name: &str| machines.iter().any(|machine| machine.name() == name);
        self.leave_test_machines(|_, chosen| std::iter::once(chosen).chain(through_all(chosen)).any(|name| added_by(name) == through && !is_listed(name)));
        for machine in machines {
            if self.machine(&machine.name()).is_none() {
                if self.projects_view.is_expanded(&machine.name()) {
                    machine.connect();
                }
                self.take_machine(&plugin, machine, self.machines.len());
            }
        }
        self.connect_shown();
        self.changed();
    }

    /// The indexes of the projects of machine `name`.
    fn projects_on<'a>(&'a self, name: &'a str) -> impl Iterator<Item = usize> + 'a {
        self.projects.iter().enumerate().filter(move |(_, p)| p.is_on(elsewhere(name.to_string()).as_deref())).map(|(ix, _)| ix)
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
        for project in projects.clone() {
            self.list_remote(&plugin, project);
        }
        if is_core(name) {
            self.follow_core_order(&projects);
            self.show_opening();
        }
        self.persist();
        self.changed();
    }

    /// The index of `project` of remote plugin `plugin` in the list, added at the end
    /// when it is not there; it is as its machine describes it now.
    fn list_remote(&mut self, plugin: &str, project: RemoteProject) -> usize {
        let machine = elsewhere(project.workspace.location());
        match self.projects.iter().position(|listed| listed.is(machine.as_deref(), &project.info.path)) {
            Some(ix) => {
                self.projects[ix].describe(project.info);
                ix
            }
            None => {
                self.projects.push(ProjectEntry::from_remote(plugin, project));
                self.projects.len() - 1
            }
        }
    }
}

/// Follow `machine`: its projects, the machines it added, and whether it removes this one.
pub(super) fn follow_machine(ide: WeakModel<Ide>, machine: &Rc<dyn RemoteMachine>) {
    follow_projects(ide.clone(), machine);
    follow_machines(ide.clone(), machine);
    follow(ide, machine.name(), machine.removals(), |ide, name, ()| ide.removed_by(name));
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
    use std::path::Path;

    use super::*;
    use crate::state::AppState;
    use crate::testing::RemoteStub;

    #[test]
    fn a_project_is_listed_and_saved_as_its_machine_describes_it_now() {
        let ide = Ide::in_memory(Plugins::new(Vec::new(), Vec::new()));
        let mut project = RemoteStub::project("box", "/srv/shop");
        ide.update(|ide| {
            ide.list_remote("remote", project.clone());
            project.info.name = "Shop prod".into();
            project.info.kind = "rust".into();
            ide.list_remote("remote", project.clone());
            assert_eq!(ide.projects().iter().map(ProjectEntry::info).collect::<Vec<_>>(), [project.info.clone()]);
            let saved = ide.projects()[0].saved();
            assert_eq!((saved.kind.as_str(), saved.remote.unwrap().data), ("rust", serde_json::to_value(&project.info).unwrap()));
        });
    }

    #[test]
    fn a_projects_tests_run_on_its_own_machine_after_a_restart_without_the_one_chosen() {
        let mut state = AppState::first();
        state.project_mut(Path::new("/srv/shop")).test_machine = Some("workpc/gone".into());
        let ide = Ide::in_memory_from(Plugins::new(Vec::new(), Vec::new()), state);
        assert_eq!(ide.read().state.borrow_mut().project_mut(Path::new("/srv/shop")).test_machine, None);
    }

    #[test]
    fn back_from_a_remote_preserves_lead_visibility() {
        let ide = Ide::in_memory(Plugins::new(Vec::new(), Vec::new()));
        ide.update(|ide| {
            for visible in [false, true] {
                ide.state.borrow_mut().window.lead_machine = Some("remote".into());
                ide.change_window(|window| window.set_lead_panel_visible(visible));
                ide.select_lead_machine(None).unwrap();
                assert!(ide.window().lead_machine.is_none());
                assert_eq!(ide.window().lead_panel_visible(), visible);
            }
            ide.change_window(|window| window.set_lead_panel_visible(false));
            ide.show_lead(None).unwrap();
            assert!(ide.window().lead_panel_visible());
        });
    }
}
