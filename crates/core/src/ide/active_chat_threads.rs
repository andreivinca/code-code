//! The chats' active threads: the ones the user works with, which a chat keeps at hand
//! (one dot each by its Threads button) until they are closed. The chat decides which
//! they are; the engine remembers them between sessions.

use super::Ide;
use crate::kept_chats::{ChatOwner, KeptActiveThread};

impl Ide {
    /// The active threads of the chat of `owner` of folder `dir` on `machine` (this one
    /// for `None`), in the order they became active.
    pub fn active_chat_threads(&self, machine: Option<&str>, dir: &str, owner: &ChatOwner) -> Vec<KeptActiveThread> {
        self.state.borrow().active_chat_threads(machine, dir, owner)
    }

    /// Make `threads` the active threads of the chat of `owner` of folder `dir` on
    /// `machine`; saved.
    pub fn set_active_chat_threads(&mut self, machine: Option<&str>, dir: &str, owner: &ChatOwner, threads: Vec<KeptActiveThread>) {
        let mut state = self.state.borrow_mut();
        state.set_active_chat_threads(machine, dir, owner, threads);
        state.save_or_report(&self.events);
    }

    /// Close thread `thread` of the chat of project `ix`: it stops being active, and
    /// stays in the chat's list. Returns the chat's active threads left.
    pub fn close_chat_thread(&mut self, ix: usize, thread: &str) -> anyhow::Result<Vec<KeptActiveThread>> {
        let (machine, dir, owner) = {
            let project = &self.projects[ix];
            (project.remote().map(|remote| remote.location()), project.dir().to_string_lossy().into_owned(), ChatOwner::Project(project.chat_project().path))
        };
        let mut threads = self.active_chat_threads(machine.as_deref(), &dir, &owner);
        let before = threads.len();
        threads.retain(|active| active.thread != thread);
        anyhow::ensure!(threads.len() < before, "Thread {thread} is not active in the chat of {}", self.projects[ix].name());
        self.set_active_chat_threads(machine.as_deref(), &dir, &owner, threads.clone());
        self.changed();
        Ok(threads)
    }
}
