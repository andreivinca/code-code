//! Whose threads a chat lists and makes ([`ChatScope`]), and how the host makes the new
//! ones ([`CreationState`], [`Making`]).

use loft_client::Client;
use loft_protocol::{HarnessId, IdeBinding, Thread, ThreadId};

/// Whose threads a chat lists, and how its new threads are made.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ChatScope {
    /// A chat of its folder alone (a window of its own, a client that only watches):
    /// every thread of the folder; a new one is bound to nothing.
    Standalone,
    /// A machine's Lead: the Lead's threads, and those of its folder made before the
    /// host recorded who made them; a new one is the Lead's.
    Lead,
    /// The chat of the IDE project opened as `project_path` (a project file or a
    /// folder), of `kind`: its threads, and those of its folder bound to no project; a
    /// new one is made as its [`CreationState`] says.
    Project { project_path: String, kind: String },
}

impl ChatScope {
    /// Whether the chat lists `thread`, one of its folder.
    pub fn holds(&self, thread: &Thread) -> bool {
        match self {
            ChatScope::Standalone => true,
            ChatScope::Lead => thread.belongs_to_lead(),
            ChatScope::Project { project_path, kind } => {
                thread.belongs_to_project(project_path, Some(kind))
            }
        }
    }
}

/// How the user's new threads of a project's chat are made, as the program showing the
/// chat says.
#[derive(Clone, Debug, PartialEq)]
pub enum CreationState {
    /// The program is finding out: the user's last gesture waits for it.
    Loading,
    /// Bound to `binding`, each with the request id of its gesture. A `pinned` one
    /// works in the project's checkout and may move to a worktree of its own, from the
    /// commit the checkout's branch is at when the thread is made.
    Ready { binding: IdeBinding, pinned: bool },
    /// As the user chooses each time, in the program
    /// (the chat's `ConfigureThread` event),
    /// which answers with `start_configured`.
    Asks,
    /// None can be made now, for this reason; nothing is made in its place.
    Refused(String),
}

/// A user's gesture asking for a new thread: its request id, made as the gesture
/// starts and kept through every retry, so the host makes one thread for it however
/// often it is asked, the folder the thread starts in and the agent it starts with.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NewThreadRequest {
    pub request_id: String,
    pub dir: String,
    pub harness: HarnessId,
}

impl NewThreadRequest {
    /// The request of a gesture starting now, for a thread in `dir` with `harness`.
    pub fn new(dir: String, harness: HarnessId) -> Self {
        Self {
            request_id: uuid::Uuid::new_v4().to_string(),
            dir,
            harness,
        }
    }
}

/// How the host makes a new thread.
pub enum Making {
    /// In its folder, bound to nothing.
    Unbound,
    /// The Lead's.
    Lead,
    /// Bound to `binding`; made with the commit of its project's branch pinned when
    /// `pinned`.
    Bound { binding: IdeBinding, pinned: bool },
}

impl Making {
    /// The thread `client`'s host makes for `request` as this says; the same one each
    /// time it is asked again for the same bound request.
    pub async fn start(
        self,
        client: &Client,
        request: NewThreadRequest,
    ) -> anyhow::Result<ThreadId> {
        let NewThreadRequest {
            request_id,
            dir,
            harness,
        } = request;
        match self {
            Making::Unbound => agent_chat_connect::start_thread(client, dir, harness).await,
            Making::Lead => Ok(agent_chat_connect::start_lead_thread(client, dir, harness)
                .await?
                .id),
            Making::Bound { binding, pinned } => {
                let binding = IdeBinding {
                    request_id,
                    ..binding
                };
                let made = if pinned {
                    agent_chat_connect::start_worktree_thread(client, dir, harness, binding).await
                } else {
                    agent_chat_connect::start_bound_thread(client, dir, harness, binding).await
                };
                Ok(made?.id)
            }
        }
    }
}

/// Waiting for the workspace snapshot or the plugin, asking the user, waiting
/// to deliver their exact choice after reconnect, or waiting for the host's reply.
pub enum PendingCreation {
    Waiting(NewThreadRequest),
    Configuring(String),
    Configured(NewThreadRequest, Making),
    Starting(String),
}

#[cfg(test)]
mod tests {
    use super::*;
    use loft_protocol::ChatRole;

    fn thread(role: Option<ChatRole>, bound_to: Option<(&str, &str)>) -> Thread {
        let mut thread: Thread = serde_json::from_value(serde_json::json!({
            "id": "t", "project_id": "p", "title": "t", "harness": "claude", "cwd": "/src",
            "status": "idle", "created_at_ms": 0, "updated_at_ms": 0,
        }))
        .unwrap();
        thread.role = role;
        thread.ide_binding = bound_to.map(|(project_path, project_kind)| IdeBinding {
            project_path: project_path.into(),
            project_kind: project_kind.into(),
            choice: "local".into(),
            provisioning: "reuse_original".into(),
            settings: None,
            label: None,
            files: true,
            request_id: "r".into(),
            made_as: None,
        });
        thread
    }

    /// Two solutions of one folder list their own threads and those bound to none; the
    /// Lead lists its own and those made before the host recorded who made them, never
    /// a project's.
    #[test]
    fn each_chat_of_a_folder_holds_its_own_threads() {
        let api = ChatScope::Project {
            project_path: "/src/Api.slnx".into(),
            kind: "dotnet".into(),
        };
        let web = ChatScope::Project {
            project_path: "/src/Web.slnx".into(),
            kind: "dotnet".into(),
        };
        let of_api = thread(Some(ChatRole::Project), Some(("/src/Api.slnx", "dotnet")));
        let of_api_as_folder = thread(Some(ChatRole::Project), Some(("/src/Api.slnx", "folder")));
        let unbound = thread(Some(ChatRole::Project), None);
        let legacy = thread(None, None);
        let lead = thread(Some(ChatRole::Lead), None);

        assert!(api.holds(&of_api) && !web.holds(&of_api) && !ChatScope::Lead.holds(&of_api));
        assert!(!api.holds(&of_api_as_folder));
        assert!(api.holds(&unbound) && web.holds(&unbound) && !ChatScope::Lead.holds(&unbound));
        assert!(api.holds(&legacy) && ChatScope::Lead.holds(&legacy));
        assert!(!api.holds(&lead) && ChatScope::Lead.holds(&lead));
        assert!([of_api, unbound, legacy, lead]
            .iter()
            .all(|thread| ChatScope::Standalone.holds(thread)));
    }
}
