//! Switching the branch of the folder a thread of a project's chat works in: on
//! the machine, whose code-code first checks that none of its editors of that
//! folder's checkout has unsaved documents.

use std::path::PathBuf;

use agent_chat_ui::project_threads::ThreadBranches;
use gpui_kit::{App, Task, WeakEntity};
use loft_protocol::ThreadId;

use crate::machine::Machine;
use crate::tools;

/// The branch switches of the threads of a project's chat.
pub(super) struct ProjectBranches {
    /// The machine the project is on.
    machine: WeakEntity<Machine>,
    /// The project there, as it was opened.
    project: PathBuf,
}

impl ProjectBranches {
    /// The branch switches of the threads of the chat of `project` on `machine`.
    pub(super) fn new(machine: WeakEntity<Machine>, project: PathBuf) -> Self {
        Self { machine, project }
    }
}

impl ThreadBranches for ProjectBranches {
    fn switch(&self, thread: ThreadId, revision: u64, branch: String, cx: &mut App) -> Task<anyhow::Result<()>> {
        let Some(machine) = self.machine.upgrade() else {
            return Task::ready(Err(anyhow::anyhow!("The machine was removed")));
        };
        let project = self.project.clone();
        let switching = machine.read(cx).with_session(move |session| tools::switch_thread_branch(session, project, thread.0, revision, branch));
        cx.foreground_executor().spawn(switching)
    }
}
