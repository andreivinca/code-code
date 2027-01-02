//! What the engine lists: its projects, each with its workspace once loaded, and
//! the other machines added.

use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::atomic::{AtomicU64, Ordering};

use serde::{Deserialize, Serialize};

use crate::events::FrontendId;
use crate::git;
use crate::handle::WorkspaceHandle;
use crate::machine_name::{elsewhere, own_name};
use crate::paths;
use crate::plugin::remote::{RemoteMachine, RemoteProject, RemoteProjectInfo, RemoteWorkspace, TestsOf};
use crate::runtime::Model;
use crate::state::{SavedProject, SavedRemote};
use crate::workspace::Workspace;

use super::thread_workspaces::WorkspaceRegistry;

/// The generation the next project entry gets.
static NEXT_GENERATION: AtomicU64 = AtomicU64::new(1);

/// Which project of the list is meant, however the list changes: its path on its machine.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct ProjectRef {
    /// Its path; where it runs, for a remote project.
    pub path: PathBuf,
    /// The machine it runs on; `None` for this one.
    pub machine: Option<String>,
}

/// A project of the list, and its workspace once loaded.
pub struct ProjectEntry {
    /// What was opened: a project file, or the folder (where it runs, for a remote project).
    pub(super) path: PathBuf,
    /// The folder holding the project's files.
    pub(super) dir: PathBuf,
    /// The kind of project: a plugin's, or `folder`.
    pub(super) kind: String,
    pub(super) name: String,
    /// Git branch, to tell worktrees of one solution apart; empty outside a repository.
    pub(super) detail: String,
    /// Whose project it is a copy of, when a machine sent it to have its tests run.
    pub(super) tests_of: Option<TestsOf>,
    pub(super) workspace: Option<Model<Workspace>>,
    /// The workspace of a remote project, and the kind of its remote plugin.
    pub(super) remote: Option<RemoteEntry>,
    /// Its workspaces besides the original, once loaded, and which of its chat's threads
    /// work in which.
    pub(super) registry: WorkspaceRegistry,
    /// Which opening of the project this is: a project closed and opened again is
    /// another, whose workspaces something prepared for the first must not take.
    pub(super) generation: u64,
}

/// Where a remote project of the list comes from.
pub(super) struct RemoteEntry {
    /// The kind of its remote plugin.
    pub(super) plugin: String,
    /// Its workspace, which runs on its machine.
    pub(super) workspace: Rc<dyn RemoteWorkspace>,
}

impl ProjectEntry {
    /// The project at `path`, of `kind`; `in_files` says whether its kind works in its
    /// folder's files, whose Git branch then tells it apart.
    pub(super) fn new(path: PathBuf, kind: &str, in_files: bool) -> Self {
        let path = paths::canonical_or_normalized(&path);
        // A folder by its name, a project file by its name without the extension.
        let name = if path.is_dir() {
            path.file_name()
        } else {
            path.file_stem()
        };
        let name = name.map(|n| n.to_string_lossy().into_owned()).unwrap_or_else(|| path.display().to_string());
        let dir = paths::folder_of(&path).to_path_buf();
        let detail = if in_files {
            describe(&path)
        } else {
            String::new()
        };
        Self { detail, tests_of: None, name, dir, path, kind: kind.to_string(), workspace: None, remote: None, registry: WorkspaceRegistry::default(), generation: next_generation() }
    }

    /// A project that remote plugin `plugin` found or restored.
    pub(super) fn from_remote(plugin: &str, project: RemoteProject) -> Self {
        let RemoteProject { info, workspace } = project;
        let remote = Some(RemoteEntry { plugin: plugin.to_string(), workspace });
        Self {
            path: info.path,
            dir: info.dir,
            kind: info.kind,
            name: info.name,
            detail: info.detail,
            tests_of: info.tests_of,
            workspace: None,
            remote,
            registry: WorkspaceRegistry::default(),
            generation: next_generation(),
        }
    }

    /// What the project list shows of it, for a list that shows it from elsewhere.
    pub fn info(&self) -> RemoteProjectInfo {
        RemoteProjectInfo {
            name: self.name.clone(),
            path: self.path.clone(),
            dir: self.dir.clone(),
            kind: self.kind.clone(),
            detail: self.detail.clone(),
            tests_of: self.tests_of.clone(),
        }
    }

    /// A remote project is as `info` says now: its machine may have renamed it, or a
    /// plugin there may have come to know its folder.
    pub(super) fn describe(&mut self, info: RemoteProjectInfo) {
        let RemoteProjectInfo { name, path, dir, kind, detail, tests_of } = info;
        self.name = name;
        self.path = path;
        self.dir = dir;
        self.kind = kind;
        self.detail = detail;
        self.tests_of = tests_of;
    }

    /// It is a copy of a project of `of`, on the branch it was sent from.
    pub(super) fn run_tests_of(&mut self, of: TestsOf) {
        self.detail = of.branch.clone();
        self.tests_of = Some(of);
    }

    /// Whose project it is a copy of, when a machine sent it to have its tests run.
    pub fn tests_of(&self) -> Option<&TestsOf> {
        self.tests_of.as_ref()
    }

    /// Fails for a copy tests run on: no agent works in it, so it has no chat.
    pub fn expect_chat(&self) -> anyhow::Result<()> {
        if let Some(of) = &self.tests_of {
            anyhow::bail!("{} has no chat: it is a copy of a project of {}, which runs its tests here", self.name, of.computer);
        }
        Ok(())
    }

    /// What was opened: a project file, or the folder.
    pub fn path(&self) -> &Path {
        &self.path
    }

    /// The kind of project: a plugin's, or `folder`.
    pub fn kind(&self) -> &str {
        &self.kind
    }

    pub fn name(&self) -> &str {
        &self.name
    }

    /// The git branch of the project's folder.
    pub fn detail(&self) -> &str {
        &self.detail
    }

    /// The project's workspace, once loaded; `None` for a remote project.
    pub fn workspace(&self) -> Option<&Model<Workspace>> {
        self.workspace.as_ref()
    }

    /// The workspace of a remote project.
    pub fn remote(&self) -> Option<&Rc<dyn RemoteWorkspace>> {
        self.remote.as_ref().map(|remote| &remote.workspace)
    }

    /// The kind of the plugin a remote project comes from.
    pub fn remote_plugin(&self) -> Option<&str> {
        self.remote.as_ref().map(|remote| remote.plugin.as_str())
    }

    pub fn is_remote(&self) -> bool {
        self.remote.is_some()
    }

    /// The machine it runs on, as it is added here; `None` for this machine.
    pub fn machine(&self) -> Option<String> {
        self.remote().and_then(|remote| elsewhere(remote.location()))
    }

    /// Whether it runs on `machine` (this one for `None`).
    pub fn is_on(&self, machine: Option<&str>) -> bool {
        self.machine().as_deref() == machine
    }

    /// Whether it is the project at `path` of `machine` (this one for `None`).
    pub fn is(&self, machine: Option<&str>, path: &Path) -> bool {
        self.is_on(machine) && paths::same_path(&self.path, path)
    }

    /// What names it, however the list changes.
    pub fn reference(&self) -> ProjectRef {
        ProjectRef { path: self.path.clone(), machine: self.machine() }
    }

    /// Which opening of the project this is ([`ProjectEntry::generation`]).
    pub fn generation(&self) -> u64 {
        self.generation
    }

    /// The workspaces of the project loaded in this process, each once: the original's,
    /// then those its threads work in.
    pub(super) fn loaded_here(&self) -> Vec<Model<Workspace>> {
        self.workspace.iter().cloned().chain(self.registry.children().filter_map(|(_, child)| child.here()).cloned()).collect()
    }

    /// Stop keeping the workspaces opened in this process from the project's path: the
    /// original's, and the models its plugin made for one thread alone.
    pub(super) fn take_opened_from_path(&mut self) -> Vec<Model<Workspace>> {
        let instances = self.registry.take_instances().filter_map(|child| child.here().cloned());
        self.workspace.take().into_iter().chain(instances).collect()
    }

    /// The folder holding the project's files: the folder opened, or the project file's.
    pub fn dir(&self) -> &Path {
        &self.dir
    }

    /// Every workspace of the project as frontends hold them, each once: the original's,
    /// once loaded or always for a remote project, then those its threads work in, once
    /// loaded; `frontend` is the frontend that will hold them.
    pub(super) fn handles(&self, frontend: FrontendId) -> Vec<WorkspaceHandle> {
        self.handle(frontend).into_iter().chain(self.registry.children().map(|(_, child)| child.handle(frontend))).collect()
    }

    /// The workspace as frontends hold it: once loaded, or always for a remote
    /// project; `frontend` is the frontend that will hold it.
    pub fn handle(&self, frontend: FrontendId) -> Option<WorkspaceHandle> {
        match (&self.workspace, self.remote()) {
            (Some(workspace), _) => Some(WorkspaceHandle::Local { workspace: workspace.clone(), frontend }),
            (None, Some(remote)) => Some(WorkspaceHandle::Remote(remote.clone())),
            (None, None) => None,
        }
    }

    /// What the state file keeps of the project.
    pub(super) fn saved(&self) -> SavedProject {
        let remote = self.remote.as_ref().map(|remote| SavedRemote { plugin: remote.plugin.clone(), data: remote.workspace.saved(self.info()) });
        SavedProject { path: self.path.clone(), kind: self.kind.clone(), remote, tests_of: self.tests_of.clone().filter(|_| !self.is_remote()) }
    }

    /// Save the project's session and end its processes, when it was loaded. A remote
    /// project goes on where it runs, its threads' workspaces too; this engine only
    /// stops showing them.
    pub(super) fn shutdown(self) {
        for workspace in self.loaded_here() {
            workspace.update(Workspace::shutdown);
        }
        for remote in self.registry.children().filter_map(|(_, child)| child.remote()) {
            remote.disconnect();
        }
        if let Some(remote) = self.remote {
            remote.workspace.disconnect();
        }
    }
}

/// Another machine added here, and the kind of its remote plugin.
pub struct MachineEntry {
    pub(super) plugin: String,
    pub(super) machine: Rc<dyn RemoteMachine>,
}

impl MachineEntry {
    /// The kind of its remote plugin.
    pub fn plugin(&self) -> &str {
        &self.plugin
    }

    pub fn machine(&self) -> &Rc<dyn RemoteMachine> {
        &self.machine
    }

    pub fn name(&self) -> String {
        self.machine.name()
    }

    /// What people call it: the computer it said it is, else its own name, without
    /// the machines it is reached through.
    pub fn label(&self) -> String {
        self.machine.computer().unwrap_or_else(|| own_name(&self.name()).to_string())
    }
}

/// A generation no project entry had.
fn next_generation() -> u64 {
    NEXT_GENERATION.fetch_add(1, Ordering::Relaxed)
}

/// The git branch of the folder holding `path` (worktrees included); empty outside a repository.
pub(super) fn describe(path: &Path) -> String {
    git::current_branch(paths::folder_of(path)).unwrap_or_default()
}
