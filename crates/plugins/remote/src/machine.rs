//! A machine added here, or added by such a machine and reached through it: another
//! machine's code-code, whose projects and machines the lists follow and whose Lead
//! the Lead panel shows.

use std::path::PathBuf;
use std::rc::Rc;

use code_code_core::events::Events;
use code_code_core::plugin::remote::{Connection, Flow, LocalFuture, Opening, RemoteMachine, RemoteProject, RemoteProjectInfo, RemoteWorkspace, THROUGH};
use code_code_core::runtime;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use smol::channel::{Receiver, Sender, unbounded};

use crate::flow::OpenProject;
use crate::host::Hosts;
use crate::workspace::CodeCodeWorkspace;

/// Another machine's code-code, added here or by a machine added here.
pub(crate) struct CodeCodeMachine {
    /// Its name here ([`RemoteMachine::name`]).
    name: String,
    hosts: Hosts,
    events: Events,
    lead: Rc<CodeCodeWorkspace>,
    /// Where its connections send its list of projects each time they hear it.
    heard: Sender<Vec<RemoteProjectInfo>>,
    /// Its projects each time they change, for the engine to take.
    projects: Receiver<Vec<RemoteProject>>,
    /// Where its connections send the names of the machines it added each time they hear them.
    heard_machines: Sender<Vec<String>>,
    /// The machines it added each time they change, for the engine to take.
    machines: Receiver<Vec<Rc<dyn RemoteMachine>>>,
}

/// What is saved of a machine.
#[derive(Serialize, Deserialize)]
pub(crate) struct SavedMachine {
    pub host: String,
    /// Where code-code is on the machine, when it is not on the `PATH` there.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub program: Option<String>,
}

impl CodeCodeMachine {
    /// The machine `name`: the one added already, else a new one, whose connections
    /// follow its projects and machines from now on.
    pub(crate) fn added(name: &str, hosts: &Hosts, events: &Events) -> Rc<Self> {
        if let Some(machine) = hosts.machine(name) {
            return machine;
        }
        let (heard, infos) = unbounded::<Vec<RemoteProjectInfo>>();
        let (found, projects) = unbounded();
        let (host, project_hosts, project_events) = (name.to_string(), hosts.clone(), events.clone());
        runtime::spawn(async move {
            while let Ok(infos) = infos.recv().await {
                let listed = infos.into_iter().map(|info| CodeCodeWorkspace::project(&host, info, &project_hosts, &project_events)).collect();
                if found.send(listed).await.is_err() {
                    break;
                }
            }
        })
        .detach();
        let (heard_machines, names) = unbounded::<Vec<String>>();
        let (found_machines, machines) = unbounded();
        let (through, machine_hosts, machine_events) = (name.to_string(), hosts.clone(), events.clone());
        runtime::spawn(async move {
            while let Ok(names) = names.recv().await {
                let added = names
                    .iter()
                    .map(|name| Self::added(&format!("{through}{THROUGH}{name}"), &machine_hosts, &machine_events) as Rc<dyn RemoteMachine>)
                    .collect();
                if found_machines.send(added).await.is_err() {
                    break;
                }
            }
        })
        .detach();
        let lead = CodeCodeWorkspace::lead(name, hosts, events);
        let machine = Rc::new(Self { name: name.to_string(), hosts: hosts.clone(), events: events.clone(), lead, heard, projects, heard_machines, machines });
        hosts.add_machine(&machine);
        machine
    }

    /// Where its connections send its list of projects each time they hear it.
    pub(crate) fn heard(&self) -> &Sender<Vec<RemoteProjectInfo>> {
        &self.heard
    }

    /// Where its connections send the names of the machines it added each time they hear them.
    pub(crate) fn heard_machines(&self) -> &Sender<Vec<String>> {
        &self.heard_machines
    }
}

impl RemoteMachine for CodeCodeMachine {
    fn name(&self) -> String {
        self.name.clone()
    }

    fn connection(&self) -> Connection {
        self.hosts.connection(&self.name)
    }

    fn computer(&self) -> Option<String> {
        self.hosts.computer(&self.name)
    }

    fn project_file_openings(&self) -> Vec<Opening> {
        self.hosts.openings(&self.name)
    }

    fn connect(&self) {
        self.hosts.get(&self.name, &self.events);
    }

    fn projects(&self) -> Receiver<Vec<RemoteProject>> {
        self.projects.clone()
    }

    fn machines(&self) -> Receiver<Vec<Rc<dyn RemoteMachine>>> {
        self.machines.clone()
    }

    fn lead(&self) -> Rc<dyn RemoteWorkspace> {
        self.lead.clone()
    }

    fn open_flow(&self, opening: Opening) -> Box<dyn Flow> {
        Box::new(OpenProject::new(&self.name, opening, &self.hosts, &self.events))
    }

    fn close_project(&self, path: PathBuf) -> LocalFuture<anyhow::Result<()>> {
        let host = self.hosts.get(&self.name, &self.events);
        Box::pin(async move { host.close_project(path).await })
    }

    fn call_tool(&self, name: String, args: Value) -> LocalFuture<anyhow::Result<Value>> {
        let host = self.hosts.get(&self.name, &self.events);
        Box::pin(async move { host.call_tool(name, args).await })
    }

    fn disconnect(&self) {
        self.hosts.remove_machine(&self.name);
    }

    fn saved(&self) -> Value {
        let saved = SavedMachine { host: self.name.clone(), program: self.hosts.program(&self.name) };
        serde_json::to_value(saved).unwrap_or_default()
    }
}
