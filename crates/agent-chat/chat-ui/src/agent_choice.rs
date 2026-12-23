//! What the user last picked in the chat for a thread's agent: the agent, its model,
//! effort and permission mode. The chat's new threads start with it. The program that
//! shows the chat may keep it between sessions ([`AgentChoices`]).

use std::rc::Rc;

pub(crate) use agent_chat_model::choice::Pick;
pub use agent_chat_model::choice::{AgentChoice, AgentChoices, KeptInMemory};
use gpui_kit::Context;
use loft_protocol::{DEFAULT_MODEL_SETTING, DefaultModel, ErrorCode, HarnessId, Request, ThreadId};

use crate::store::AppStore;

impl AppStore {
    /// Have `choices` keep the user's last choice, in place of keeping it only while
    /// the chat is open.
    pub fn set_agent_choices(&mut self, choices: Rc<dyn AgentChoices>) {
        self.agent_choices = choices;
    }

    /// Remember that the user picked `pick` for `thread`. Picks made one after another
    /// in the same thread build on each other, since the host tells the thread's new
    /// settings only after it has taken them.
    pub(crate) fn remember_pick(&mut self, thread: &ThreadId, pick: Pick, cx: &mut Context<Self>) {
        let last = self.agent_choices.get().filter(|_| self.picked_in.as_ref() == Some(thread));
        let base = last.or_else(|| {
            let state = self.threads.get(thread)?.read(cx);
            Some(AgentChoice::of(&state.model.as_ref()?.thread))
        });
        let Some(base) = base else {
            return;
        };
        // Only a model selection changes the machine default. Replaying a
        // choice, changing effort or editing permissions must leave it alone.
        if let Pick::Model(Some(model)) = &pick {
            let choice = DefaultModel { agent: base.agent.clone(), model: model.clone() };
            let request = Request::ChangeSetting {
                key: DEFAULT_MODEL_SETTING.into(),
                value: serde_json::json!(choice),
                from: None,
            };
            self.request_result(request, cx, |store, result, cx| {
                if let Err(err) = result && err.code != ErrorCode::Unsupported {
                    store.toast_error(format!("Couldn't save the default model: {}", err.message), cx);
                }
            });
        }
        self.agent_choices.set(base.with(pick));
        self.picked_in = Some(thread.clone());
    }

    /// The agent a new thread of the chat starts with: the one last picked, else `agent`.
    pub(crate) fn agent_for_new_thread(&self, agent: HarnessId) -> HarnessId {
        self.agent_choices.get().map_or(agent, |choice| choice.agent)
    }

    /// The host's last selection takes precedence over an older chat choice.
    /// Effort is model-specific and permissions never travel between chats.
    pub(crate) fn apply_choice(&mut self, thread: &ThreadId, agent: &HarnessId, default: Option<DefaultModel>, cx: &mut Context<Self>) {
        let local = self.agent_choices.get();
        let choice = match default {
            Some(default) => {
                let local = local.filter(|choice| choice.agent == default.agent);
                AgentChoice {
                    effort: local.as_ref().filter(|choice| choice.model.as_ref() == Some(&default.model)).and_then(|choice| choice.effort.clone()),
                    permission_mode: local.and_then(|choice| choice.permission_mode),
                    agent: default.agent,
                    model: Some(default.model),
                }
            }
            None => {
                let Some(choice) = local.filter(|choice| &choice.agent == agent) else {
                    return;
                };
                choice
            }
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
