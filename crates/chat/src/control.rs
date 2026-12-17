//! The rest of what the Chat panel does with a thread, for code-code's MCP tools:
//! what it runs with (agent, model, effort, permission mode), its title, the models
//! an agent offers, answering its approvals and questions, its queue, trying a turn
//! again, and the agent's reports about itself.

use std::path::Path;

pub use agent_chat_connect::WorkIn;
use agent_chat_connect::{prepare_thread_workspace, set_thread_branch, set_thread_workspace};
use code_code_core::chat::ChatLink;
use loft_client::Client;
use loft_protocol::{
    AgentInfoKind, Attachment, DecisionKind, HarnessId, PermissionMode, Request, RequestId, RequestReply, Response, ThreadId, TurnId,
};
use serde_json::{Value, json};

use crate::runtime;
use crate::threads::{Chat, connect, json_of, thread_or_latest};

/// What a thread runs with, as the composer's pickers set it. `None` leaves it as it
/// is; `Some(None)` goes back to the default.
#[derive(Default)]
pub struct Settings {
    /// The agent, switched between turns.
    pub agent: Option<HarnessId>,
    pub model: Option<Option<String>>,
    pub effort: Option<Option<String>>,
    pub permission_mode: Option<Option<PermissionMode>>,
}

/// Where a thread made with its project's commit pinned works, as the menu of its top
/// row sets it. `None` leaves each as it is.
#[derive(Default)]
pub struct Place {
    /// The project's checkout or a worktree, which it may change until its first message.
    pub work_in: Option<WorkIn>,
    /// The branch it works on, switched while it does not work.
    pub branch: Option<String>,
}

/// What to do with a message waiting in a thread's queue.
pub enum QueueAction {
    /// Take it out.
    Remove { id: u64 },
    /// Move it where the message `to` is.
    Move { id: u64, to: u64 },
    /// Send it now, into the running turn or as the next.
    SendNow { id: u64 },
}

/// Change what `thread` of `chat` runs with as `settings` say, its title to
/// `title`, whether it carries on by itself once its agent's usage limit resets, and
/// where it works (`place`): a worktree of its own, made at once (on the branch asked
/// for) unless it was made before, one of its project's repository made before, or its
/// project's checkout, and the branch its folder is on; answers the thread's id.
pub async fn configure(
    link: ChatLink,
    chat: Chat,
    thread: Option<String>,
    settings: Settings,
    title: Option<String>,
    resume_at_reset: Option<bool>,
    place: Place,
) -> anyhow::Result<Value> {
    runtime::run(async move {
        let client = connect(link).await?;
        let thread_id = thread_or_latest(&client, &chat, thread).await?;
        if let Some(work_in) = &place.work_in {
            set_thread_workspace(&client, thread_id.clone(), work_in).await?;
        }
        if let Some(branch) = place.branch {
            set_thread_branch(&client, thread_id.clone(), Some(branch)).await?;
        }
        if place.work_in == Some(WorkIn::NewWorktree) {
            prepare_thread_workspace(&client, thread_id.clone()).await?;
        }
        apply(&client, &thread_id, settings).await?;
        if let Some(title) = title {
            client.request(Request::RenameThread { thread_id: thread_id.clone(), title }).await?;
        }
        if let Some(on) = resume_at_reset {
            client.request(Request::ResumeAtReset { thread_id: thread_id.clone(), on }).await?;
        }
        Ok(json!({ "thread_id": thread_id }))
    })
    .await
}

/// The models `agent` offers, with the efforts each accepts.
pub async fn models(link: ChatLink, agent: String) -> anyhow::Result<Value> {
    runtime::run(async move {
        let client = connect(link).await?;
        let Response::Models { models } = client.request(Request::ListModels { harness: HarnessId(agent), refresh: false }).await? else {
            anyhow::bail!("The chat's host did not answer with the agent's models");
        };
        Ok(serde_json::to_value(models)?)
    })
    .await
}

/// Answer `request`, an approval or a question the agent of `thread` of `chat` waits
/// on, with `decision` and what `reply` says.
pub async fn respond(
    link: ChatLink,
    chat: Chat,
    thread: Option<String>,
    request: String,
    decision: DecisionKind,
    reply: Option<RequestReply>,
) -> anyhow::Result<Value> {
    runtime::run(async move {
        let client = connect(link).await?;
        let thread_id = thread_or_latest(&client, &chat, thread).await?;
        let request_id = RequestId(request);
        client.request(Request::RespondRequest { thread_id: thread_id.clone(), request_id: request_id.clone(), decision, reply }).await?;
        Ok(json!({ "thread_id": thread_id, "request_id": request_id, "decision": decision }))
    })
    .await
}

/// Do `action` with a message in the queue of `thread` of `chat`.
pub async fn queue(link: ChatLink, chat: Chat, thread: Option<String>, action: QueueAction) -> anyhow::Result<Value> {
    runtime::run(async move {
        let client = connect(link).await?;
        let thread_id = thread_or_latest(&client, &chat, thread).await?;
        let request = match action {
            QueueAction::Remove { id } => Request::Dequeue { thread_id: thread_id.clone(), id },
            QueueAction::Move { id, to } => Request::MoveQueued { thread_id: thread_id.clone(), id, to },
            QueueAction::SendNow { id } => Request::SendQueued { thread_id: thread_id.clone(), id },
        };
        client.request(request).await?;
        Ok(json!({ "thread_id": thread_id }))
    })
    .await
}

/// Send what was asked in `turn` of `thread` of `chat` again, as a new turn; its last turn when it names none.
pub async fn retry(link: ChatLink, chat: Chat, thread: Option<String>, turn: Option<String>) -> anyhow::Result<Value> {
    runtime::run(async move {
        let client = connect(link).await?;
        let thread_id = thread_or_latest(&client, &chat, thread).await?;
        let turn_id = match turn {
            Some(turn) => TurnId(turn),
            None => last_turn(&client, &thread_id).await?,
        };
        client.request(Request::RetryTurn { thread_id: thread_id.clone(), turn_id: turn_id.clone() }).await?;
        Ok(json!({ "thread_id": thread_id, "turn_id": turn_id }))
    })
    .await
}

/// The report of `kind` the agent of `thread` of `chat` gives about itself.
pub async fn agent_info(link: ChatLink, chat: Chat, thread: Option<String>, kind: AgentInfoKind) -> anyhow::Result<Value> {
    runtime::run(async move {
        let client = connect(link).await?;
        let thread_id = thread_or_latest(&client, &chat, thread).await?;
        let Response::AgentInfo { info } = client.request(Request::AgentInfo { thread_id, kind }).await? else {
            anyhow::bail!("The chat's host did not answer with the agent's report");
        };
        Ok(info)
    })
    .await
}

/// The file at `path` (relative to the folder `dir`), to send with a message: a
/// picture the agent sees for a PNG, JPEG, GIF or WebP, else a file it reads.
pub fn attachment(dir: &str, path: &str) -> anyhow::Result<Attachment> {
    let path = Path::new(dir).join(path);
    let data = std::fs::read(&path).map_err(|error| anyhow::anyhow!("Could not read {}: {error}", path.display()))?;
    let name = path.file_name().map(|name| name.to_string_lossy().into_owned()).unwrap_or_default();
    Ok(Attachment { mime: mime_of(&name).to_string(), name, data: data.into() })
}

/// Change what `thread_id` runs with as `settings` say.
pub(crate) async fn apply(client: &Client, thread_id: &ThreadId, settings: Settings) -> anyhow::Result<()> {
    let Settings { agent, model, effort, permission_mode } = settings;
    let thread_id = thread_id.clone();
    if let Some(harness) = agent {
        let request = Request::SetThreadHarness { thread_id: thread_id.clone(), harness, model: model.clone().flatten(), effort: effort.clone().flatten() };
        client.request(request).await?;
    } else {
        if let Some(model) = model {
            client.request(Request::SetModel { thread_id: thread_id.clone(), model }).await?;
        }
        if let Some(effort) = effort {
            client.request(Request::SetEffort { thread_id: thread_id.clone(), effort }).await?;
        }
    }
    if let Some(mode) = permission_mode {
        client.request(Request::SetPermissionMode { thread_id, mode }).await?;
    }
    Ok(())
}

/// The id of the last turn of `thread_id`.
async fn last_turn(client: &Client, thread_id: &ThreadId) -> anyhow::Result<TurnId> {
    let outcome = json_of(client.request(Request::ThreadOutcome { thread_id: thread_id.clone(), from: None }).await?)?;
    let turn = outcome["last_turn"]["turn_id"].as_str().ok_or_else(|| anyhow::anyhow!("The thread has no turn yet"))?;
    Ok(TurnId(turn.to_string()))
}

/// The MIME type an attachment named `name` is sent as.
fn mime_of(name: &str) -> &'static str {
    let extension = Path::new(name).extension().and_then(|extension| extension.to_str()).map(str::to_ascii_lowercase);
    match extension.as_deref() {
        Some("png") => "image/png",
        Some("jpg" | "jpeg") => "image/jpeg",
        Some("gif") => "image/gif",
        Some("webp") => "image/webp",
        Some("pdf") => "application/pdf",
        Some("txt" | "md" | "csv" | "tsv" | "log" | "json" | "xml" | "html" | "yaml" | "yml") => "text/plain",
        _ => "application/octet-stream",
    }
}
