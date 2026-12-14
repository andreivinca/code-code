//! What agents do with a project's chat (code-code's MCP tools): its threads, sending
//! a message, how a thread stands and what was said, stopping it; [`crate::control`]
//! has the rest of what the Chat panel does. Each call connects
//! to the host through a [`ChatLink`] of its own and runs on the chat's runtime.

use std::time::{Duration, Instant};

use agent_chat_connect::{latest_thread, start_thread};
use code_code_core::chat::ChatLink;
use loft_client::Client;
use loft_protocol::{Attachment, ClientKind, HarnessId, ReadDetail, Request, Response, ThreadId};
use serde_json::{Value, json};

use crate::control::{Settings, apply};
use crate::link::stream;
use crate::runtime;

/// How often a wait looks at the thread again.
const POLL: Duration = Duration::from_secs(1);

/// The statuses of a thread whose agent is still at work.
const WORKING: [&str; 2] = ["running", "waiting_on_background_work"];

/// The agent a new thread runs when the call names none.
pub const DEFAULT_AGENT: &str = HarnessId::CLAUDE;

/// Which thread of a project's folder a message goes to.
pub enum Thread {
    /// The one with this id.
    Id(String),
    /// The one that changed last; a new one with this agent when there is none.
    Latest { agent: String },
    /// A new one with this agent.
    New { agent: String },
}

/// The threads of the folder `dir` and the threads `elsewhere` its chat started in other
/// folders, the one that changed last first.
pub async fn list(link: ChatLink, dir: String, elsewhere: Vec<String>) -> anyhow::Result<Value> {
    runtime::run(async move {
        let client = connect(link).await?;
        let project_id = project_of(&client, dir).await?;
        let request = Request::ListThreads { query: None, project_id: Some(project_id), from: None };
        let own = json_of(client.request(request).await?)?;
        if elsewhere.is_empty() {
            return Ok(own);
        }
        let all = json_of(client.request(Request::ListThreads { query: None, project_id: None, from: None }).await?)?;
        Ok(with_threads_elsewhere(own, &all, &elsewhere))
    })
    .await
}

/// The threads `own` with those of `all` whose ids are among `elsewhere`, the one that
/// changed last first.
fn with_threads_elsewhere(own: Value, all: &Value, elsewhere: &[String]) -> Value {
    let id = |row: &Value| row["thread_id"].as_str().unwrap_or_default().to_string();
    let mut rows = own.as_array().cloned().unwrap_or_default();
    let started: Vec<Value> = all
        .as_array()
        .into_iter()
        .flatten()
        .filter(|row| elsewhere.contains(&id(row)) && !rows.iter().any(|listed| id(listed) == id(row)))
        .cloned()
        .collect();
    rows.extend(started);
    rows.sort_by_key(|row| std::cmp::Reverse(row["updated_at_ms"].as_i64().unwrap_or_default()));
    Value::Array(rows)
}

/// A message for a thread's agent, as the composer sends it.
pub struct Message {
    pub text: String,
    /// Files and pictures sent with it.
    pub attachments: Vec<Attachment>,
    /// Into the running turn, which the agent takes in at its next step, instead of
    /// queued after it.
    pub steer: bool,
}

/// Send `message` to `thread` of the folder `dir`, queued after what its agent works
/// on unless it steers, the thread first changed as `settings` say; answers the
/// thread's id.
pub async fn send(link: ChatLink, dir: String, thread: Thread, message: Message, settings: Settings) -> anyhow::Result<Value> {
    runtime::run(async move {
        let client = connect(link).await?;
        let (thread_id, settings) = match thread {
            Thread::Id(id) => (ThreadId(id), settings),
            Thread::Latest { agent } => (latest_thread(&client, dir, HarnessId(agent)).await?, settings),
            Thread::New { agent } => (start_thread(&client, dir, HarnessId(agent)).await?, Settings { agent: None, ..settings }),
        };
        apply(&client, &thread_id, settings).await?;
        let Message { text, attachments, steer } = message;
        let request = if steer {
            Request::Steer { thread_id: thread_id.clone(), text, attachments }
        } else {
            Request::Enqueue { thread_id: thread_id.clone(), text, attachments }
        };
        client.request(request).await?;
        Ok(json!({ "thread_id": thread_id }))
    })
    .await
}

/// How `thread` of the folder `dir` stands (whether its agent works, its latest
/// reply, its turns), the one that changed last when it names none, with what was
/// said in it when `transcript` asks: the messages, and the tools used for
/// [`ReadDetail::Full`].
pub async fn read(link: ChatLink, dir: String, thread: Option<String>, transcript: Option<ReadDetail>) -> anyhow::Result<Value> {
    runtime::run(async move {
        let client = connect(link).await?;
        let thread_id = thread_or_latest(&client, dir, thread).await?;
        let mut outcome = json_of(client.request(Request::ThreadOutcome { thread_id: thread_id.clone(), from: None }).await?)?;
        if let Some(detail) = transcript {
            let Response::Text { text } = client.request(Request::ReadThread { thread_id, detail, from: None }).await? else {
                anyhow::bail!("The chat's host did not answer with the thread's text");
            };
            outcome["transcript"] = Value::String(text);
        }
        Ok(outcome)
    })
    .await
}

/// Wait until the agent of `thread` of the folder `dir` (the thread that changed last
/// when it names none) stops working, or `timeout` passes.
pub async fn wait(link: ChatLink, dir: String, thread: Option<String>, timeout: Duration) -> anyhow::Result<()> {
    runtime::run(async move {
        let client = connect(link).await?;
        let thread_id = thread_or_latest(&client, dir, thread).await?;
        let deadline = Instant::now() + timeout;
        loop {
            let outcome = json_of(client.request(Request::ThreadOutcome { thread_id: thread_id.clone(), from: None }).await?)?;
            let working = WORKING.contains(&outcome["status"].as_str().unwrap_or_default());
            if !working || Instant::now() >= deadline {
                return Ok(());
            }
            tokio::time::sleep(POLL).await;
        }
    })
    .await
}

/// Stop what the agent of `thread` of the folder `dir` is doing, the thread that
/// changed last when it names none.
pub async fn stop(link: ChatLink, dir: String, thread: Option<String>) -> anyhow::Result<Value> {
    runtime::run(async move {
        let client = connect(link).await?;
        let thread_id = thread_or_latest(&client, dir, thread).await?;
        client.request(Request::Interrupt { thread_id: thread_id.clone() }).await?;
        Ok(json!({ "thread_id": thread_id, "stopped": true }))
    })
    .await
}

/// A client of the host at the other end of `link`.
pub(crate) async fn connect(link: ChatLink) -> anyhow::Result<Client> {
    let (client, _events) = Client::connect_over(stream(link), ClientKind::McpBridge, env!("CARGO_PKG_VERSION"), &[]).await?;
    Ok(client)
}

/// `thread`, else the thread of the folder `dir` that changed last.
pub(crate) async fn thread_or_latest(client: &Client, dir: String, thread: Option<String>) -> anyhow::Result<ThreadId> {
    if let Some(thread) = thread {
        return Ok(ThreadId(thread));
    }
    let project_id = project_of(client, dir.clone()).await?;
    let threads = json_of(client.request(Request::ListThreads { query: None, project_id: Some(project_id), from: None }).await?)?;
    let latest = threads.get(0).and_then(|thread| thread["thread_id"].as_str()).map(|id| ThreadId(id.to_string()));
    latest.ok_or_else(|| anyhow::anyhow!("{dir} has no chat thread yet; send_chat_message starts one"))
}

/// The id of the host's project for the folder `dir`, added if need be.
async fn project_of(client: &Client, dir: String) -> anyhow::Result<loft_protocol::ProjectId> {
    let Response::Project { project } = client.request(Request::AddProject { path: dir, name: None }).await? else {
        anyhow::bail!("The chat's host did not answer with a project");
    };
    Ok(project.id)
}

/// The JSON an answer holds.
pub(crate) fn json_of(response: Response) -> anyhow::Result<Value> {
    match response {
        Response::Json { value } => Ok(value),
        _ => anyhow::bail!("The chat's host did not answer with JSON"),
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::with_threads_elsewhere;

    #[test]
    fn threads_started_elsewhere_join_the_folder_s_newest_first() {
        let own = json!([{ "thread_id": "a", "updated_at_ms": 30 }, { "thread_id": "b", "updated_at_ms": 10 }]);
        let all = json!([
            { "thread_id": "x", "updated_at_ms": 40 },
            { "thread_id": "a", "updated_at_ms": 30 },
            { "thread_id": "y", "updated_at_ms": 20 },
            { "thread_id": "b", "updated_at_ms": 10 },
        ]);
        let listed = with_threads_elsewhere(own, &all, &["y".to_string(), "a".to_string()]);
        let ids: Vec<_> = listed.as_array().unwrap().iter().map(|row| row["thread_id"].as_str().unwrap()).collect();
        assert_eq!(ids, ["a", "y", "b"]);
    }
}
