//! What the engine remembers of the chats between sessions: their active threads (the ones
//! the user works with, which a chat keeps at hand until they are closed), the threads they
//! started in other folders, and what the user last picked for a thread's agent, which new
//! threads start with. The chat decides what they are; the engine only keeps them.

use std::path::PathBuf;

use super::Ide;
use crate::kept_chats::{ChatOwner, KeptActiveThread};
use crate::state::{AppState, ChatAgentChoice};

impl Ide {
    /// The threads the chat of folder `dir` on `machine` (this one for `None`) started
    /// in other folders, which it lists with its own.
    pub fn chat_threads_elsewhere(&self, machine: Option<&str>, dir: &str) -> Vec<String> {
        self.state.borrow().chat_threads_elsewhere(machine, dir)
    }

    /// The folder of the chat on `machine` (this one for `None`) that started `thread` in
    /// another folder than its own, if one did.
    pub fn chat_of_thread_elsewhere(&self, machine: Option<&str>, thread: &str) -> Option<PathBuf> {
        self.state.borrow().chat_of_thread_elsewhere(machine, thread).map(PathBuf::from)
    }

    /// Remember that the chat of folder `dir` on `machine` started `thread` in another
    /// folder; saved.
    pub fn add_chat_thread_elsewhere(&mut self, machine: Option<&str>, dir: &str, thread: String) {
        self.save_chats(|state| state.add_chat_thread_elsewhere(machine, dir, thread));
    }

    /// The active threads of the chat of `owner` of folder `dir` on `machine` (this one
    /// for `None`), in the order they became active.
    pub fn active_chat_threads(&self, machine: Option<&str>, dir: &str, owner: &ChatOwner) -> Vec<KeptActiveThread> {
        self.state.borrow().active_chat_threads(machine, dir, owner)
    }

    /// Make `threads` the active threads of the chat of `owner` of folder `dir` on
    /// `machine`; saved.
    pub fn set_active_chat_threads(&mut self, machine: Option<&str>, dir: &str, owner: &ChatOwner, threads: Vec<KeptActiveThread>) {
        self.save_chats(|state| state.set_active_chat_threads(machine, dir, owner, threads));
    }

    /// What the user last picked in the chat of folder `dir` on `machine` (this one
    /// for `None`), if they picked anything there.
    pub fn chat_agent_choice(&self, machine: Option<&str>, dir: &str) -> Option<ChatAgentChoice> {
        self.state.borrow().chat_agent_choice(machine, dir)
    }

    /// Remember `choice` for its chat; saved.
    pub fn set_chat_agent_choice(&mut self, choice: ChatAgentChoice) {
        self.save_chats(|state| state.set_chat_agent_choice(choice));
    }

    /// Change what is kept of the chats as `change` does, and save it.
    pub(super) fn save_chats(&mut self, change: impl FnOnce(&mut AppState)) {
        let mut state = self.state.borrow_mut();
        change(&mut state);
        state.save_or_report(&self.events);
    }
}
