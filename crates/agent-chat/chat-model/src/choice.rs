//! What the user last picked in the chat for a thread's agent: the agent, its model,
//! effort and permission mode. The program that shows the chat may keep it between
//! sessions ([`AgentChoices`]).

use std::cell::RefCell;

use loft_protocol::{HarnessId, PermissionMode, Thread};

/// An agent and what it runs with, as the user picked them.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AgentChoice {
    pub agent: HarnessId,
    /// Its model; the agent's default when `None`.
    pub model: Option<String>,
    /// Its reasoning effort; the model's default when `None`.
    pub effort: Option<String>,
    /// Its permission mode; the agent's default when `None`.
    pub permission_mode: Option<PermissionMode>,
}

impl AgentChoice {
    /// What `thread` runs with.
    pub fn of(thread: &Thread) -> Self {
        Self {
            agent: thread.harness.clone(),
            model: thread.model.clone(),
            effort: thread.effort.clone(),
            permission_mode: thread.permission_mode,
        }
    }

    /// This choice with `pick` made: another agent starts on its default model and effort.
    pub fn with(mut self, pick: Pick) -> Self {
        match pick {
            Pick::Agent(agent) => {
                self.agent = agent;
                self.model = None;
                self.effort = None;
            }
            Pick::Model(model) => self.model = model,
            Pick::Effort(effort) => self.effort = effort,
            Pick::PermissionMode(mode) => self.permission_mode = mode,
        }
        self
    }
}

/// What the user picked for a thread.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Pick {
    Agent(HarnessId),
    Model(Option<String>),
    Effort(Option<String>),
    PermissionMode(Option<PermissionMode>),
}

/// What keeps the user's last choice in the chat.
pub trait AgentChoices {
    /// The last choice, when the user made one.
    fn get(&self) -> Option<AgentChoice>;

    /// Make `choice` the last choice.
    fn set(&self, choice: AgentChoice);
}

/// The last choice kept for as long as the chat is open: for a program that keeps none.
#[derive(Default)]
pub struct KeptInMemory(RefCell<Option<AgentChoice>>);

impl AgentChoices for KeptInMemory {
    fn get(&self) -> Option<AgentChoice> {
        self.0.borrow().clone()
    }

    fn set(&self, choice: AgentChoice) {
        *self.0.borrow_mut() = Some(choice);
    }
}

#[cfg(test)]
mod tests {
    use loft_protocol::{HarnessId, PermissionMode};

    use super::{AgentChoice, Pick};

    fn opus() -> AgentChoice {
        AgentChoice {
            agent: HarnessId::claude(),
            model: Some("opus".into()),
            effort: Some("high".into()),
            permission_mode: Some(PermissionMode::Auto),
        }
    }

    #[test]
    fn a_pick_changes_only_what_it_picks() {
        let picked = opus().with(Pick::Effort(Some("low".into()))).with(Pick::PermissionMode(Some(PermissionMode::FullAccess)));
        assert_eq!(picked, AgentChoice { effort: Some("low".into()), permission_mode: Some(PermissionMode::FullAccess), ..opus() });
    }

    #[test]
    fn another_agent_starts_on_its_defaults_and_keeps_the_mode() {
        let picked = opus().with(Pick::Agent(HarnessId("codex".into())));
        assert_eq!(
            picked,
            AgentChoice { agent: HarnessId("codex".into()), model: None, effort: None, permission_mode: Some(PermissionMode::Auto) }
        );
    }
}
