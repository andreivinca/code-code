//! The agents the host has, and what a thread runs with: its agent, model, effort and
//! permission mode, as the user picked them.

use agent_chat_model::choice::{AgentChoice, Pick};
use agent_chat_model::completion::bare_commands;
use agent_chat_model::limits::{EarlyReset, PlanLimits, reset_outcome};
use agent_chat_model::names::{COPILOT, harness_name, pretty_model};
use loft_protocol::{DEFAULT_MODEL_SETTING, DefaultModel, ErrorCode, HarnessId, ModelInfo, Request, Response, SlashCommandInfo, Thread, ThreadId};

use super::Store;

/// The agents that may be installed.
const AGENTS: [&str; 6] = [HarnessId::CLAUDE, HarnessId::CODEX, HarnessId::OPENCODE, HarnessId::ANTIGRAVITY, HarnessId::KIRO, COPILOT];

impl Store {
    /// Find out which agents are installed, and the models of those that are.
    pub(super) fn probe_agents(&mut self) {
        for harness in AGENTS.map(|id| HarnessId(id.into())) {
            self.request_result(Request::ProbeHarness { harness: harness.clone() }, move |store, result| {
                if let Ok(Response::HarnessStatus { status }) = result {
                    let installed = status.installed;
                    store.harness_status.insert(harness.clone(), status);
                    if installed {
                        store.ensure_models(harness);
                    }
                }
            });
        }
    }

    /// The agents a thread may run with: the usual two, and the others installed.
    pub fn agents(&self) -> Vec<HarnessId> {
        let installed = |id: &HarnessId| self.harness_status.get(id).is_some_and(|status| status.installed);
        let usual = |id: &HarnessId| [HarnessId::CLAUDE, HarnessId::CODEX].contains(&id.as_str());
        AGENTS.map(|id| HarnessId(id.into())).into_iter().filter(|id| usual(id) || installed(id)).collect()
    }

    /// Ask for the models of `harness`, unless they were asked for on this connection.
    pub fn ensure_models(&mut self, harness: HarnessId) {
        if self.client.is_none() || !self.models_asked.insert(harness.clone()) {
            return;
        }
        self.request_result(Request::ListModels { harness: harness.clone(), refresh: false }, move |store, result| {
            let models = match result {
                Ok(Response::Models { models }) => Ok(models),
                Ok(_) => return,
                Err(error) => Err(error.message),
            };
            if models.is_err() {
                store.models_asked.remove(&harness);
            }
            store.models.insert(harness, models);
        });
    }

    /// The models of `harness`, or why there are none to show.
    pub fn models_of(&self, harness: &HarnessId) -> Result<&[ModelInfo], String> {
        match self.models.get(harness) {
            None => Err("Asking the agent for its models…".into()),
            Some(Err(why)) => Err(format!("Couldn't get the agent's models: {why}")),
            Some(Ok(models)) if models.is_empty() => Err("The agent didn't list any models. It uses its own default.".into()),
            Some(Ok(models)) => Ok(models),
        }
    }

    /// Ask `harness` for its plan's limits, which the host keeps for a moment.
    pub fn load_limits(&mut self, harness: HarnessId) {
        self.request_result(Request::PlanLimits { harness: harness.clone(), refresh: false }, move |store, result| {
            if let Ok(Response::AgentInfo { info }) = result {
                store.limits.insert(harness, PlanLimits::read(&info));
            }
        });
    }

    /// The limits `harness` told last; `None` while it told none.
    pub fn limits_of(&self, harness: &HarnessId) -> Option<&PlanLimits> {
        self.limits.get(harness).filter(|limits| !limits.is_empty())
    }

    /// Use `reset`, an early reset of the limits of the agent of the thread `id`.
    pub fn reset_limits(&mut self, id: &ThreadId, reset: EarlyReset) {
        let Some(harness) = self.thread(id).map(|thread| thread.harness.clone()) else {
            return;
        };
        let body = Request::ResetLimits { harness: harness.clone(), credit: reset.id, key: uuid::Uuid::new_v4().to_string() };
        self.request_result(body, move |store, result| match result {
            Ok(Response::LimitReset { outcome }) => {
                store.say(reset_outcome(outcome));
                store.load_limits(harness);
            }
            Ok(_) => {}
            Err(error) => store.fail(format!("Couldn't reset the limits: {}", error.message)),
        });
    }

    /// The model the thread runs with, as its agent describes it.
    pub fn model_of(&self, thread: &Thread) -> Option<&ModelInfo> {
        let models = self.models_of(&thread.harness).ok()?;
        match &thread.model {
            Some(id) => models.iter().find(|model| model.id == *id || model.resolved_id.as_ref() == Some(id)),
            None => models.iter().find(|model| model.is_default),
        }
    }

    /// What the model `id` of `harness` is called.
    pub fn model_name(&self, harness: &HarnessId, id: &str) -> String {
        let listed = self.models_of(harness).unwrap_or_default().iter().find(|model| model.id == id || model.resolved_id.as_deref() == Some(id));
        listed.map_or_else(|| pretty_model(id), |model| model.display_name.clone())
    }

    /// What the thread's model is called; its agent when the agent chooses the model.
    pub fn model_label(&self, thread: &Thread) -> String {
        match (&thread.model, self.model_of(thread)) {
            (Some(id), _) => self.model_name(&thread.harness, id),
            (None, Some(model)) => model.display_name.clone(),
            (None, None) => harness_name(&thread.harness).into(),
        }
    }

    /// Have the thread `id` run with what the user picked, which new threads run with too.
    pub fn pick(&mut self, id: ThreadId, pick: Pick) {
        let thread_id = id.clone();
        let body = match &pick {
            Pick::Agent(harness) => Request::SetThreadHarness { thread_id, harness: harness.clone(), model: None, effort: None },
            Pick::Model(model) => Request::SetModel { thread_id, model: model.clone() },
            Pick::Effort(effort) => Request::SetEffort { thread_id, effort: effort.clone() },
            Pick::PermissionMode(mode) => Request::SetPermissionMode { thread_id, mode: *mode },
        };
        self.remember_pick(&id, pick);
        self.request(body);
    }

    /// Have the thread `id` run with `model` of another agent, `harness`.
    pub fn pick_model_of(&mut self, id: ThreadId, harness: HarnessId, model: String) {
        self.remember_pick(&id, Pick::Agent(harness.clone()));
        self.remember_pick(&id, Pick::Model(Some(model.clone())));
        self.request(Request::SetThreadHarness { thread_id: id, harness, model: Some(model), effort: None });
    }

    /// Picks made in one thread add up before the host confirms them, so they start from
    /// the last choice while it was made there.
    fn remember_pick(&mut self, id: &ThreadId, pick: Pick) {
        let last = self.kept.choices.get().filter(|_| self.picked_in.as_ref() == Some(id));
        let Some(base) = last.or_else(|| self.thread(id).map(AgentChoice::of)) else {
            return;
        };
        if let Pick::Model(Some(model)) = &pick {
            let default = DefaultModel { agent: base.agent.clone(), model: model.clone() };
            let body = Request::ChangeSetting { key: DEFAULT_MODEL_SETTING.into(), value: serde_json::json!(default), from: None };
            self.request_result(body, |store, result| {
                if let Err(error) = result
                    && error.code != ErrorCode::Unsupported
                {
                    store.fail(format!("Couldn't save the default model: {}", error.message));
                }
            });
        }
        self.kept.choices.set(base.with(pick));
        self.picked_in = Some(id.clone());
    }

    /// Have the thread `id`, just made with `agent`, run with the host's `default` model
    /// and with what was picked for it, else with what was picked last for `agent`.
    pub(super) fn apply_choice(&self, id: &ThreadId, agent: &HarnessId, default: Option<DefaultModel>) {
        let Some(choice) = choice_for_new_thread(self.kept.choices.get(), agent, default) else {
            return;
        };
        let thread_id = || id.clone();
        if choice.model.is_some() {
            self.request(Request::SetModel { thread_id: thread_id(), model: choice.model });
        }
        if choice.effort.is_some() {
            self.request(Request::SetEffort { thread_id: thread_id(), effort: choice.effort });
        }
        if choice.permission_mode.is_some() {
            self.request(Request::SetPermissionMode { thread_id: thread_id(), mode: choice.permission_mode });
        }
    }

    /// The commands the agent of `thread` takes: those it named, else those it offers in
    /// the folder, once they come.
    pub fn commands(&mut self, thread: &Thread) -> Vec<SlashCommandInfo> {
        if !thread.command_info.is_empty() {
            return thread.command_info.clone();
        }
        let key = (thread.harness.clone(), thread.cwd.clone());
        if !self.commands.contains_key(&key) && self.client.is_some() {
            self.commands.insert(key.clone(), None);
            let body = Request::ListCommands { harness: thread.harness.clone(), cwd: thread.cwd.clone() };
            // An agent not installed or signed in lists none, which is no error to show.
            let asked = key.clone();
            self.request_result(body, move |store, result| {
                if let Ok(Response::Commands { commands }) = result {
                    store.commands.insert(asked, Some(commands));
                }
            });
        }
        match self.commands.get(&key) {
            Some(Some(commands)) => commands.clone(),
            _ => bare_commands(&thread.slash_commands),
        }
    }
}

/// What a thread just made with `agent` runs with, after the user's `last` choice in this
/// chat and the host's `default` model, which comes first. An effort goes with its model.
fn choice_for_new_thread(last: Option<AgentChoice>, agent: &HarnessId, default: Option<DefaultModel>) -> Option<AgentChoice> {
    let Some(default) = default else {
        return last.filter(|choice| choice.agent == *agent);
    };
    let last = last.filter(|choice| choice.agent == default.agent);
    let effort = last.as_ref().filter(|choice| choice.model.as_ref() == Some(&default.model)).and_then(|choice| choice.effort.clone());
    Some(AgentChoice { agent: default.agent, model: Some(default.model), effort, permission_mode: last.and_then(|choice| choice.permission_mode) })
}

#[cfg(test)]
impl Store {
    /// As if `harness` had told `limits`.
    pub(crate) fn tell_limits(&mut self, harness: HarnessId, limits: PlanLimits) {
        self.limits.insert(harness, limits);
    }
}

#[cfg(test)]
mod tests {
    use loft_protocol::PermissionMode;

    use super::*;

    #[test]
    fn a_new_thread_follows_the_hosts_default_and_keeps_the_mode() {
        let claude = HarnessId::claude();
        let last = AgentChoice { agent: claude.clone(), model: Some("opus".into()), effort: Some("high".into()), permission_mode: Some(PermissionMode::Auto) };
        let default = |model: &str| Some(DefaultModel { agent: claude.clone(), model: model.into() });
        assert_eq!(choice_for_new_thread(Some(last.clone()), &claude, default("opus")), Some(last.clone()));
        let sonnet = choice_for_new_thread(Some(last.clone()), &claude, default("sonnet")).unwrap();
        assert_eq!((sonnet.model.as_deref(), sonnet.effort, sonnet.permission_mode), (Some("sonnet"), None, Some(PermissionMode::Auto)));
        assert_eq!(choice_for_new_thread(Some(last), &HarnessId("codex".into()), None), None);
    }
}
