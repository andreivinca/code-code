//! What the user last picked in the chat for a thread's agent: the agent, its model,
//! effort and permission mode. The chat's new threads start with it. The program that
//! shows the chat may keep it between sessions ([`AgentChoices`]).

use std::cell::RefCell;
use std::rc::Rc;

use gpui_kit::{App, Context};
use loft_protocol::{HarnessId, PermissionMode, Request, Thread, ThreadId};

use crate::store::AppStore;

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
    fn of(thread: &Thread) -> Self {
        Self {
            agent: thread.harness.clone(),
            model: thread.model.clone(),
            effort: thread.effort.clone(),
            permission_mode: thread.permission_mode,
        }
    }

    /// This choice with `pick` made: another agent starts on its default model and effort.
    fn with(mut self, pick: Pick) -> Self {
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
pub(crate) enum Pick {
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

impl AppStore {
    /// Have `choices` keep the user's last choice, in place of keeping it only while
    /// the chat is open.
    pub fn set_agent_choices(&mut self, choices: Rc<dyn AgentChoices>) {
        self.agent_choices = choices;
    }

    /// Remember that the user picked `pick` for `thread`. Picks made one after another
    /// in the same thread build on each other, since the host tells the thread's new
    /// settings only after it has taken them.
    pub(crate) fn remember_pick(&mut self, thread: &ThreadId, pick: Pick, cx: &App) {
        let last = self.agent_choices.get().filter(|_| self.picked_in.as_ref() == Some(thread));
        let base = last.or_else(|| {
            let state = self.threads.get(thread)?.read(cx);
            Some(AgentChoice::of(&state.model.as_ref()?.thread))
        });
        let Some(base) = base else {
            return;
        };
        self.agent_choices.set(base.with(pick));
        self.picked_in = Some(thread.clone());
    }

    /// The agent a new thread of the chat starts with: the one last picked, else `agent`.
    pub(crate) fn agent_for_new_thread(&self, agent: HarnessId) -> HarnessId {
        self.agent_choices.get().map_or(agent, |choice| choice.agent)
    }

    /// Give `thread`, new with `agent`, the model, effort and permission mode last
    /// picked, when they were picked for that agent.
    pub(crate) fn apply_choice(&mut self, thread: &ThreadId, agent: &HarnessId, cx: &mut Context<Self>) {
        let Some(choice) = self.agent_choices.get().filter(|choice| &choice.agent == agent) else {
            return;
        };
        if choice.model.is_some() {
            self.request(Request::SetModel { thread_id: thread.clone(), model: choice.model }, cx, |_, _, _| {});
        }
        if choice.effort.is_some() {
            self.request(Request::SetEffort { thread_id: thread.clone(), effort: choice.effort }, cx, |_, _, _| {});
        }
        if choice.permission_mode.is_some() {
            let mode = choice.permission_mode;
            self.request(Request::SetPermissionMode { thread_id: thread.clone(), mode }, cx, |_, _, _| {});
        }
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
