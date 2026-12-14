//! What the engine lists: its projects, each with its workspace once loaded, and
//! the other machines added.

use std::path::{Path, PathBuf};
use std::rc::Rc;

use crate::events::FrontendId;
use crate::git;
use crate::handle::WorkspaceHandle;
use crate::paths;
use crate::plugin::remote::{RemoteMachine, RemoteProject, RemoteWorkspace, own_name};
use crate::runtime::Model;
use crate::state::{SavedProject, SavedRemote};
use crate::workspace::{Workspace, WorkspaceState as _};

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
    pub(super) workspace: Option<Model<Workspace>>,
    /// The workspace of a remote project, and the kind of its remote plugin.
    pub(super) remote: Option<RemoteEntry>,
}

/// Where a remote project of the list comes from.
pub(super) struct RemoteEntry {
    /// The kind of its remote plugin.
    pub(super) plugin: String,
    /// Its workspace, which runs on its machine.
    pub(super) workspace: Rc<dyn RemoteWorkspace>,
}

impl ProjectEntry {
    pub(super) fn new(path: PathBuf, kind: &str) -> Self {
        let path = paths::canonical_or_normalized(&path);
        // A folder by its name, a project file by its name without the extension.
        let name = if path.is_dir() {
            path.file_name()
        } else {
            path.file_stem()
        };
        let name = name.map(|n| n.to_string_lossy().into_owned()).unwrap_or_else(|| path.display().to_string());
        let dir = paths::folder_of(&path).to_path_buf();
        Self { detail: describe(&path), name, dir, path, kind: kind.to_string(), workspace: None, remote: None }
    }

    /// A project that remote plugin `plugin` found or restored.
    pub(super) fn from_remote(plugin: &str, project: RemoteProject) -> Self {
        let RemoteProject { info, workspace } = project;
        let remote = Some(RemoteEntry { plugin: plugin.to_string(), workspace });
        Self { path: info.path, dir: info.dir, kind: info.kind, name: info.name, detail: info.detail, workspace: None, remote }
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
        self.remote().map(|remote| remote.location())
    }

    /// The files with unsaved changes of a project of this machine, once loaded.
    pub(super) fn unsaved_files(&self) -> Vec<PathBuf> {
        let Some(workspace) = &self.workspace else {
            return Vec::new();
        };
        workspace.read().docs().iter().filter(|doc| doc.is_dirty()).map(|doc| doc.path.clone()).collect()
    }

    /// The folder holding the project's files: the folder opened, or the project file's.
    pub fn dir(&self) -> &Path {
        &self.dir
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
        let remote = self.remote.as_ref().map(|remote| SavedRemote { plugin: remote.plugin.clone(), data: remote.workspace.saved() });
        SavedProject { path: self.path.clone(), kind: self.kind.clone(), remote }
    }

    /// Save the project's session and end its processes, when it was loaded. A remote
    /// project goes on where it runs; this engine only stops showing it.
    pub(super) fn shutdown(self) {
        if let Some(workspace) = self.workspace {
            workspace.update(Workspace::shutdown);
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

/// The git branch of the folder holding `path` (worktrees included); empty outside a repository.
pub(super) fn describe(path: &Path) -> String {
    git::current_branch(paths::folder_of(path)).unwrap_or_default()
}
