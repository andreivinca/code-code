//! Reaching the agent-chat host of a machine, which runs the agents of its projects.

use super::Ide;
use crate::chat::{self, ChatLink};
use crate::plugin::remote::LocalFuture;

impl Ide {
    /// A connection to the agent-chat host of `machine`, one added (this machine's for
    /// `None`), which starts the host there when none runs.
    pub fn open_chat(&self, machine: Option<&str>) -> LocalFuture<anyhow::Result<ChatLink>> {
        let Some(name) = machine else {
            return Box::pin(std::future::ready(chat::open_here()));
        };
        match self.machine(name) {
            Some(machine) => machine.open_chat(),
            None => {
                let error = anyhow::anyhow!("No machine {name} is added");
                Box::pin(std::future::ready(Err(error)))
            }
        }
    }
}
