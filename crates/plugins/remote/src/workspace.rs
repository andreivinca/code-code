//! A project's workspace of another machine's code-code as this engine holds it: the
//! copy of the workspace ([`Replica`]) and the way to that machine.

use std::cell::Ref;
use std::future::ready;
use std::path::PathBuf;
use std::rc::Rc;

use code_code_core::events::{Event, FrontendId, WorkspaceId};
use code_code_core::machine_name::label;
use code_code_core::plugin::remote::{Connection, RemoteProject, RemoteProjectInfo, RemoteWorkspace, ThreadTarget};
use code_code_core::plugin::view::{Form, FormValues};
use code_code_core::plugin::{PreparedThread, ThreadChoices};
use code_code_core::runtime::{self, LocalFuture, Model};
use code_code_core::workspace::{Command, Pending, WorkspaceState};
use code_code_remote_protocol::calls;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use smol::channel::Receiver;

use crate::host::{Host, keep_attached};
use crate::hosts::Reach;
use crate::replica::{CopyOf, Replica, SavedTabs};

/// A project's workspace of another machine's code-code, or the one a thread of the
/// project's chat works in there.
pub(crate) struct CodeCodeWorkspace {
    replica: Model<Replica>,
    /// The machine's name here: as `ssh` names it, after the machines it is reached through.
    machine: String,
    /// The project as that machine described it, saved with it.
    project: RemoteProjectInfo,
    reach: Reach,
}

/// What is saved of a project of another machine.
#[derive(Serialize, Deserialize)]
pub(crate) struct Saved {
    #[serde(rename = "host")]
    pub machine: String,
    pub project: RemoteProjectInfo,
    #[serde(default)]
    pub tabs: SavedTabs,
    /// Where code-code is on the machine, when it is not on the `PATH` there.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub program: Option<String>,
}

impl CodeCodeWorkspace {
    /// Project `project` of `machine`, for the project list; it connects when shown.
    pub(crate) fn project(machine: &str, project: RemoteProjectInfo, reach: &Reach) -> RemoteProject {
        Self::restore(machine, project, reach, SavedTabs::default())
    }

    pub(crate) fn restore(machine: &str, project: RemoteProjectInfo, reach: &Reach, tabs: SavedTabs) -> RemoteProject {
        let mut replica = Replica::new(machine, project.path.clone(), CopyOf::Project);
        replica.restore = tabs;
        let replica = Model::new(replica);
        let workspace = Rc::new(Self { replica, machine: machine.to_string(), project: project.clone(), reach: reach.clone() });
        RemoteProject { info: project, workspace }
    }

    /// The project at `path` on the machine `host` reaches, added to that machine's
    /// list if need be, for the project list here.
    pub(crate) async fn open(host: &Host, path: PathBuf, reach: &Reach) -> anyhow::Result<RemoteProject> {
        let info = host.call(calls::open_project(path)).await?;
        Ok(Self::project(host.machine(), info, reach))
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

    fn send(&self, mut command: Command) -> Pending {
        let disconnected = self.replica.read().remote_id().is_none();
        if disconnected && self.replica.update(|copy| copy.offline_gesture(&mut command)) {
            self.reach.events.emit(Event::WorkspaceChanged(self.id()));
            return Box::pin(ready(Ok(code_code_core::workspace::Reply::Done)));
        }
        let host = self.replica.read().host().cloned();
        match host {
            Some(host) => host.send(&self.replica, command),
            None => Box::pin(ready(Err(anyhow::anyhow!("Not connected to {}", label(&self.machine))))),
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
        let (reach, machine) = (self.reach.clone(), self.machine.clone());
        runtime::spawn(keep_attached(self.replica.downgrade(), host, move || reach.host_unless_declined(&machine))).detach();
    }

    fn disconnect(&self) {
        let host = self.replica.read().host().cloned();
        match host {
            Some(host) => host.detach(&self.replica),
            None => self.replica.update(Replica::disconnect),
        }
    }

    fn saved(&self) -> Value {
        let saved = Saved { tabs: self.replica.read().saved_tabs(), machine: self.machine.clone(), project: self.project.clone(), program: self.reach.hosts.program(&self.machine) };
        serde_json::to_value(saved).unwrap_or_default()
    }

    fn call_tool(&self, name: String, args: Value) -> LocalFuture<anyhow::Result<Value>> {
        match self.replica.read().of().clone() {
            CopyOf::Project => {
                let host = self.reach.host(&self.machine);
                Box::pin(async move { host.call(calls::tool(name, args)).await })
            }
            CopyOf::Thread(Some(target)) => self.call_thread_tool(target, name, args),
            CopyOf::Thread(None) => Box::pin(async { anyhow::bail!("No thread of the chat works in this workspace any more") }),
        }
    }

    fn call_thread_tool(&self, target: ThreadTarget, name: String, args: Value) -> LocalFuture<anyhow::Result<Value>> {
        let host = self.reach.host(&self.machine);
        let path = self.project.path.clone();
        Box::pin(async move { host.call(calls::thread_tool(path, target.thread, target.revision, name, args)).await })
    }

    fn thread_workspace(&self, target: ThreadTarget) -> Rc<dyn RemoteWorkspace> {
        let replica = Model::new(Replica::new(&self.machine, self.project.path.clone(), CopyOf::Thread(Some(target))));
        Rc::new(Self { replica, machine: self.machine.clone(), project: self.project.clone(), reach: self.reach.clone() })
    }

    fn retarget(&self, target: Option<ThreadTarget>) {
        self.replica.update(|replica| replica.retarget(target));
    }

    fn over(&self) -> Receiver<()> {
        self.replica.read().over()
    }

    fn thread_choices(&self) -> LocalFuture<anyhow::Result<ThreadChoices>> {
        let host = self.reach.host(&self.machine);
        let path = self.project.path.clone();
        Box::pin(async move { host.call(calls::thread_choices(path)).await })
    }

    fn configure_thread(&self, choice: String, values: FormValues) -> LocalFuture<anyhow::Result<PreparedThread>> {
        let host = self.reach.host(&self.machine);
        let path = self.project.path.clone();
        Box::pin(async move { host.call(calls::configure_thread(path, choice, values)).await })
    }

    fn open_project(&self, path: PathBuf) -> LocalFuture<anyhow::Result<RemoteProject>> {
        let host = self.reach.host(&self.machine);
        let reach = self.reach.clone();
        Box::pin(async move { Self::open(&host, path, &reach).await })
    }

    fn edit_form(&self) -> LocalFuture<anyhow::Result<Form>> {
        let host = self.reach.host(&self.machine);
        let path = self.project.path.clone();
        Box::pin(async move { host.call(calls::edit_form(path)).await })
    }

    fn edit(&self, values: FormValues) -> LocalFuture<anyhow::Result<()>> {
        let host = self.reach.host(&self.machine);
        let path = self.project.path.clone();
        Box::pin(async move { host.call(calls::edit_project(path, values)).await })
    }
}
