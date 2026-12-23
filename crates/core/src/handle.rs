//! A workspace as a frontend holds it: one of this process, or one that runs
//! elsewhere (a remote project's). Either way the frontend reads it as a
//! [`WorkspaceState`] and changes it with [`Command`]s.

use std::cell::Ref;
use std::rc::{Rc, Weak};

use crate::events::{FrontendId, WorkspaceId};
use crate::machine_name::elsewhere;
use crate::plugin::remote::{Connection, RemoteWorkspace};
use crate::runtime::{Model, WeakModel};
use crate::workspace::{Command, Pending, Workspace, WorkspaceState};

#[derive(Clone)]
pub enum WorkspaceHandle {
    /// A workspace of this process, and the frontend of this process that holds it.
    Local { workspace: Model<Workspace>, frontend: FrontendId },
    Remote(Rc<dyn RemoteWorkspace>),
}

impl WorkspaceHandle {
    /// The workspace's id among this engine's workspaces.
    pub fn id(&self) -> WorkspaceId {
        match self {
            Self::Local { workspace, .. } => workspace.read().id(),
            Self::Remote(remote) => remote.id(),
        }
    }

    pub fn read(&self) -> Ref<'_, dyn WorkspaceState> {
        match self {
            Self::Local { workspace, .. } => Ref::map(workspace.read(), |w| w as &dyn WorkspaceState),
            Self::Remote(remote) => remote.state(),
        }
    }

    /// Ask the workspace to do something. It is done (or sent) at once; the answer
    /// comes when the returned future is ready.
    pub fn send(&self, command: Command) -> Pending {
        match self {
            Self::Local { workspace, frontend } => workspace.update(|w| w.apply(*frontend, command)),
            Self::Remote(remote) => remote.send(command),
        }
    }

    /// Who the frontend holding this handle is to the workspace: the changes it made
    /// say so. `None` while a remote workspace is not connected.
    pub fn frontend(&self) -> Option<FrontendId> {
        match self {
            Self::Local { frontend, .. } => Some(*frontend),
            Self::Remote(remote) => remote.frontend(),
        }
    }

    /// The machine the workspace runs on; `None` for this one.
    pub fn location(&self) -> Option<String> {
        match self {
            Self::Local { .. } => None,
            Self::Remote(remote) => elsewhere(remote.location()),
        }
    }

    /// Whether the workspace can be reached: one of this process always can.
    pub fn connection(&self) -> Connection {
        match self {
            Self::Local { .. } => Connection::Online,
            Self::Remote(remote) => remote.connection(),
        }
    }

    pub fn downgrade(&self) -> WeakWorkspaceHandle {
        match self {
            Self::Local { workspace, frontend } => WeakWorkspaceHandle::Local { workspace: workspace.downgrade(), frontend: *frontend },
            Self::Remote(remote) => WeakWorkspaceHandle::Remote(Rc::downgrade(remote)),
        }
    }
}

impl PartialEq for WorkspaceHandle {
    fn eq(&self, other: &Self) -> bool {
        match (self, other) {
            (Self::Local { workspace: a, .. }, Self::Local { workspace: b, .. }) => a == b,
            (Self::Remote(a), Self::Remote(b)) => Rc::ptr_eq(a, b),
            _ => false,
        }
    }
}

/// A [`WorkspaceHandle`] that does not keep the workspace alive.
#[derive(Clone)]
pub enum WeakWorkspaceHandle {
    Local { workspace: WeakModel<Workspace>, frontend: FrontendId },
    Remote(Weak<dyn RemoteWorkspace>),
}

impl WeakWorkspaceHandle {
    pub fn upgrade(&self) -> Option<WorkspaceHandle> {
        match self {
            Self::Local { workspace, frontend } => Some(WorkspaceHandle::Local { workspace: workspace.upgrade()?, frontend: *frontend }),
            Self::Remote(remote) => Some(WorkspaceHandle::Remote(remote.upgrade()?)),
        }
    }
}
