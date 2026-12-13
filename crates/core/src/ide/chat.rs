//! Reaching the agent-chat host of a machine, which runs the agents of its projects
//! and of its Lead.

use std::path::PathBuf;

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

    /// The folder the agents of the Lead of `machine` work in: the home folder there
    /// (this machine's for `None`), which another machine says once connected.
    pub fn lead_dir(&self, machine: Option<&str>) -> anyhow::Result<PathBuf> {
        let Some(name) = machine else {
            return dirs::home_dir().ok_or_else(|| anyhow::anyhow!("This machine has no home folder"));
        };
        let machine = self.machine(name).ok_or_else(|| anyhow::anyhow!("No machine {name} is added"))?;
        machine.home().ok_or_else(|| anyhow::anyhow!("{name} has not said its home folder: it is not connected"))
    }
}
