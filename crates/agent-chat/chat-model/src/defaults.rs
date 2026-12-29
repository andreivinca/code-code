//! What new threads start with on a host: the model and permission mode the user last
//! picked there, in whichever chat and program.

use loft_client::Client;
use loft_protocol::{DEFAULT_MODEL_SETTING, DEFAULT_PERMISSION_MODE_SETTING, DefaultModel, HarnessId, PermissionMode, Request, Response};
use serde_json::{Value, json};

use crate::choice::{AgentChoice, Pick};

/// What the user last picked on a host.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct HostDefaults {
    /// The model, with its agent; `None` when none was picked.
    pub model: Option<DefaultModel>,
    /// The permission mode, `Some(None)` being the agent's default; `None` when none was
    /// picked, or the host is too old to keep it.
    pub permission_mode: Option<Option<PermissionMode>>,
}

impl HostDefaults {
    /// What `client`'s host keeps now; nothing when it is too old to keep any.
    pub async fn read(client: &Client) -> Self {
        match client.request(Request::GetSettings).await {
            Ok(Response::Json { value }) => Self::of(&value),
            _ => Self::default(),
        }
    }

    fn of(settings: &Value) -> Self {
        Self {
            model: settings.get(DEFAULT_MODEL_SETTING).and_then(|value| serde_json::from_value(value.clone()).ok()),
            permission_mode: settings.get(DEFAULT_PERMISSION_MODE_SETTING).and_then(|value| serde_json::from_value(value.clone()).ok()),
        }
    }

    /// What a thread just made with `agent` runs with: these come before the chat's `last`
    /// choice, which counts only for its own agent. An effort goes with its model.
    pub fn choice(self, agent: &HarnessId, last: Option<AgentChoice>) -> AgentChoice {
        let agent = self.model.as_ref().map_or(agent, |model| &model.agent).clone();
        let last = last.filter(|choice| choice.agent == agent);
        let permission_mode = self.permission_mode.unwrap_or_else(|| last.as_ref().and_then(|choice| choice.permission_mode));
        let (model, effort) = match (self.model, last) {
            (Some(default), last) => {
                let effort = last.filter(|choice| choice.model.as_ref() == Some(&default.model)).and_then(|choice| choice.effort);
                (Some(default.model), effort)
            }
            (None, Some(last)) => (last.model, last.effort),
            (None, None) => (None, None),
        };
        AgentChoice { agent, model, effort, permission_mode }
    }
}

/// What has the host keep `pick`, made for a thread of `agent`, for new threads; `None`
/// for what it does not keep.
pub fn keep_on_host(agent: &HarnessId, pick: &Pick) -> Option<Request> {
    let (key, value) = match pick {
        Pick::Model(Some(model)) => (DEFAULT_MODEL_SETTING, json!(DefaultModel { agent: agent.clone(), model: model.clone() })),
        Pick::PermissionMode(mode) => (DEFAULT_PERMISSION_MODE_SETTING, json!(mode)),
        Pick::Agent(_) | Pick::Model(None) | Pick::Effort(_) => return None,
    };
    Some(Request::ChangeSetting { key: key.into(), value, from: None })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn last() -> AgentChoice {
        AgentChoice { agent: HarnessId::claude(), model: Some("opus".into()), effort: Some("high".into()), permission_mode: Some(PermissionMode::Auto) }
    }

    fn model(agent: &str, model: &str) -> Option<DefaultModel> {
        Some(DefaultModel { agent: HarnessId(agent.into()), model: model.into() })
    }

    #[test]
    fn a_new_thread_follows_the_hosts_model_and_an_effort_goes_with_its_model() {
        let claude = HarnessId::claude();
        let on = |name: &str| HostDefaults { model: model(HarnessId::CLAUDE, name), permission_mode: None }.choice(&claude, Some(last()));
        assert_eq!(on("opus"), last());
        assert_eq!(on("sonnet"), AgentChoice { model: Some("sonnet".into()), effort: None, ..last() });
    }

    #[test]
    fn the_hosts_permission_mode_counts_in_every_chat_and_for_every_agent() {
        let host = |mode| HostDefaults { model: model("codex", "gpt"), permission_mode: Some(mode) };
        for kept in [None, Some(last())] {
            let choice = host(Some(PermissionMode::FullAccess)).choice(&HarnessId::claude(), kept);
            assert_eq!(choice, AgentChoice { agent: HarnessId("codex".into()), model: Some("gpt".into()), effort: None, permission_mode: Some(PermissionMode::FullAccess) });
        }
        let without_model = HostDefaults { model: None, permission_mode: Some(None) }.choice(&HarnessId::claude(), Some(last()));
        assert_eq!(without_model, AgentChoice { permission_mode: None, ..last() }, "the agent's default was picked last");
    }

    #[test]
    fn a_host_that_keeps_nothing_leaves_the_chats_last_choice_to_its_agent() {
        assert_eq!(HostDefaults::default().choice(&HarnessId::claude(), Some(last())), last());
        let codex = HarnessId("codex".into());
        assert_eq!(HostDefaults::default().choice(&codex, Some(last())), AgentChoice { agent: codex, model: None, effort: None, permission_mode: None });
    }

    #[test]
    fn a_mode_never_picked_is_not_the_agents_default() {
        assert_eq!(HostDefaults::of(&json!({ DEFAULT_MODEL_SETTING: null })), HostDefaults::default());
        assert_eq!(HostDefaults::of(&json!({ DEFAULT_PERMISSION_MODE_SETTING: null })).permission_mode, Some(None));
        assert_eq!(HostDefaults::of(&json!({ DEFAULT_PERMISSION_MODE_SETTING: "auto" })).permission_mode, Some(Some(PermissionMode::Auto)));
    }
}
