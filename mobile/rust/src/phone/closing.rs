//! Closing a thread of a chat of a machine with everything it started: on the machine,
//! whose code-code ends the workspace of its own it has, too.

use std::path::PathBuf;

use agent_chat_ui::closing::ThreadCloser;
use gpui_kit::{App, Task, WeakEntity};
use loft_protocol::ThreadId;

use crate::machine::Machine;
use crate::tools;

/// Closes the threads of a chat of a machine.
pub(super) struct ChatCloser {
    machine: WeakEntity<Machine>,
    /// The project there whose chat it is, as it was opened; `None` for the Lead's.
    project: Option<PathBuf>,
}

impl ChatCloser {
    /// Closes the threads of the chat of `project` on `machine`, or of its Lead.
    pub(super) fn new(machine: WeakEntity<Machine>, project: Option<PathBuf>) -> Self {
        Self { machine, project }
    }
}

impl ThreadCloser for ChatCloser {
    fn close(&self, thread: ThreadId, stop: bool, cx: &mut App) -> Task<anyhow::Result<Vec<String>>> {
        let Some(machine) = self.machine.upgrade() else {
            return Task::ready(Err(anyhow::anyhow!("The machine was removed")));
        };
        let project = self.project.clone();
        let closing = machine.read(cx).with_session(move |session| tools::close_thread(session, project, thread, stop));
        cx.foreground_executor().spawn(closing)
    }
}
