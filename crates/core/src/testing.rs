//! What the tests of the engine and of the crates on it share: folders of their own, Git,
//! and a project of another machine that runs nothing.

use std::cell::{Cell, Ref, RefCell};
use std::path::{Path, PathBuf};
use std::process::Command as Process;
use std::rc::Rc;
use std::sync::atomic::{AtomicUsize, Ordering};

use serde_json::{Value, json};
use smol::channel::Receiver;

use crate::events::{FrontendId, WorkspaceId};
use crate::paths;
use crate::plugin::remote::{Connection, RemoteProject, RemoteProjectInfo, RemoteWorkspace, ThreadTarget};
use crate::plugin::view::{Form, FormValues};
use crate::plugin::{FOLDER_KIND, PreparedThread, ThreadChoices};
use crate::runtime::LocalFuture;
use crate::workspace::{Command, Pending, WorkspaceState};

/// A folder of its own for one test, removed when the test ends.
pub struct Scratch(pub PathBuf);

impl Scratch {
    /// An empty folder named after `name`.
    pub fn new(name: &str) -> Self {
        static NEXT: AtomicUsize = AtomicUsize::new(0);
        let dir = std::env::temp_dir().join(format!("code-code-test-{name}-{}-{}", std::process::id(), NEXT.fetch_add(1, Ordering::SeqCst)));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        Self(paths::canonical(&dir).unwrap())
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// Run `git` with `args` in `dir`, which is to succeed.
pub fn git(dir: &Path, args: &[&str]) {
    let output = Process::new("git").arg("-C").arg(dir).args(["-c", "user.name=me", "-c", "user.email=me@here"]).args(args).output().unwrap();
    assert!(output.status.success(), "git {args:?}: {}", String::from_utf8_lossy(&output.stderr));
}

/// The workspace of a project of another machine, which runs nothing: a tool called there
/// answers with the machine's name, it takes every change of its form, and it remembers
/// each thread it was told to attach as, how often it was told to connect and the
/// arguments of the tool called last.
pub struct RemoteStub {
    id: WorkspaceId,
    machine: String,
    targets: RefCell<Vec<Option<ThreadTarget>>>,
    connects: Cell<usize>,
    called_with: RefCell<Value>,
}

impl RemoteStub {
    pub fn new(machine: &str) -> Rc<Self> {
        Rc::new(Self { id: WorkspaceId::next(), machine: machine.to_string(), targets: RefCell::default(), connects: Cell::default(), called_with: RefCell::default() })
    }

    /// The folder project at `path` of `machine`.
    pub fn project(machine: &str, path: &str) -> RemoteProject {
        let info = RemoteProjectInfo { name: "project".into(), path: path.into(), dir: path.into(), kind: FOLDER_KIND.into(), detail: String::new(), tests_of: None };
        RemoteProject { info, workspace: Self::new(machine) }
    }

    /// What it was told to attach as last ([`RemoteWorkspace::retarget`]): a thread, or
    /// none; `None` when it was told nothing yet.
    pub fn last_target(&self) -> Option<Option<ThreadTarget>> {
        self.targets.borrow().last().cloned()
    }

    /// How many times it was told to connect.
    pub fn connects(&self) -> usize {
        self.connects.get()
    }

    /// The arguments of the tool called there last; null when none was.
    pub fn called_with(&self) -> Value {
        self.called_with.borrow().clone()
    }
}

impl RemoteWorkspace for RemoteStub {
    fn id(&self) -> WorkspaceId {
        self.id
    }

    fn location(&self) -> String {
        self.machine.clone()
    }

    fn state(&self) -> Ref<'_, dyn WorkspaceState> {
        unreachable!("the test reads no workspace")
    }

    fn send(&self, _: Command) -> Pending {
        unreachable!("the test sends no command")
    }

    fn frontend(&self) -> Option<FrontendId> {
        None
    }

    fn connection(&self) -> Connection {
        Connection::Online
    }

    fn connect(&self) {
        self.connects.set(self.connects.get() + 1);
    }

    fn disconnect(&self) {}

    fn saved(&self, project: RemoteProjectInfo) -> Value {
        serde_json::to_value(project).unwrap()
    }

    fn call_tool(&self, _: String, args: Value) -> LocalFuture<anyhow::Result<Value>> {
        self.called_with.replace(args);
        let machine = self.machine.clone();
        Box::pin(async move { Ok(json!({ "ran_on": machine })) })
    }

    fn call_thread_tool(&self, _: ThreadTarget, _: String, _: Value) -> LocalFuture<anyhow::Result<Value>> {
        unreachable!("the test calls no thread tools")
    }

    fn thread_workspace(&self, _: ThreadTarget) -> Rc<dyn RemoteWorkspace> {
        unreachable!("the test opens no thread's workspace")
    }

    fn retarget(&self, target: Option<ThreadTarget>) {
        self.targets.borrow_mut().push(target);
    }

    fn over(&self) -> Receiver<()> {
        unreachable!("the test opens no thread's workspace")
    }

    fn thread_choices(&self) -> LocalFuture<anyhow::Result<ThreadChoices>> {
        unreachable!("the test makes no thread")
    }

    fn configure_thread(&self, _: String, _: FormValues) -> LocalFuture<anyhow::Result<PreparedThread>> {
        unreachable!("the test makes no thread")
    }

    fn open_project(&self, _: PathBuf) -> LocalFuture<anyhow::Result<RemoteProject>> {
        unreachable!("the test opens no project")
    }

    fn edit_form(&self) -> LocalFuture<anyhow::Result<Form>> {
        unreachable!("the test edits no project")
    }

    fn edit(&self, _: FormValues) -> LocalFuture<anyhow::Result<()>> {
        Box::pin(std::future::ready(Ok(())))
    }
}
