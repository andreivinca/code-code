//! What the user last picked in a chat for a thread's agent (the agent, its model,
//! effort and permission mode): the engine remembers it between sessions, and the
//! chat's new threads start with it.

use agent_chat_ui::agent_choice::{AgentChoice, AgentChoices};
use code_code_core::Ide;
use code_code_core::runtime::Model;
use code_code_core::state::ChatAgentChoice;
use loft_protocol::{HarnessId, PermissionMode};
use serde_json::{Value, json};

/// The last choice in the chat of a folder of a machine.
pub(super) struct ChatAgentChoices {
    /// The engine, which remembers it.
    ide: Model<Ide>,
    /// The machine the chat's agents work on; `None` for this one.
    machine: Option<String>,
    /// The chat's folder there.
    dir: String,
}

impl ChatAgentChoices {
    /// The last choice in the chat of folder `dir` on `machine` (this one for `None`),
    /// as `ide` remembers it.
    pub(super) fn new(ide: Model<Ide>, machine: Option<String>, dir: String) -> Self {
        Self { ide, machine, dir }
    }
}

impl AgentChoices for ChatAgentChoices {
    fn get(&self) -> Option<AgentChoice> {
        let choice = self.ide.read().chat_agent_choice(self.machine.as_deref(), &self.dir)?;
        Some(AgentChoice {
            agent: HarnessId(choice.agent),
            model: choice.model,
            effort: choice.effort,
            permission_mode: choice.permission_mode.and_then(|mode| serde_json::from_value(json!(mode)).ok()),
        })
    }

    fn set(&self, choice: AgentChoice) {
        let choice = ChatAgentChoice {
            machine: self.machine.clone(),
            dir: self.dir.clone(),
            agent: choice.agent.0,
            model: choice.model,
            effort: choice.effort,
            permission_mode: choice.permission_mode.and_then(mode_name),
        };
        self.ide.update(|ide| ide.set_chat_agent_choice(choice));
    }
}

/// `mode` as the protocol names it (`auto`, `full-access`, ...).
fn mode_name(mode: PermissionMode) -> Option<String> {
    match serde_json::to_value(mode) {
        Ok(Value::String(name)) => Some(name),
        _ => None,
    }
}
