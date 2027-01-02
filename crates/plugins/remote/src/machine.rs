//! A machine added here, or added by such a machine and reached through it: another
//! machine's code-code, whose projects and machines the lists follow and whose Lead
//! (a chat whose agents work in its home folder) the Lead panel shows.

use std::path::PathBuf;
use std::rc::Rc;
use std::time::Duration;

use code_code_core::chat::ChatLink;
use code_code_core::machine_name::joined;
use code_code_core::plugin::remote::{CallerChange, Callers, Connection, Core, Flow, MachineChange, MachineLoad, OfferedTests, Opening, RemoteCloseReview, RemoteMachine, RemoteProject, RemoteProjectInfo, ReviewedClose, Window};
use code_code_core::plugin::view::{Form, FormValues};
use code_code_core::runtime::LocalFuture;
use code_code_core::runtime;
use code_code_core::sent_files::FileList;
use code_code_remote_protocol::calls;
use code_code_remote_protocol::machines::SavedMachine;
use serde_json::Value;
use smol::channel::{Receiver, Sender, unbounded};

use crate::flow::OpenProject;
use crate::hosts::Reach;
use crate::workspace::CodeCodeWorkspace;

/// How long this machine's own code-code gets to say it took what a UI that quits told it.
const SETTLES_WITHIN: Duration = Duration::from_secs(2);

/// Another machine's code-code, added here or by a machine added here.
pub(crate) struct CodeCodeMachine {
    /// Its name here ([`RemoteMachine::name`]).
    name: String,
    reach: Reach,
    /// Where its connections send its list of projects each time they hear it.
    heard: Sender<Vec<RemoteProjectInfo>>,
    /// Its projects each time they change, for the engine to take.
    projects: Receiver<Vec<RemoteProject>>,
    /// Where its connections send the names of the machines it added each time they hear them.
    heard_machines: Sender<Vec<String>>,
    /// The machines it added each time they change, for the engine to take.
    machines: Receiver<Vec<Rc<dyn RemoteMachine>>>,
    /// Where its connections say that it removed this machine.
    heard_removals: Sender<()>,
    /// Each time it removed this machine, for the engine to take.
    removals: Receiver<()>,
}

impl CodeCodeMachine {
    /// The machine `name`: the one added already, else a new one, whose connections
    /// follow its projects and machines from now on.
    pub(crate) fn added(name: &str, reach: &Reach) -> Rc<Self> {
        if let Some(machine) = reach.hosts.added_machine(name) {
            return machine;
        }
        let (machine, project_reach) = (name.to_string(), reach.clone());
        let (heard, projects) = relayed(move |infos: Vec<RemoteProjectInfo>| -> Vec<RemoteProject> {
            infos.into_iter().map(|info| CodeCodeWorkspace::project(&machine, info, &project_reach)).collect()
        });
        let (through, machine_reach) = (name.to_string(), reach.clone());
        let (heard_machines, machines) = relayed(move |names: Vec<String>| -> Vec<Rc<dyn RemoteMachine>> {
            names.iter().map(|name| Self::added(&joined(&through, name), &machine_reach) as Rc<dyn RemoteMachine>).collect()
        });
        let (heard_removals, removals) = unbounded();
        let machine = Rc::new(Self { name: name.to_string(), reach: reach.clone(), heard, projects, heard_machines, machines, heard_removals, removals });
        reach.hosts.add_machine(&machine);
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

    /// Where its connections say that it removed this machine.
    pub(crate) fn heard_removals(&self) -> &Sender<()> {
        &self.heard_removals
    }
}

impl RemoteMachine for CodeCodeMachine {
    fn name(&self) -> String {
        self.name.clone()
    }

    fn connection(&self) -> Connection {
        self.reach.hosts.connection(&self.name)
    }

    fn computer(&self) -> Option<String> {
        self.reach.hosts.welcome(&self.name).map(|welcome| welcome.computer).filter(|computer| !computer.is_empty())
    }

    fn mismatch(&self) -> Option<String> {
        self.reach.hosts.welcome(&self.name)?.peer.mismatch()
    }

    fn load(&self) -> Option<MachineLoad> {
        self.reach.hosts.load(&self.name)
    }

    fn refresh_load(&self) {
        self.reach.host(&self.name).refresh_load();
    }

    fn is_refreshing_load(&self) -> bool {
        self.reach.hosts.is_refreshing_load(&self.name)
    }

    fn callers(&self) -> Option<Callers> {
        self.reach.hosts.callers(&self.name)
    }

    fn change_callers(&self, change: CallerChange) -> LocalFuture<anyhow::Result<()>> {
        let host = self.reach.host(&self.name);
        Box::pin(async move { host.call(calls::change_callers(change)).await })
    }

    fn is_test_machine(&self) -> Option<bool> {
        self.reach.hosts.is_test_machine(&self.name)
    }

    fn set_test_machine(&self, on: bool) -> LocalFuture<anyhow::Result<()>> {
        let host = self.reach.host(&self.name);
        Box::pin(async move { host.call(calls::set_test_machine(on)).await })
    }

    fn offer_tests(&self, list: FileList) -> LocalFuture<anyhow::Result<OfferedTests>> {
        let host = self.reach.host(&self.name);
        Box::pin(async move { host.offer_tests(list).await })
    }

    fn removals(&self) -> Receiver<()> {
        self.removals.clone()
    }

    fn project_file_openings(&self) -> Vec<Opening> {
        self.reach.hosts.welcome(&self.name).map(|welcome| welcome.openings).unwrap_or_default()
    }

    fn connect(&self) {
        self.reach.host(&self.name);
    }

    fn projects(&self) -> Receiver<Vec<RemoteProject>> {
        self.projects.clone()
    }

    fn machines(&self) -> Receiver<Vec<Rc<dyn RemoteMachine>>> {
        self.machines.clone()
    }

    fn home(&self) -> Option<PathBuf> {
        self.reach.hosts.welcome(&self.name)?.home
    }

    fn open_flow(&self, opening: Opening) -> Box<dyn Flow> {
        Box::new(OpenProject::new(&self.name, opening, &self.reach))
    }

    fn close_project(&self, path: PathBuf, discard: bool) -> LocalFuture<anyhow::Result<()>> {
        let host = self.reach.host(&self.name);
        Box::pin(async move { host.close_project(path, discard).await })
    }

    fn review_close(&self, path: PathBuf) -> LocalFuture<anyhow::Result<Option<RemoteCloseReview>>> {
        let host = self.reach.host(&self.name);
        Box::pin(async move { host.review_close(path).await })
    }

    fn close_reviewed(&self, review: u64, how: ReviewedClose) -> LocalFuture<anyhow::Result<()>> {
        let host = self.reach.host(&self.name);
        Box::pin(async move { host.call(calls::close_reviewed(review, how)).await })
    }

    fn creation_forms(&self) -> Vec<(String, Form)> {
        self.reach.hosts.welcome(&self.name).map(|welcome| welcome.forms).unwrap_or_default()
    }

    fn test_form(&self, kind: String, values: FormValues) -> LocalFuture<anyhow::Result<String>> {
        let host = self.reach.host(&self.name);
        Box::pin(async move { host.call(calls::test_form(kind, values)).await })
    }

    fn create_project(&self, kind: String, values: FormValues) -> LocalFuture<anyhow::Result<RemoteProject>> {
        let host = self.reach.host(&self.name);
        let reach = self.reach.clone();
        Box::pin(async move {
            let info = host.call(calls::create_project(kind, values)).await?;
            Ok(CodeCodeWorkspace::project(host.machine(), info, &reach))
        })
    }

    fn call_tool(&self, name: String, args: Value) -> LocalFuture<anyhow::Result<Value>> {
        let host = self.reach.host(&self.name);
        Box::pin(async move { host.call(calls::tool(name, args)).await })
    }

    fn open_chat(&self) -> LocalFuture<anyhow::Result<ChatLink>> {
        let host = self.reach.host_unless_left(&self.name);
        Box::pin(async move { host.open_chat().await })
    }

    fn change_machines(&self, change: MachineChange) -> LocalFuture<anyhow::Result<()>> {
        let host = self.reach.host(&self.name);
        Box::pin(async move { host.call(calls::change_machines(change)).await })
    }

    fn disconnect(&self) {
        self.reach.hosts.disconnect(&self.name);
    }

    fn forget(&self) {
        self.reach.hosts.remove_machine(&self.name);
    }

    fn saved(&self) -> Value {
        let saved = SavedMachine { machine: self.name.clone(), program: self.reach.hosts.program(&self.name) };
        serde_json::to_value(saved).unwrap_or_default()
    }
}

/// Asked only of the machine called [`HERE`](code_code_core::machine_name::HERE).
impl Core for CodeCodeMachine {
    fn keep_connected(&self) {
        self.reach.clone().keep_core();
    }

    fn settle(&self) -> LocalFuture<()> {
        if self.connection() != Connection::Online {
            return Box::pin(std::future::ready(()));
        }
        let host = self.reach.host(&self.name);
        Box::pin(async move {
            // Requests are answered in the order they were made.
            let answered = async { drop(host.call(calls::list_projects()).await) };
            smol::future::or(answered, runtime::sleep(SETTLES_WITHIN)).await;
        })
    }

    fn mcp_port(&self) -> Option<u16> {
        self.reach.hosts.welcome(&self.name)?.mcp_port
    }

    fn ends_with_uis(&self) -> bool {
        self.reach.hosts.welcome(&self.name).is_some_and(|welcome| welcome.ends_with_uis)
    }

    fn stop(&self) -> LocalFuture<anyhow::Result<()>> {
        let host = self.reach.host(&self.name);
        Box::pin(async move { host.call(calls::stop(true)).await })
    }

    fn serve_window(&self, window: Rc<dyn Window>) {
        self.reach.hosts.serve_window(window);
    }

    fn open_project(&self, path: PathBuf) -> LocalFuture<anyhow::Result<RemoteProject>> {
        let host = self.reach.host(&self.name);
        let reach = self.reach.clone();
        Box::pin(async move { CodeCodeWorkspace::open(&host, path, &reach).await })
    }

    fn project_shown(&self, path: PathBuf) {
        let host = self.reach.host(&self.name);
        runtime::spawn(async move {
            let _ = host.call(calls::project_shown(path)).await;
        })
        .detach();
    }

    fn move_project(&self, path: PathBuf, to: usize) -> LocalFuture<anyhow::Result<()>> {
        let host = self.reach.host(&self.name);
        Box::pin(async move { host.call(calls::move_project(path, to)).await })
    }
}

/// A channel that gives, on the engine's thread, what `map` makes of each thing sent
/// into it, for as long as both of its ends are held.
fn relayed<T: 'static, U: 'static>(map: impl Fn(T) -> U + 'static) -> (Sender<T>, Receiver<U>) {
    let (heard, incoming) = unbounded::<T>();
    let (found, mapped) = unbounded::<U>();
    runtime::spawn(async move {
        while let Ok(heard) = incoming.recv().await {
            if found.send(map(heard)).await.is_err() {
                break;
            }
        }
    })
    .detach();
    (heard, mapped)
}
