//! The machines that run the tests of those that reach them: any code-code becomes one when its
//! user, or that of a machine that reaches it, says so.

use std::future::ready;
use std::rc::Rc;
use std::time::Duration;

use super::Ide;
use crate::events::{Event, WorkspaceId};
use crate::machine_name::{THROUGH, through_all};
use crate::plugin::remote::{Connection, RemoteMachine};
use crate::runtime::{self, LocalFuture, Model};
use crate::state::{ProjectState, TestCommandChange};

/// How long a machine gets to be reached.
const REACHED_WITHIN: Duration = Duration::from_secs(120);

/// What a menu calls making a machine a test machine, or no longer one when it `is_one`.
pub fn test_machine_label(is_one: bool) -> &'static str {
    match is_one {
        true => "Stop Using as Test Machine",
        false => "Use as Test Machine",
    }
}

/// Have the projects whose tests run on a machine that says it is a test machine no longer run
/// them on their own, for as long as the engine is there; first those of one not added any more.
pub(super) fn watch(ide: &Model<Ide>) {
    let events = ide.read().events().subscribe();
    ide.update(|ide| ide.leave_test_machines(|ide, machine| ide.nearest(machine).is_err()));
    let ide = ide.downgrade();
    runtime::spawn(async move {
        while let Ok(event) = events.recv().await {
            if !matches!(event, Event::TestMachinesChanged) {
                continue;
            }
            let left = ide.update(|ide| ide.leave_test_machines(|ide, machine| ide.machine(machine).is_some_and(|machine| machine.is_test_machine() == Some(false))));
            if left.is_err() {
                return;
            }
        }
    })
    .detach();
}

impl Ide {
    /// Whether `machine` (this one for `None`) is a test machine; `None` until it said.
    pub fn is_test_machine(&self, machine: Option<&str>) -> Option<bool> {
        match machine {
            Some(name) => self.machine(name)?.is_test_machine(),
            None => match self.core() {
                Some(core) => core.is_test_machine(),
                None => Some(self.state.borrow().test_machine),
            },
        }
    }

    /// Whether `machine` (this one for `None`) is a test machine as far as the window knows: as
    /// it says or, while it is not reached, as it last said.
    pub fn is_known_test_machine(&self, machine: Option<&str>) -> bool {
        self.is_test_machine(machine).unwrap_or_else(|| machine.is_some_and(|name| self.window().test_machines.contains(name)))
    }

    /// Keep which machines say that they are test machines, for while they are not reached.
    pub fn remember_test_machines(&mut self) {
        let said: Vec<(String, bool)> = self.machines.iter().filter_map(|entry| Some((entry.name(), entry.machine.is_test_machine()?))).collect();
        self.change_window(|window| {
            let mut changed = false;
            for (name, is_one) in said {
                changed |= match is_one {
                    true => window.test_machines.insert(name),
                    false => window.test_machines.remove(&name),
                };
            }
            changed
        });
    }

    /// Make `machine` (this one for `None`) a test machine, or no longer one.
    pub fn set_test_machine(&mut self, machine: Option<&str>, on: bool) -> LocalFuture<anyhow::Result<()>> {
        if let Some(name) = machine {
            return match self.machine(name) {
                Some(machine) => machine.set_test_machine(on),
                None => Box::pin(ready(Err(anyhow::anyhow!("No machine {name} is added")))),
            };
        }
        if let Some(core) = self.core() {
            return core.set_test_machine(on);
        }
        {
            let mut state = self.state.borrow_mut();
            state.test_machine = on;
            state.save_or_report(&self.events);
        }
        self.events.emit(Event::TestMachinesChanged);
        Box::pin(ready(Ok(())))
    }

    /// Run the tests of the project that workspace `id` is of on `machine` from now on (on this
    /// one for `None`), in all its workspaces. One reached through others may not be known yet:
    /// whoever chooses it can be connected to those while this one is not.
    pub fn choose_test_machine(&mut self, id: WorkspaceId, machine: Option<String>) -> anyhow::Result<()> {
        let (ix, _) = self.owner_of(id).ok_or_else(|| anyhow::anyhow!("There is no project to test here"))?;
        if let Some(name) = &machine {
            let known = self.nearest(name)?;
            anyhow::ensure!(known.name() != *name || known.is_test_machine() != Some(false), "{name} is no test machine");
        }
        self.change_tests_of(ix, |project| {
            project.test_machine = machine;
            Ok(())
        })
    }

    /// Have the projects whose tests run on a machine that is `gone` run them on their own from
    /// now on. The engine the projects are of says so, not one that shows them.
    pub(super) fn leave_test_machines(&mut self, gone: impl Fn(&Self, &str) -> bool) {
        self.move_tests(|ide, machine| match gone(ide, machine) {
            true => None,
            false => Some(machine.to_string()),
        });
    }

    /// Have the tests of each project that run on a test machine run on the one `to` gives for
    /// it, and tell those who show them.
    pub(super) fn move_tests(&mut self, to: impl Fn(&Self, &str) -> Option<String>) {
        if self.core().is_some() {
            return;
        }
        let moved: Vec<(String, Option<String>)> = {
            let state = self.state.borrow();
            let chosen = state.sessions.iter().filter_map(|(path, project)| Some((path, project.test_machine.as_ref()?)));
            chosen.map(|(path, machine)| (path, machine, to(self, machine))).filter(|(_, machine, to)| to.as_ref() != Some(machine)).map(|(path, _, to)| (path.clone(), to)).collect()
        };
        if moved.is_empty() {
            return;
        }
        {
            let mut state = self.state.borrow_mut();
            for (path, to) in moved {
                state.sessions.entry(path).or_default().test_machine = to;
            }
            state.save_or_report(&self.events);
        }
        for workspace in self.projects.iter().flat_map(|project| project.loaded_here()) {
            self.events.emit(Event::WorkspaceChanged(workspace.read().id()));
        }
    }

    /// Carry out `change` on the commands that test the project workspace `id` is of, in all its
    /// workspaces.
    pub fn change_test_commands(&mut self, id: WorkspaceId, change: TestCommandChange) -> anyhow::Result<()> {
        let (ix, _) = self.owner_of(id).ok_or_else(|| anyhow::anyhow!("There is no project to test here"))?;
        let known = self.projects[ix].loaded_here().iter().map(|workspace| workspace.read()).find(|workspace| workspace.id() == id).map(|workspace| workspace.test_commands());
        let known = known.ok_or_else(|| anyhow::anyhow!("There is no project to test here"))?;
        self.change_tests_of(ix, |project| project.test_commands.change(change, &known))
    }

    /// Change what is kept about the tests of project `ix`, and tell those who show it.
    fn change_tests_of(&mut self, ix: usize, change: impl FnOnce(&mut ProjectState) -> anyhow::Result<()>) -> anyhow::Result<()> {
        {
            let mut state = self.state.borrow_mut();
            change(state.project_mut(&self.projects[ix].path))?;
            state.save_or_report(&self.events);
        }
        for workspace in self.projects[ix].loaded_here() {
            self.events.emit(Event::WorkspaceChanged(workspace.read().id()));
        }
        Ok(())
    }

    /// The machines known to be test machines that `machine` (this one for `None`) reaches, for
    /// the tests of its projects: the name of each from there, and what people call it.
    pub fn test_machines_of(&self, machine: Option<&str>) -> Vec<(String, String)> {
        let from_there = |name: String| match machine {
            None => Some(name),
            Some(machine) => name.strip_prefix(machine)?.strip_prefix(THROUGH).map(str::to_string),
        };
        self.machines.iter().filter(|entry| entry.machine.is_test_machine() == Some(true)).filter_map(|entry| Some((from_there(entry.name())?, entry.label()))).collect()
    }

    /// The machine called `name`, or else the one closest to it of those it is reached through.
    fn nearest(&self, name: &str) -> anyhow::Result<Rc<dyn RemoteMachine>> {
        let nearest = std::iter::once(name).chain(through_all(name)).find_map(|name| self.machine(name).cloned());
        nearest.ok_or_else(|| anyhow::anyhow!("No machine {name} is added"))
    }

    /// The machine called `name`, once it is connected, after those it is reached through.
    pub fn reach(&self, name: &str) -> LocalFuture<anyhow::Result<Rc<dyn RemoteMachine>>> {
        let (ide, events, name) = (self.this.clone(), self.events.subscribe(), name.to_string());
        Box::pin(async move {
            let reached = async {
                let mut asked: Option<String> = None;
                loop {
                    let nearest = ide.read_with(|ide| ide.nearest(&name))??;
                    if asked.as_ref() != Some(&nearest.name()) {
                        asked = Some(nearest.name());
                        nearest.connect();
                    }
                    match nearest.connection() {
                        Connection::Online if nearest.name() == name => return Ok(nearest),
                        Connection::Offline(reason) => anyhow::bail!("{reason}"),
                        Connection::Online | Connection::Connecting | Connection::Idle => {}
                    }
                    events.recv().await?;
                }
            };
            let late = async {
                runtime::sleep(REACHED_WITHIN).await;
                Err(anyhow::anyhow!("It took too long"))
            };
            smol::future::or(reached, late).await
        })
    }
}
