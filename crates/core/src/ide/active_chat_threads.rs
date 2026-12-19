//! The chats' active threads: the ones the user works with, which a chat keeps at hand
//! (shown in the active threads menu) until they are closed. The chat decides which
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
}
