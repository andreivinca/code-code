//! The other machines, as the window adds and removes them, opens projects on them and
//! shows their Leads. What a remote plugin asks on the way shows in the palette of the
//! workspace shown.

use code_code_core::plugin::remote::{Flow, Opening};
use gpui_kit::*;

use super::Shell;
use super::lead_panel::ShownLead;

impl Shell {
    /// Start the flow that adds a machine of remote plugin `kind`, in the palette
    /// of the workspace shown.
    pub fn start_remote_flow(&mut self, kind: &'static str, window: &mut Window, cx: &mut Context<Self>) {
        let flow = {
            let ide = self.ide.read();
            ide.plugins().remotes().by_kind(kind).map(|plugin| (plugin.kind(), plugin.add_flow(ide.events())))
        };
        self.run_flow(flow, window, cx);
    }

    /// Start the flow that opens a project file or a folder (`opening`) on the machine
    /// added as `machine`, in the palette of the workspace shown.
    pub fn start_open_flow(&mut self, machine: &str, opening: Opening, window: &mut Window, cx: &mut Context<Self>) {
        let flow = {
            let ide = self.ide.read();
            let entry = ide.machines().iter().find(|entry| entry.name() == machine);
            let kind = entry.and_then(|entry| ide.plugins().remotes().by_kind(entry.plugin())).map(|plugin| plugin.kind());
            kind.zip(entry.map(|entry| entry.machine().open_flow(opening)))
        };
        self.run_flow(flow, window, cx);
    }

    /// Run `flow` of the remote plugin of its kind, when there is one, in the palette
    /// of the workspace shown.
    fn run_flow(&mut self, flow: Option<(&'static str, Box<dyn Flow>)>, window: &mut Window, cx: &mut Context<Self>) {
        if let (Some((kind, flow)), Some(view)) = (flow, self.current_view()) {
            view.update(cx, |view, cx| view.run_flow(kind, flow, window, cx));
        }
    }

    /// Remove the machine added as `machine`, and its projects from the list.
    pub fn remove_machine(&mut self, machine: &str, window: &mut Window, cx: &mut Context<Self>) {
        if let Err(error) = self.ide.update(|ide| ide.remove_machine(machine)) {
            self.show_error(&format!("Could not remove {machine}"), &format!("{error:#}"), cx);
        }
        self.sync(window, cx);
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
