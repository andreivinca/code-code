//! The remote code-code plugin: other machines' code-codes, whose projects and Lead
//! are shown and driven here as this machine's own. Both machines share each such
//! workspace live: either one can open terminals, build, debug and edit; and the
//! chats of its projects and its Lead run in the agent-chat host there.
//!
//! Add Remote code-code Machine (the Projects panel's + menu, or the command palette)
//! picks a machine (`flow`); the project list then follows the projects it has open
//! (`machine`). This machine reaches that machine's code-code through ssh: straight
//! to its port when one runs there (`ssh -W`), else with
//! `ssh <host> code-code --remote-stdio`, which hands the connection to the code-code
//! running there, started without a window if none is (`relay`). That code-code
//! serves its projects and its chats (`server`); this one keeps a copy of each
//! workspace it shows (`replica`) and sends it the commands of its frontends
//! (`host`). A UI shows this machine's own code-code the same way, connected straight to
//! its port. A machine that wants a password asks for it in the window ([`askpass`]).

mod askpass;
mod connect;
mod flow;
mod forward;
mod host;
mod hosts;
mod machine;
mod relay;
mod replica;
mod running;
mod server;
mod tools;
mod transport;
mod workspace;

use std::cell::OnceCell;
use std::rc::Rc;

use code_code_core::Ide;
use code_code_core::core_seat::CoreSeat;
use code_code_core::events::Events;
use code_code_core::machine_name::HERE;
use code_code_core::plugin::remote::{AgentToolReply, AgentTools, Caller, Core, Flow, MachineLoad, RemoteMachine, RemotePlugin, RemoteProject};
use code_code_core::runtime::{LocalFuture, Model};
use code_code_remote_protocol::machines::{PLUGIN, SavedMachine};
use serde_json::Value;

pub use askpass::{askpass, askpass_requested};
pub use code_code_remote_protocol::RELAY_ARG;
pub use relay::attach_stdio;
pub use running::{FOR_UI_ARG, Running};

use flow::ReachMachine;
use hosts::{Hosts, Reach};
use machine::CodeCodeMachine;
use server::Published;
use workspace::{CodeCodeWorkspace, Saved};

/// The remote code-code plugin, with its connections to other machines.
#[derive(Default)]
pub struct RemoteCodeCodePlugin {
    hosts: Hosts,
    /// What lets other machines find this code-code, once it serves them.
    published: OnceCell<Published>,
}

impl RemoteCodeCodePlugin {
    /// The plugin of the code-code that says it is `own` to the machines it connects to.
    pub fn of(own: Caller) -> Self {
        Self { hosts: Hosts::of(own), published: OnceCell::new() }
    }

    /// What reaches other machines for the engine whose events are `events`.
    fn reach(&self, events: &Events) -> Reach {
        Reach::new(&self.hosts, events)
    }
}

impl RemotePlugin for RemoteCodeCodePlugin {
    fn kind(&self) -> &'static str {
        PLUGIN
    }

    fn add_label(&self) -> &'static str {
        "Add Remote code-code Machine..."
    }

    fn add_flow(&self, events: &Events) -> Box<dyn Flow> {
        Box::new(ReachMachine::add(&self.reach(events)))
    }

    fn edit_flow(&self, machine: &str, events: &Events) -> Box<dyn Flow> {
        Box::new(ReachMachine::edit(machine, &self.reach(events)))
    }

    fn restore_machine(&self, saved: &Value, events: &Events) -> anyhow::Result<Rc<dyn RemoteMachine>> {
        let SavedMachine { machine, program } = serde_json::from_value(saved.clone())?;
        if let Some(program) = program {
            self.hosts.set_program(&machine, &program);
        }
        Ok(CodeCodeMachine::added(&machine, &self.reach(events)))
    }

    fn restore_edited(&self, was: &str, saved: &Value, events: &Events) -> anyhow::Result<Rc<dyn RemoteMachine>> {
        let SavedMachine { machine, .. } = serde_json::from_value(saved.clone())?;
        self.reach(events).prepare_edit(was, &machine)?;
        self.restore_machine(saved, events)
    }

    fn restore(&self, saved: &Value, events: &Events) -> anyhow::Result<RemoteProject> {
        let Saved { machine, project, program, tabs } = serde_json::from_value(saved.clone())?;
        if let Some(program) = program {
            self.hosts.set_program(&machine, &program);
        }
        Ok(CodeCodeWorkspace::restore(&machine, project, &self.reach(events), tabs))
    }

    fn core(&self, events: &Events) -> Option<Rc<dyn Core>> {
        Some(CodeCodeMachine::added(HERE, &self.reach(events)))
    }

    fn own_caller(&self) -> Option<Caller> {
        Some(self.hosts.own().clone())
    }

    fn measure_load(&self) -> LocalFuture<Option<MachineLoad>> {
        Box::pin(server::load::measure_once())
    }

    fn agent_tools(&self) -> Vec<Value> {
        tools::definitions()
    }

    fn call_agent_tool(&self, name: &str, args: Value, events: &Events) -> LocalFuture<anyhow::Result<AgentToolReply>> {
        tools::call(name, args, &self.reach(events))
    }

    fn serve(&self, ide: &Model<Ide>, tools: Rc<dyn AgentTools>, seat: &CoreSeat) -> anyhow::Result<()> {
        let published = server::serve(ide, tools, &self.hosts, seat)?;
        self.published.set(published).map_err(|_| anyhow::anyhow!("This code-code serves other machines already"))
    }
}
