//! The other machines, as the window adds, edits and removes them, opens projects on them and
//! shows their Leads. A remote plugin leads the user through adding or editing one and opening a
//! project on it (`flows.rs`).

use std::path::PathBuf;

use code_code_core::plugin::remote::{Flow, Found, Opening};
use gpui_kit::*;

use super::Shell;
use super::chats::ShownLead;

/// A remote plugin's entry in the menus and the command palette, which adds a machine.
#[derive(Clone, Copy)]
pub struct RemoteCommand {
    /// The plugin's kind.
    pub kind: &'static str,
    /// "Add Remote code-code Machine..."
    pub label: &'static str,
}

impl Shell {
    /// Start the flow that adds a machine of remote plugin `kind`.
    pub fn start_remote_flow(&mut self, kind: &'static str, window: &mut Window, cx: &mut Context<Self>) {
        let flow = {
            let ide = self.ide.read();
            ide.plugins().remotes().by_kind(kind).map(|plugin| (plugin.kind(), plugin.add_flow(ide.events())))
        };
        self.run_flow(flow, None, window, cx);
    }

    /// Start the flow that changes how the machine added as `machine` is reached.
    pub fn start_edit_flow(&mut self, machine: &str, window: &mut Window, cx: &mut Context<Self>) {
        let flow = {
            let ide = self.ide.read();
            let entry = ide.machines().iter().find(|entry| entry.name() == machine);
            let plugin = entry.and_then(|entry| ide.plugins().remotes().by_kind(entry.plugin()));
            plugin.map(|plugin| (plugin.kind(), plugin.edit_flow(machine, ide.events())))
        };
        self.run_flow(flow, None, window, cx);
    }

    /// Start the flow that opens a project file or a folder (`opening`) on the machine
    /// added as `machine`.
    pub fn start_open_flow(&mut self, machine: &str, opening: Opening, window: &mut Window, cx: &mut Context<Self>) {
        self.run_flow(self.open_flow(machine, opening), None, window, cx);
    }

    /// Have the user choose a folder of the machine added as `machine`; `None` when they
    /// choose none.
    pub(super) fn choose_folder_on(&mut self, machine: &str, window: &mut Window, cx: &mut Context<Self>) -> Task<Option<PathBuf>> {
        let (chosen, choice) = smol::channel::bounded(1);
        self.run_flow(self.open_flow(machine, Opening::ChooseFolder), Some(chosen), window, cx);
        cx.spawn(async move |_, _| choice.recv().await.ok())
    }

    /// The flow that opens `opening` on the machine added as `machine`, with the kind of
    /// the remote plugin it was added with; `None` when the machine is gone.
    fn open_flow(&self, machine: &str, opening: Opening) -> Option<(&'static str, Box<dyn Flow>)> {
        let ide = self.ide.read();
        let entry = ide.machines().iter().find(|entry| entry.name() == machine)?;
        let plugin = ide.plugins().remotes().by_kind(entry.plugin())?;
        Some((plugin.kind(), entry.machine().open_flow(opening)))
    }

    /// Add what a flow of the remote plugin of kind `plugin` found: a machine, one
    /// edited, or projects of one.
    pub(super) fn add_found(&mut self, plugin: &'static str, found: Found, window: &mut Window, cx: &mut Context<Self>) {
        let path = match &found {
            Found::Projects(projects) => projects.first().map(|project| project.info.path.clone()).unwrap_or_default(),
            Found::Machine(_) | Found::Edited { .. } => PathBuf::new(),
        };
        if let Err(error) = self.ide.update(|ide| ide.add_found(plugin, found)) {
            self.report_open_error(&path, &error, cx);
        }
        self.sync(window, cx);
    }

    /// Remove the machine added as `machine`, and its projects from the list.
    pub fn remove_machine(&mut self, machine: &str, window: &mut Window, cx: &mut Context<Self>) {
        let (removing, machine) = (self.ide.update(|ide| ide.remove_machine(machine)), machine.to_string());
        cx.spawn_in(window, async move |this, cx| {
            let removed = removing.await;
            let _ = this.update_in(cx, |this, window, cx| {
                if let Err(error) = removed {
                    this.show_error(&format!("Could not remove {machine}"), &format!("{error:#}"), cx);
                }
                this.sync(window, cx);
            });
        })
        .detach();
    }

    /// Disconnect from the machine added as `machine` until the user turns to it again.
    pub fn disconnect_machine(&mut self, machine: &str, window: &mut Window, cx: &mut Context<Self>) {
        if let Err(error) = self.ide.update(|ide| ide.disconnect_machine(machine)) {
            self.show_error(&format!("Could not disconnect from {machine}"), &format!("{error:#}"), cx);
        }
        self.sync(window, cx);
    }

    /// Make `machine` (this one for `None`) a test machine, or no longer one.
    pub fn set_test_machine(&mut self, machine: Option<&str>, on: bool, cx: &mut Context<Self>) {
        let changing = self.ide.update(|ide| ide.set_test_machine(machine, on));
        cx.spawn(async move |this, cx| {
            if let Err(error) = changing.await {
                let _ = this.update(cx, |this, cx| this.show_error("The test machine was not changed", &format!("{error:#}"), cx));
            }
        })
        .detach();
    }

    /// A machine became a test machine, or no longer is one: what shows that is drawn again.
    pub(super) fn test_machines_changed(&self, cx: &mut Context<Self>) {
        self.ide.update(|ide| ide.remember_test_machines());
        self.projects.update(cx, |_, cx| cx.notify());
        cx.notify();
    }

    /// Show the Lead of the machine added as `machine` in the Lead panel; this machine's for `None`.
    pub fn show_lead(&mut self, machine: Option<&str>, window: &mut Window, cx: &mut Context<Self>) {
        if let Err(error) = self.ide.update(|ide| ide.show_lead(machine)) {
            self.show_error("Could not show the Lead", &format!("{error:#}"), cx);
        }
        self.sync(window, cx);
    }

    /// Connect to the machine added as `machine` again, after its connection ended.
    pub fn connect_machine(&mut self, machine: Option<&str>, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(machine) = machine.and_then(|name| self.ide.read().machine(name).cloned()) {
            machine.connect();
        }
        self.sync(window, cx);
    }

    /// Have `machine` measure how busy it is again.
    pub(super) fn refresh_load(&self, machine: &str) {
        if let Some(machine) = self.ide.read().machine(machine) {
            machine.refresh_load();
        }
    }

    /// The Lead the Lead panel shows, as the engine has it, and the names of every
    /// machine added, whose Leads' chats the panel keeps.
    pub(super) fn lead(&self) -> (ShownLead, Vec<String>) {
        let ide = self.ide.read();
        let machine = ide.lead_machine();
        let name = machine.map(|machine| machine.name());
        let dir = ide.lead_dir(name.as_deref()).ok().map(|dir| dir.to_string_lossy().into_owned());
        let shown = ShownLead { connection: machine.map(|machine| machine.connection()), machine: name, dir };
        (shown, ide.machines().iter().map(|entry| entry.name()).collect())
    }
}
