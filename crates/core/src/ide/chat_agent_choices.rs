//! What the user last picked in each chat for a thread's agent (the agent, its model,
//! effort and permission mode), which the chat's new threads start with. The chat
//! decides what was picked; the engine remembers it between sessions.

use super::Ide;
use crate::state::ChatAgentChoice;

impl Ide {
    /// What the user last picked in the chat of folder `dir` on `machine` (this one
    /// for `None`), if they picked anything there.
    pub fn chat_agent_choice(&self, machine: Option<&str>, dir: &str) -> Option<ChatAgentChoice> {
        self.state.borrow().chat_agent_choice(machine, dir)
    }

    /// Remember `choice` for its chat; saved.
    pub fn set_chat_agent_choice(&mut self, choice: ChatAgentChoice) {
        let mut state = self.state.borrow_mut();
        state.set_chat_agent_choice(choice);
        state.save_or_report(&self.events);
    }
}
