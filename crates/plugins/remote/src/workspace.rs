//! A workspace of another machine's code-code as this engine holds it, a project's
//! or the Lead's: the copy of the workspace ([`Replica`]) and the way to that machine.

use std::cell::Ref;
use std::future::ready;
use std::path::PathBuf;
use std::rc::Rc;

use code_code_core::events::{Event, FrontendId, WorkspaceId};
use code_code_core::plugin::remote::{Connection, LocalFuture, RemoteProject, RemoteProjectInfo, RemoteWorkspace};
use code_code_core::runtime::{self, Model};
use code_code_core::workspace::{Command, Pending, WorkspaceState};
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::host::Host;
use crate::hosts::Reach;
use crate::protocol::Target;
use crate::replica::Replica;

/// A workspace of another machine's code-code: a project's, or the Lead's.
pub(crate) struct CodeCodeWorkspace {
    replica: Model<Replica>,
    /// The machine's name here: as `ssh` names it, after the machines it is reached through.
    machine: String,
    /// The project as that machine described it, saved with it; `None` for the Lead.
    project: Option<RemoteProjectInfo>,
    reach: Reach,
}

/// What is saved of a project of another machine.
#[derive(Serialize, Deserialize)]
pub(crate) struct Saved {
    #[serde(rename = "host")]
    pub machine: String,
    pub project: RemoteProjectInfo,
    /// Where code-code is on the machine, when it is not on the `PATH` there.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub program: Option<String>,
}

impl CodeCodeWorkspace {
    /// Project `project` of `machine`, for the project list; it connects when shown.
    pub(crate) fn project(machine: &str, project: RemoteProjectInfo, reach: &Reach) -> RemoteProject {
        let workspace = Rc::new(Self::new(machine, Some(project.clone()), reach));
        RemoteProject { info: project, workspace }
    }

    /// The project at `path` on the machine `host` reaches, added to that machine's
    /// list if need be, for the project list here.
    pub(crate) async fn open(host: &Host, path: PathBuf, reach: &Reach) -> anyhow::Result<RemoteProject> {
        let info = host.open_project(path).await?;
        Ok(Self::project(host.machine(), info, reach))
    }

    /// The Lead of `machine`; it connects when shown.
    pub(crate) fn lead(machine: &str, reach: &Reach) -> Rc<Self> {
        Rc::new(Self::new(machine, None, reach))
    }

    fn new(machine: &str, project: Option<RemoteProjectInfo>, reach: &Reach) -> Self {
        let target = project.as_ref().map_or(Target::Lead, |project| Target::Project(project.path.clone()));
        Self { replica: Model::new(Replica::new(machine, target)), machine: machine.to_string(), project, reach: reach.clone() }
    }
}

impl RemoteWorkspace for CodeCodeWorkspace {
    fn id(&self) -> WorkspaceId {
        self.replica.read().id()
    }

    fn location(&self) -> String {
        self.machine.clone()
    }

    fn state(&self) -> Ref<'_, dyn WorkspaceState> {
        Ref::map(self.replica.read(), |replica| replica as &dyn WorkspaceState)
    }

    fn send(&self, command: Command) -> Pending {
        let host = self.replica.read().host().cloned();
        match host {
            Some(host) => host.send(&self.replica, command),
            None => Box::pin(ready(Err(anyhow::anyhow!("Not connected to {}", self.machine)))),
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
        let host = self.reach.host(&self.machine);
        self.replica.update(Replica::reconnect);
        let (replica, events) = (self.replica.clone(), self.reach.events.clone());
        runtime::spawn(async move {
            if let Err(error) = host.attach(&replica).await {
                replica.update(|replica| replica.go_offline(format!("{error:#}")));
                events.emit(Event::WorkspaceChanged(replica.read().id()));
            }
        })
        .detach();
    }

    fn disconnect(&self) {
        let replica = self.replica.read();
        if let (Some(host), Some(id)) = (replica.host(), replica.remote_id()) {
            host.detach(id);
        }
    }

    fn saved(&self) -> Value {
        let Some(project) = self.project.clone() else {
            return Value::Null;
        };
        let saved = Saved { machine: self.machine.clone(), project, program: self.reach.hosts.program(&self.machine) };
        serde_json::to_value(saved).unwrap_or_default()
    }

    fn call_tool(&self, name: String, args: Value) -> LocalFuture<anyhow::Result<Value>> {
        let host = self.reach.host(&self.machine);
        Box::pin(async move { host.call_tool(name, args).await })
    }

    fn open_project(&self, path: PathBuf) -> LocalFuture<anyhow::Result<RemoteProject>> {
        let host = self.reach.host(&self.machine);
        let reach = self.reach.clone();
        Box::pin(async move { Self::open(&host, path, &reach).await })
    }
}
