//! Switching the branch of the folder a thread of a project's chat works in: on the
//! machine the project is on, once no editor of that folder's checkout has unsaved
//! documents, each of which reads its files again after.

use agent_chat_ui::project_threads::ThreadBranches;
use code_code_chat::branches;
use code_code_core::Ide;
use code_code_core::runtime::Model;
use code_code_core::state::ChatProject;
use gpui_kit::{App, Task};
use loft_protocol::ThreadId;

/// The branch switches of the threads of a project's chat.
pub(super) struct ChatBranches {
    /// The engine, which has the project.
    ide: Model<Ide>,
    /// The project whose chat it is.
    project: ChatProject,
}

impl ChatBranches {
    /// The branch switches of the threads of `project`'s chat, as `ide` has it.
    pub(super) fn new(ide: Model<Ide>, project: ChatProject) -> Self {
        Self { ide, project }
    }
}

impl ThreadBranches for ChatBranches {
    fn switch(&self, thread: ThreadId, revision: u64, branch: String, cx: &mut App) -> Task<anyhow::Result<()>> {
        let switching = match self.ide.read().project_at(self.project.machine.as_deref(), &self.project.path) {
            Some(ix) => branches::thread_branch(&self.ide, ix, thread, revision, branch),
            None => return Task::ready(Err(anyhow::anyhow!("The project was closed"))),
        };
        cx.foreground_executor().spawn(switching)
    }
}
