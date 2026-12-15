//! The active threads of a chat: the engine remembers them between sessions, and an
//! agent can close one (close_chat_thread).

use agent_chat_ui::active::{ActiveThread, ActiveThreads};
use code_code_core::Ide;
use code_code_core::runtime::Model;
use code_code_core::state::ActiveChatThread;
use loft_protocol::ThreadId;

/// The active threads of the chat of a folder of a machine.
pub(super) struct ChatActiveThreads {
    /// The engine, which remembers them.
    ide: Model<Ide>,
    /// The machine the chat's agents work on; `None` for this one.
    machine: Option<String>,
    /// The chat's folder there.
    dir: String,
}

impl ChatActiveThreads {
    /// The active threads of the chat of folder `dir` on `machine` (this one for `None`),
    /// as `ide` remembers them.
    pub(super) fn new(ide: Model<Ide>, machine: Option<String>, dir: String) -> Self {
        Self { ide, machine, dir }
    }
}

impl ActiveThreads for ChatActiveThreads {
    fn list(&self) -> Vec<ActiveThread> {
        self.ide
            .read()
            .active_chat_threads(self.machine.as_deref(), &self.dir)
            .into_iter()
            .map(|active| ActiveThread { id: ThreadId(active.thread), unread: active.unread, touched_at_ms: active.touched_at_ms })
            .collect()
    }

    fn set(&self, threads: Vec<ActiveThread>) {
        let (machine, dir) = (self.machine.clone(), self.dir.clone());
        let threads = threads
            .into_iter()
            .map(|active| ActiveChatThread { machine: machine.clone(), dir: dir.clone(), thread: active.id.0, unread: active.unread, touched_at_ms: active.touched_at_ms })
            .collect();
        self.ide.update(|ide| ide.set_active_chat_threads(machine.as_deref(), &dir, threads));
    }
}
