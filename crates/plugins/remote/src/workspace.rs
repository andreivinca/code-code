//! A project of another machine's code-code as this engine holds it: the copy of
//! its workspace ([`Replica`]) and the way to that machine.

use std::cell::Ref;
use std::future::ready;
use std::path::PathBuf;
use std::rc::Rc;

use code_code_core::events::{Event, Events, FrontendId, WorkspaceId};
use code_code_core::plugin::remote::{Connection, LocalFuture, RemoteProject, RemoteProjectInfo, RemoteWorkspace};
use code_code_core::runtime::{self, Model};
use code_code_core::workspace::{Command, Pending, WorkspaceState};
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::host::Hosts;
use crate::replica::Replica;

/// A project of another machine's code-code.
pub(crate) struct CodeCodeWorkspace {
    replica: Model<Replica>,
    /// The machine, as `ssh` names it.
    host: String,
    /// The project as that machine described it; saved with it.
    project: RemoteProjectInfo,
    hosts: Hosts,
    events: Events,
}

/// What is saved of a project of another machine.
#[derive(Serialize, Deserialize)]
pub(crate) struct Saved {
    pub host: String,
    pub project: RemoteProjectInfo,
    /// Where code-code is on the machine, when it is not on the `PATH` there.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub program: Option<String>,
}

impl CodeCodeWorkspace {
    /// Project `project` of `host`, for the project list; it connects when shown.
    pub(crate) fn project(host: &str, project: RemoteProjectInfo, hosts: &Hosts, events: &Events) -> RemoteProject {
        let workspace = Rc::new(Self {
            replica: Model::new(Replica::new(host, &project.path)),
            host: host.to_string(),
            project: project.clone(),
            hosts: hosts.clone(),
            events: events.clone(),
        });
        RemoteProject { info: project, workspace }
    }
}

impl RemoteWorkspace for CodeCodeWorkspace {
    fn id(&self) -> WorkspaceId {
        self.replica.read().id()
    }

    fn location(&self) -> String {
        self.host.clone()
    }

    fn state(&self) -> Ref<'_, dyn WorkspaceState> {
        Ref::map(self.replica.read(), |replica| replica as &dyn WorkspaceState)
    }

    fn send(&self, command: Command) -> Pending {
        let link = self.replica.read().link().cloned();
        match link {
            Some(host) => host.send(&self.replica, command),
            None => Box::pin(ready(Err(anyhow::anyhow!("Not connected to {}", self.host)))),
        }
    }

    fn frontend(&self) -> Option<FrontendId> {
        self.replica.read().frontend()
    }

    fn connection(&self) -> Connection {
        self.replica.read().connection().clone()
    }

    fn connect(&self) {
        if !self.replica.read().needs_connection() {
            return;
        }
        let host = self.hosts.get(&self.host, &self.events);
        self.replica.update(Replica::reconnect);
        let (replica, path, events) = (self.replica.clone(), self.project.path.clone(), self.events.clone());
        runtime::spawn(async move {
            if let Err(error) = host.attach(&replica, path).await {
                replica.update(|replica| replica.go_offline(format!("{error:#}")));
                events.emit(Event::WorkspaceChanged(replica.read().id()));
            }
        })
        .detach();
    }

    fn disconnect(&self) {
        let replica = self.replica.read();
        if let (Some(host), Some(id)) = (replica.link(), replica.remote_id) {
            host.detach(id);
        }
    }

    fn saved(&self) -> Value {
        let saved = Saved { host: self.host.clone(), project: self.project.clone(), program: self.hosts.program(&self.host) };
        serde_json::to_value(saved).unwrap_or_default()
    }

    fn call_tool(&self, name: String, args: Value) -> LocalFuture<anyhow::Result<Value>> {
        let host = self.hosts.get(&self.host, &self.events);
        Box::pin(async move { host.call_tool(name, args).await })
    }

    fn open_project(&self, path: PathBuf) -> LocalFuture<anyhow::Result<RemoteProject>> {
        let host = self.hosts.get(&self.host, &self.events);
        let (hosts, events) = (self.hosts.clone(), self.events.clone());
        Box::pin(async move {
            let info = host.open_project(path).await?;
            Ok(Self::project(host.name(), info, &hosts, &events))
        })
    }
}
