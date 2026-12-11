//! The remote code-code plugin: projects of another machine's code-code, shown and
//! driven here as this machine's own. Both machines share each such project's live
//! workspace: either one can open terminals, build, debug and edit.
//!
//! Add Remote code-code Project (the Add Project menu, or the command palette) picks
//! a machine and one of its projects ([`flow`]). This machine reaches that machine's
//! code-code with `ssh <host> code-code --remote-stdio`, which hands the connection
//! to the code-code running there, started without a window if none is ([`relay`]).
//! That code-code serves its projects ([`server`]); this one keeps a copy of each
//! workspace it shows ([`replica`]) and sends it the commands of its frontends
//! ([`host`]). A machine that wants a password asks for it in the window ([`askpass`]).

mod askpass;
mod connect;
mod endpoint;
mod flow;
mod host;
mod protocol;
mod relay;
mod replica;
mod server;
mod text;
mod tools;
mod workspace;

use std::collections::{BTreeMap, BTreeSet};
use std::path::PathBuf;
use std::rc::Rc;

use code_code_core::Ide;
use code_code_core::events::Events;
use code_code_core::plugin::remote::{AgentToolReply, AgentTools, Flow, LocalFuture, RemotePlugin, RemoteProject};
use code_code_core::runtime::Model;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use smol::channel::Receiver;

pub use askpass::{askpass, askpass_requested};
pub use relay::{RELAY_ARG, attach_stdio};

use flow::AddProject;
use host::Hosts;
use workspace::{CodeCodeWorkspace, Saved};

/// The remote code-code plugin, with its connections to other machines.
#[derive(Default)]
pub struct RemoteCodeCodePlugin {
    hosts: Hosts,
}

/// What the plugin keeps beyond its projects.
#[derive(Serialize, Deserialize)]
struct State {
    /// The machines whose whole project list is listed here, with the projects seen there.
    #[serde(default)]
    imported: BTreeMap<String, BTreeSet<PathBuf>>,
}

impl RemotePlugin for RemoteCodeCodePlugin {
    fn kind(&self) -> &'static str {
        "code-code"
    }

    fn add_label(&self) -> &'static str {
        "Add Remote code-code Project..."
    }

    fn add_flow(&self, events: &Events) -> Box<dyn Flow> {
        Box::new(AddProject::new(&self.hosts, events))
    }

    fn restore(&self, saved: &Value, events: &Events) -> anyhow::Result<RemoteProject> {
        let Saved { host, project, program } = serde_json::from_value(saved.clone())?;
        if let Some(program) = program {
            self.hosts.set_program(&host, &program);
        }
        Ok(CodeCodeWorkspace::project(&host, project, &self.hosts, events))
    }

    fn state(&self) -> Value {
        let imported = self.hosts.imported();
        match imported.is_empty() {
            true => Value::Null,
            false => serde_json::to_value(State { imported }).unwrap_or_default(),
        }
    }

    fn restore_state(&self, state: &Value) {
        if let Ok(State { imported }) = serde_json::from_value(state.clone()) {
            self.hosts.restore_imported(imported);
        }
    }

    fn found(&self) -> Option<Receiver<RemoteProject>> {
        Some(self.hosts.found())
    }

    fn agent_tools(&self) -> Vec<Value> {
        tools::definitions()
    }

    fn call_agent_tool(&self, name: &str, args: Value, events: &Events) -> LocalFuture<anyhow::Result<AgentToolReply>> {
        tools::call(name, args, &self.hosts, events)
    }

    fn serve(&self, ide: &Model<Ide>, tools: Rc<dyn AgentTools>) -> anyhow::Result<()> {
        server::serve(ide, tools)
    }
}
