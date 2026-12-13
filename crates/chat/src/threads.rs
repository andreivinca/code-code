//! What agents do with a project's chat (code-code's MCP tools): its threads, sending
//! a message, how a thread stands and what was said, stopping it. Each call connects
//! to the host through a [`ChatLink`] of its own and runs on the chat's runtime.

use std::time::{Duration, Instant};

use agent_chat_connect::{latest_thread, start_thread};
use code_code_core::chat::ChatLink;
use loft_client::Client;
use loft_protocol::{ClientKind, HarnessId, ReadDetail, Request, Response, ThreadId};
use serde_json::{Value, json};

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

/// The threads of the folder `dir`, the one that changed last first.
pub async fn list(link: ChatLink, dir: String) -> anyhow::Result<Value> {
    runtime::run(async move {
        let client = connect(link).await?;
        let project_id = project_of(&client, dir).await?;
        let request = Request::ListThreads { query: None, project_id: Some(project_id), from: None };
        json_of(client.request(request).await?)
    })
    .await
}

/// Send `text` to `thread` of the folder `dir`, queued after what its agent works on;
/// answers the thread's id.
pub async fn send(link: ChatLink, dir: String, thread: Thread, text: String) -> anyhow::Result<Value> {
    runtime::run(async move {
        let client = connect(link).await?;
        let thread_id = match thread {
            Thread::Id(id) => ThreadId(id),
            Thread::Latest { agent } => latest_thread(&client, dir, HarnessId(agent)).await?,
            Thread::New { agent } => start_thread(&client, dir, HarnessId(agent)).await?,
        };
        let request = Request::Enqueue { thread_id: thread_id.clone(), text, attachments: Vec::new() };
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
async fn connect(link: ChatLink) -> anyhow::Result<Client> {
    let (client, _events) = Client::connect_over(stream(link), ClientKind::McpBridge, env!("CARGO_PKG_VERSION"), &[]).await?;
    Ok(client)
}

/// `thread`, else the thread of the folder `dir` that changed last.
async fn thread_or_latest(client: &Client, dir: String, thread: Option<String>) -> anyhow::Result<ThreadId> {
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
fn json_of(response: Response) -> anyhow::Result<Value> {
    match response {
        Response::Json { value } => Ok(value),
        _ => anyhow::bail!("The chat's host did not answer with JSON"),
    }
}
