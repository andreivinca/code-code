//! What agents do with a project's chat (code-code's MCP tools): its threads, sending
//! a message, how a thread stands and what was said, stopping it; [`crate::control`]
//! has the rest of what the Chat panel does. Each call connects
//! to the host through a [`ChatLink`] of its own and runs on the chat's runtime.

use std::time::{Duration, Instant};

use agent_chat_connect::{start_lead_thread, start_thread, thread_workspace};
use code_code_core::chat::ChatLink;
use code_code_core::plugin::PreparedThread;
use loft_client::Client;
use loft_protocol::{Attachment, ClientKind, HarnessId, ReadDetail, Request, Response, ThreadId, ThreadWorkspace};
use serde_json::{Value, json};

use crate::bindings::make;
use crate::control::{Settings, apply};
use crate::link::stream;
use crate::runtime;

/// How often a wait looks at the thread again.
const POLL: Duration = Duration::from_secs(1);

/// The statuses of a thread whose agent is still at work.
const WORKING: [&str; 2] = ["running", "waiting_on_background_work"];

/// The agent a new thread runs when the call names none.
pub const DEFAULT_AGENT: &str = HarnessId::CLAUDE;

/// A chat on its machine's host: the folder its agents work in, and for a project's chat
/// the IDE project whose threads it lists.
#[derive(Clone, Debug)]
pub struct Chat {
    pub dir: String,
    /// The path of the IDE project the chat is of, as code-code lists it: its threads are
    /// those bound to it and those bound to none. `None` for the Lead's chat, and for a
    /// folder's, which list every thread of the folder.
    pub owner: Option<String>,
    /// The threads the chat started in other folders, which are its too.
    pub elsewhere: Vec<String>,
}

impl Chat {
    /// Whether `thread` is one of the chat's: started elsewhere by it, or of its folder
    /// (the host's project `folder`) and listed among its IDE project's threads.
    fn holds(&self, thread: &loft_protocol::Thread, folder: &loft_protocol::ProjectId) -> bool {
        self.elsewhere.contains(&thread.id.0) || (thread.project_id == *folder && self.owner.as_deref().is_none_or(|owner| thread.belongs_to_project(owner, None)))
    }
}

/// Which thread of a chat a message goes to.
pub enum Thread {
    /// The one with this id.
    Id(String),
    /// The one that changed last; a new one with this agent, made as `new` says, when
    /// there is none.
    Latest { agent: String, new: NewThread },
    /// A new one with this agent, made as `new` says.
    New { agent: String, new: NewThread },
}

/// How a new thread is made.
pub enum NewThread {
    /// In the chat's folder, bound to no workspace, as every thread was before.
    InFolder,
    /// A thread of the machine's Lead.
    Lead,
    /// A thread of a project, working where its plugin's choice, set up, says.
    Project(Box<PreparedThread>),
}

/// The threads of `chat` and those it started in other folders, the one that changed
/// last first.
pub async fn list(link: ChatLink, chat: Chat) -> anyhow::Result<Value> {
    runtime::run(async move {
        let client = connect(link).await?;
        let own = threads_of(&client, &chat).await?;
        let mut listed = match chat.elsewhere.is_empty() {
            true => own,
            false => {
                let all = json_of(client.request(Request::ListThreads { query: None, project_id: None, from: None }).await?)?;
                with_threads_elsewhere(own, &all, &chat.elsewhere)
            }
        };
        count_changes(&client, &mut listed).await;
        Ok(listed)
    })
    .await
}

/// The `listed` threads, each working in a Git checkout with how many files it changed
/// there (`changed_files`); as they are from a host too old to count them.
async fn count_changes(client: &Client, listed: &mut Value) {
    let id = |row: &Value| row["thread_id"].as_str().map(|id| ThreadId(id.to_owned()));
    let Some(rows) = listed.as_array_mut() else {
        return;
    };
    let thread_ids = rows.iter().filter_map(id).collect();
    let Ok(Response::ThreadChanges { changed_files }) = client.request(Request::CountThreadChanges { thread_ids }).await else {
        return;
    };
    for row in rows {
        if let Some(count) = id(row).and_then(|id| changed_files.get(&id)) {
            row["changed_files"] = json!(count);
        }
    }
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

/// Send `message` to `thread` of `chat`, queued after what its agent works on unless it
/// steers, the thread first changed as `settings` say; answers the thread's id and where
/// it works. A thread whose worktree cannot be made keeps the message unsent, and the
/// error names the thread, to send it again.
pub async fn send(link: ChatLink, chat: Chat, thread: Thread, message: Message, settings: Settings) -> anyhow::Result<Value> {
    runtime::run(async move {
        let client = connect(link).await?;
        let (thread_id, settings) = match thread {
            Thread::Id(id) => (of_chat(&client, &chat, ThreadId(id)).await?, settings),
            Thread::Latest { agent, new } => match latest_of(&client, &chat).await? {
                Some(latest) => (latest, settings),
                None => (start(&client, &chat, agent, new).await?, Settings { agent: None, ..settings }),
            },
            Thread::New { agent, new } => (start(&client, &chat, agent, new).await?, Settings { agent: None, ..settings }),
        };
        apply(&client, &thread_id, settings).await?;
        let Message { text, attachments, steer } = message;
        let request = if steer {
            Request::Steer { thread_id: thread_id.clone(), text, attachments }
        } else {
            Request::Enqueue { thread_id: thread_id.clone(), text, attachments }
        };
        if let Err(error) = client.request(request).await {
            anyhow::bail!("{error:#}. The message was not sent to thread {thread_id}; send it there again");
        }
        let kept = thread_workspace(&client, thread_id.clone()).await?;
        Ok(json!({ "thread_id": thread_id, "workspace": workspace_of(&kept) }))
    })
    .await
}

/// A new thread of `chat` with `agent`, made as `new` says.
async fn start(client: &Client, chat: &Chat, agent: String, new: NewThread) -> anyhow::Result<ThreadId> {
    let agent = HarnessId(agent);
    match new {
        NewThread::InFolder => start_thread(client, chat.dir.clone(), agent).await,
        NewThread::Lead => Ok(start_lead_thread(client, chat.dir.clone(), agent).await?.id),
        NewThread::Project(prepared) => {
            let request = uuid::Uuid::new_v4().to_string();
            Ok(make(client, chat.dir.clone(), agent, &prepared, request).await?.id)
        }
    }
}

/// Where `thread` works, as an answer says: its workspace's kind, its folder, and the
/// project and choice its chat bound it to; for a worktree, its branch and where it
/// started.
pub fn workspace_of(thread: &loft_protocol::Thread) -> Value {
    let binding = thread.ide_binding.as_ref();
    let origin = thread.checkout_origin.as_ref();
    let kind = match &thread.workspace {
        ThreadWorkspace::Local => "local",
        ThreadWorkspace::NewWorktree { .. } => "new_worktree",
        ThreadWorkspace::Worktree { .. } => "worktree",
        ThreadWorkspace::Released { .. } => "released",
    };
    json!({
        "kind": kind,
        "cwd": thread.cwd,
        "project": binding.map(|binding| &binding.project_path),
        "choice": binding.map(|binding| &binding.choice),
        "label": binding.and_then(|binding| binding.label.as_ref()),
        "branch": thread.workspace.branch(),
        "worktree_name": origin.map(|origin| &origin.worktree_name),
        "base_branch": origin.map(|origin| &origin.base_branch),
        "base_oid": origin.map(|origin| &origin.base_oid),
    })
}

/// How `thread` of `chat` stands (whether its agent works, its latest reply, its turns),
/// the one that changed last when it names none, with what was said in it when
/// `transcript` asks: the messages, and the tools used for [`ReadDetail::Full`].
pub async fn read(link: ChatLink, chat: Chat, thread: Option<String>, transcript: Option<ReadDetail>) -> anyhow::Result<Value> {
    runtime::run(async move {
        let client = connect(link).await?;
        let thread_id = thread_or_latest(&client, &chat, thread).await?;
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

/// Wait until the agent of `thread` of `chat` (the thread that changed last when it
/// names none) stops working, or `timeout` passes.
pub async fn wait(link: ChatLink, chat: Chat, thread: Option<String>, timeout: Duration) -> anyhow::Result<()> {
    runtime::run(async move {
        let client = connect(link).await?;
        let thread_id = thread_or_latest(&client, &chat, thread).await?;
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

/// Stop what the agent of `thread` of `chat` is doing, the thread that changed last
/// when it names none.
pub async fn stop(link: ChatLink, chat: Chat, thread: Option<String>) -> anyhow::Result<Value> {
    runtime::run(async move {
        let client = connect(link).await?;
        let thread_id = thread_or_latest(&client, &chat, thread).await?;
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

/// `thread`, which is to be one of `chat`'s, else the thread of `chat` that changed last.
pub(crate) async fn thread_or_latest(client: &Client, chat: &Chat, thread: Option<String>) -> anyhow::Result<ThreadId> {
    if let Some(thread) = thread {
        return of_chat(client, chat, ThreadId(thread)).await;
    }
    let latest = latest_of(client, chat).await?;
    latest.ok_or_else(|| anyhow::anyhow!("{} has no chat thread yet; send_chat_message starts one", chat.owner.as_ref().unwrap_or(&chat.dir)))
}

/// `thread`, when it is one of `chat`'s: of its folder and listed among its project's
/// threads, or started elsewhere by it. A call naming another chat's thread acts on none.
async fn of_chat(client: &Client, chat: &Chat, thread: ThreadId) -> anyhow::Result<ThreadId> {
    let kept = thread_workspace(client, thread.clone()).await?;
    let folder = project_of(client, chat.dir.clone()).await?;
    anyhow::ensure!(chat.holds(&kept, &folder), "Thread {thread} is not a thread of {}: name its project", chat.owner.as_ref().unwrap_or(&chat.dir));
    Ok(thread)
}

/// The thread of `chat` that changed last, if it has any.
async fn latest_of(client: &Client, chat: &Chat) -> anyhow::Result<Option<ThreadId>> {
    let threads = threads_of(client, chat).await?;
    Ok(threads.get(0).and_then(|thread| thread["thread_id"].as_str()).map(|id| ThreadId(id.to_string())))
}

/// The threads of `chat`, the one that changed last first: its IDE project's, else its
/// folder's.
async fn threads_of(client: &Client, chat: &Chat) -> anyhow::Result<Value> {
    let project_id = project_of(client, chat.dir.clone()).await?;
    let request = match &chat.owner {
        Some(owner) => Request::ListProjectThreads { project_id, owner: owner.clone(), query: None },
        None => Request::ListThreads { query: None, project_id: Some(project_id), from: None },
    };
    json_of(client.request(request).await?)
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
    use loft_protocol::{ChatRole, HarnessId, IdeBinding, ProjectId, Thread, ThreadId, ThreadStatus};
    use serde_json::json;

    use super::{Chat, with_threads_elsewhere};

    /// A thread of the host's project `folder`, bound to the IDE project `owner` if any.
    fn thread(folder: &ProjectId, owner: Option<&str>, role: Option<ChatRole>) -> Thread {
        let mut thread: Thread = serde_json::from_value(json!({
            "id": ThreadId::new(), "project_id": folder, "title": "t", "harness": HarnessId(HarnessId::FAKE.into()),
            "cwd": "/src/shop", "status": ThreadStatus::Idle, "created_at_ms": 0, "updated_at_ms": 0,
        }))
        .unwrap();
        thread.role = role;
        thread.ide_binding = owner.map(|owner| IdeBinding {
            project_path: owner.into(),
            project_kind: "dotnet".into(),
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

    #[test]
    fn a_chat_holds_its_projects_threads_and_those_it_started_elsewhere() {
        let (folder, other) = (ProjectId::new(), ProjectId::new());
        let elsewhere = thread(&other, None, None);
        let chat = Chat { dir: "/src/shop".into(), owner: Some("/src/shop/Shop.sln".into()), elsewhere: vec![elsewhere.id.0.clone()] };
        assert!(chat.holds(&thread(&folder, Some("/src/shop/Shop.sln"), Some(ChatRole::Project)), &folder));
        assert!(chat.holds(&thread(&folder, None, None), &folder));
        assert!(chat.holds(&elsewhere, &folder));
        assert!(!chat.holds(&thread(&folder, Some("/src/shop/Admin.sln"), Some(ChatRole::Project)), &folder));
        assert!(!chat.holds(&thread(&folder, None, Some(ChatRole::Lead)), &folder));
        assert!(!chat.holds(&thread(&other, Some("/src/shop/Shop.sln"), Some(ChatRole::Project)), &folder));
        let lead = Chat { dir: "/home/me".into(), owner: None, elsewhere: Vec::new() };
        assert!(lead.holds(&thread(&folder, None, Some(ChatRole::Lead)), &folder));
        assert!(!lead.holds(&thread(&other, None, Some(ChatRole::Lead)), &folder));
    }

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
