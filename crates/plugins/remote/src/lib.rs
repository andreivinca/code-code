//! The remote code-code plugin: other machines' code-codes, whose projects and Lead
//! are shown and driven here as this machine's own. Both machines share each such
//! workspace live: either one can type in the Lead, open terminals, build, debug and edit.
//!
//! Add Remote code-code Machine (the Projects panel's + menu, or the command palette)
//! picks a machine ([`flow`]); the project list then follows the projects it has open
//! ([`machine`]). This machine reaches that machine's code-code with
//! `ssh <host> code-code --remote-stdio`, which hands the connection to the code-code
//! running there, started without a window if none is ([`relay`]). That code-code
//! serves its projects and its Lead ([`server`]); this one keeps a copy of each
//! workspace it shows ([`replica`]) and sends it the commands of its frontends
//! ([`host`]). A machine that wants a password asks for it in the window ([`askpass`]).

mod askpass;
mod connect;
mod endpoint;
mod flow;
mod host;
mod machine;
mod protocol;
mod relay;
mod replica;
mod server;
mod text;
mod tools;
mod workspace;

use std::rc::Rc;

use code_code_core::Ide;
use code_code_core::events::Events;
use code_code_core::plugin::remote::{AgentToolReply, AgentTools, Flow, LocalFuture, RemoteMachine, RemotePlugin, RemoteProject};
use code_code_core::runtime::Model;
use serde_json::Value;

pub use askpass::{askpass, askpass_requested};
pub use relay::{RELAY_ARG, attach_stdio};

use flow::AddMachine;
use host::Hosts;
use machine::{CodeCodeMachine, SavedMachine};
use workspace::{CodeCodeWorkspace, Saved};

/// The remote code-code plugin, with its connections to other machines.
#[derive(Default)]
pub struct RemoteCodeCodePlugin {
    hosts: Hosts,
}

impl RemotePlugin for RemoteCodeCodePlugin {
    fn kind(&self) -> &'static str {
        "code-code"
    }

    fn add_label(&self) -> &'static str {
        "Add Remote code-code Machine..."
    }

    fn add_flow(&self, events: &Events) -> Box<dyn Flow> {
        Box::new(AddMachine::new(&self.hosts, events))
    }

    fn restore_machine(&self, saved: &Value, events: &Events) -> anyhow::Result<Rc<dyn RemoteMachine>> {
        let SavedMachine { host, program } = serde_json::from_value(saved.clone())?;
        if let Some(program) = program {
            self.hosts.set_program(&host, &program);
        }
        Ok(CodeCodeMachine::added(&host, &self.hosts, events))
    }

    fn restore(&self, saved: &Value, events: &Events) -> anyhow::Result<RemoteProject> {
        let Saved { host, project, program } = serde_json::from_value(saved.clone())?;
        if let Some(program) = program {
            self.hosts.set_program(&host, &program);
        }
        Ok(CodeCodeWorkspace::project(&host, project, &self.hosts, events))
    }

    fn agent_tools(&self) -> Vec<Value> {
        tools::definitions()
    }

    fn call_agent_tool(&self, name: &str, args: Value, events: &Events) -> LocalFuture<anyhow::Result<AgentToolReply>> {
        tools::call(name, args, &self.hosts, events)
    }

    fn serve(&self, ide: &Model<Ide>, tools: Rc<dyn AgentTools>) -> anyhow::Result<()> {
        server::serve(ide, tools, &self.hosts)
    }
}
