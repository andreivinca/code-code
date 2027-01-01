//! What agents do with a project's chat (code-code's MCP tools): its threads, sending
//! a message, how a thread stands and what was said, stopping it; [`crate::control`]
//! has the rest of what the Chat panel does. Each call connects
//! to the host through a [`ChatLink`] of its own and runs on the chat's runtime.

use std::time::{Duration, Instant};

use agent_chat_connect::{Stream, start_lead_thread, start_thread, thread_workspace};
use code_code_core::Ide;
use code_code_core::chat::ChatLink;
use code_code_core::plugin::PreparedThread;
use loft_client::{Client, ClientEvent};
use loft_protocol::{Attachment, ClientKind, HarnessId, PermissionMode, ReadDetail, Request, Response, TaskResult, ThreadId, ThreadStatus, ThreadWorkspace};
use serde_json::{Value, json};
use tokio::sync::mpsc::UnboundedReceiver;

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
    /// those bound to it and those bound to none. `None` for the Lead's chat.
    pub owner: Option<String>,
    /// The threads the chat started in other folders, which are its too.
    pub elsewhere: Vec<String>,
}

impl Chat {
    /// The chat of the project at `ix` of `ide`: in the project's folder, where its agents
    /// work, listing that project's threads.
    pub fn of_project(ide: &Ide, ix: usize) -> Self {
        let project = &ide.projects()[ix];
        Self::in_folder(ide, project.dir().to_string_lossy().into_owned(), Some(project.path().to_string_lossy().into_owned()))
    }

    /// The chat of this machine's Lead, in the home folder.
    pub fn of_lead(ide: &Ide) -> anyhow::Result<Self> {
        Ok(Self::in_folder(ide, ide.lead_dir(None)?.to_string_lossy().into_owned(), None))
    }

    /// The chat in `dir` of the project at `owner`, with the threads it started in other
    /// folders.
    fn in_folder(ide: &Ide, dir: String, owner: Option<String>) -> Self {
        let elsewhere = ide.chat_threads_elsewhere(None, &dir);
        Self { dir, owner, elsewhere }
    }

    /// Whether `thread` is one of the chat's: started elsewhere by it, or of its folder
    /// (the host's project `folder`) and listed among its IDE project's threads.
    fn holds(&self, thread: &loft_protocol::Thread, folder: &loft_protocol::ProjectId) -> bool {
        thread.belongs_to_chat(folder, self.owner.as_deref(), &self.elsewhere)
    }
}

/// Which thread of a chat a message goes to.
pub enum Thread {
    /// The one with this id.
    Id(String),
    /// The one the side questions about the one with this id are asked in.
    Aside(String),
    /// The one that changed last; a new one, started so, when there is none.
    Latest(Start),
    /// A new one, started so.
    New(Start),
}

/// What a new thread is started with.
pub struct Start {
    pub agent: String,
    pub new: NewThread,
    /// What its agent may do without asking, unless the message's settings say; the
    /// agent's default when `None`.
    pub permission_mode: Option<PermissionMode>,
    /// The thread of the same host whose agent starts it, when one does: stopping that one
    /// stops the new one too.
    pub started_by: Option<String>,
}

impl Start {
    /// What the new thread is set to run with, the message sent to it asking for `asked`.
    fn settings(&self, asked: Settings) -> Settings {
        let permission_mode = asked.permission_mode.or(self.permission_mode.map(Some));
        Settings { agent: None, permission_mode, ..asked }
    }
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
        let mut listed = threads_of(&client, &chat).await?;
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
    let Ok(Response::ThreadChanges { changed_files, .. }) = client.request(Request::CountThreadChanges { thread_ids }).await else {
        return;
    };
    for row in rows {
        if let Some(count) = id(row).and_then(|id| changed_files.get(&id)) {
            row["changed_files"] = json!(count);
        }
    }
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
/// steers, the thread first changed as `settings` say; answers the thread's id, where
/// it works, whether it was `started` for the message, and the last turn it had before one
/// for the message (`after_turn`; null when there was none, or the message went into it). A thread whose worktree cannot be made keeps the message unsent, and the
/// error names the thread, to send it again.
pub async fn send(link: ChatLink, chat: Chat, thread: Thread, message: Message, settings: Settings) -> anyhow::Result<Value> {
    runtime::run(async move {
        let client = connect(link).await?;
        let (observed, settings, started) = match thread {
            Thread::Id(id) => (of_chat(&client, &chat, ThreadId(id)).await?, settings, false),
            Thread::Aside(id) => {
                let about = of_chat(&client, &chat, ThreadId(id)).await?;
                (open_aside(&client, about.id).await?, settings, false)
            }
            Thread::Latest(starting) => match latest_of(&client, &chat).await? {
                Some(latest) => (thread_workspace(&client, latest).await?, settings, false),
                None => start(&client, &chat, starting, settings).await?,
            },
            Thread::New(starting) => start(&client, &chat, starting, settings).await?,
        };
        let thread_id = observed.id.clone();
        let into_turn = message.steer && matches!(observed.status, ThreadStatus::Running | ThreadStatus::WaitingApproval);
        let after_turn = if started || into_turn {
            Value::Null
        } else {
            outcome_of(&client, &thread_id).await?["last_turn"]["turn_id"].take()
        };
        apply(&client, &thread_id, settings).await?;
        let Message { text, attachments, steer } = message;
        let request = if observed.ide_binding.is_some() && !observed.is_started() {
            Request::SendMessageAt { thread_id: thread_id.clone(), text, attachments, workspace_revision: observed.workspace_revision }
        } else if steer {
            Request::Steer { thread_id: thread_id.clone(), text, attachments }
        } else {
            Request::Enqueue { thread_id: thread_id.clone(), text, attachments }
        };
        if let Err(error) = client.request(request).await {
            anyhow::bail!("{error:#}. The message was not sent to thread {thread_id}; send it there again");
        }
        let kept = thread_workspace(&client, thread_id.clone()).await?;
        Ok(json!({ "thread_id": thread_id, "workspace": workspace_of(&kept), "started": started, "after_turn": after_turn }))
    })
    .await
}

/// The thread the side questions about `about` are asked in.
async fn open_aside(client: &Client, about: ThreadId) -> anyhow::Result<loft_protocol::Thread> {
    let Response::Thread { thread } = client.request(Request::OpenAside { thread_id: about }).await? else {
        anyhow::bail!("The chat's host did not answer with a thread");
    };
    Ok(thread)
}

/// A new thread of `chat`, started as `starting` says, what it is to run with, the
/// message sent to it asking for `asked`, and that it is new.
async fn start(client: &Client, chat: &Chat, starting: Start, asked: Settings) -> anyhow::Result<(loft_protocol::Thread, Settings, bool)> {
    let settings = starting.settings(asked);
    let started_by = starting.started_by.clone();
    let agent = HarnessId(starting.agent);
    let thread = match starting.new {
        NewThread::InFolder => {
            let id = start_thread(client, chat.dir.clone(), agent).await?;
            thread_workspace(client, id).await?
        }
        NewThread::Lead => start_lead_thread(client, chat.dir.clone(), agent).await?,
        NewThread::Project(prepared) => {
            let request = uuid::Uuid::new_v4().to_string();
            make(client, chat.dir.clone(), agent, &prepared, request).await?
        }
    };
    if let Some(parent) = started_by {
        // The host of another machine does not know the thread, nor an older host the request:
        // the new thread works the same without it.
        let _ = client.request(Request::SetThreadParent { thread_id: thread.id.clone(), parent: ThreadId(parent) }).await;
    }
    Ok((thread, settings, true))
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
/// the one that changed last when it names none, with the threads its agent started and
/// theirs (`spawned`; none from a host too old to keep them), and what was said in it when
/// `transcript` asks: the messages, and the tools used for [`ReadDetail::Full`].
pub async fn read(link: ChatLink, chat: Chat, thread: Option<String>, transcript: Option<ReadDetail>) -> anyhow::Result<Value> {
    runtime::run(async move {
        let client = connect(link).await?;
        let thread_id = thread_or_latest(&client, &chat, thread).await?;
        let mut outcome = outcome_of(&client, &thread_id).await?;
        if let Ok(Response::Json { value }) = client.request(Request::ListSpawnedThreads { thread_id: thread_id.clone() }).await {
            outcome["spawned"] = value;
        }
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
            let outcome = outcome_of(&client, &thread_id).await?;
            let working = WORKING.contains(&outcome["status"].as_str().unwrap_or_default());
            if !working || Instant::now() >= deadline {
                return Ok(());
            }
            tokio::time::sleep(POLL).await;
        }
    })
    .await
}

/// Keep `result` as what the agent of `thread` says came of the turn it works on.
pub async fn report(link: ChatLink, thread: String, result: TaskResult) -> anyhow::Result<()> {
    runtime::run(async move {
        let client = connect(link).await?;
        client.request(Request::ReportResult { thread_id: ThreadId(thread), result }).await?;
        Ok(())
    })
    .await
}

/// How `thread` stands, as its host says.
pub(crate) async fn outcome_of(client: &Client, thread: &ThreadId) -> anyhow::Result<Value> {
    json_of(client.request(Request::ThreadOutcome { thread_id: thread.clone(), from: None }).await?)
}

/// Stop what the agent of `thread` of `chat` is doing, the thread that changed last
/// when it names none.
pub async fn stop(link: ChatLink, chat: Chat, thread: Option<String>) -> anyhow::Result<Value> {
    runtime::run(async move {
        let client = connect(link).await?;
        let thread_id = thread_or_latest(&client, &chat, thread).await?;
        client.request(Request::Interrupt { thread_id: thread_id.clone(), send_held: false }).await?;
        Ok(json!({ "thread_id": thread_id, "stopped": true }))
    })
    .await
}

/// Stop the background task `task` of `thread` of `chat`, the thread that changed last when
/// it names none.
pub async fn stop_task(link: ChatLink, chat: Chat, thread: Option<String>, task: String) -> anyhow::Result<Value> {
    runtime::run(async move {
        let client = connect(link).await?;
        let thread_id = thread_or_latest(&client, &chat, thread).await?;
        client.request(Request::StopBackgroundTask { thread_id: thread_id.clone(), task_id: task.clone() }).await?;
        Ok(json!({ "thread_id": thread_id, "task_id": task, "stopping": true }))
    })
    .await
}

/// A client of the host at the other end of `link`.
pub(crate) async fn connect(link: ChatLink) -> anyhow::Result<Client> {
    connect_over(stream(link)).await
}

/// A client of the host at the other end of `stream`.
pub(crate) async fn connect_over(stream: Stream) -> anyhow::Result<Client> {
    let (client, _events) = connect_hearing(stream).await?;
    Ok(client)
}

/// A client of the host at the other end of `stream`, and what the host says besides
/// its answers.
pub(crate) async fn connect_hearing(stream: Stream) -> anyhow::Result<(Client, UnboundedReceiver<ClientEvent>)> {
    Client::connect_over(stream, ClientKind::McpBridge, env!("CARGO_PKG_VERSION"), &[]).await
}

/// `thread`, which is to be one of `chat`'s, else the thread of `chat` that changed last.
pub(crate) async fn thread_or_latest(client: &Client, chat: &Chat, thread: Option<String>) -> anyhow::Result<ThreadId> {
    if let Some(thread) = thread {
        return Ok(of_chat(client, chat, ThreadId(thread)).await?.id);
    }
    let latest = latest_of(client, chat).await?;
    latest.ok_or_else(|| anyhow::anyhow!("{} has no chat thread yet; send_chat_message starts one", chat.owner.as_ref().unwrap_or(&chat.dir)))
}

/// `thread`, when it is one of `chat`'s: of its folder and listed among its project's
/// threads, or started elsewhere by it. A call naming another chat's thread acts on none.
pub(crate) async fn of_chat(client: &Client, chat: &Chat, thread: ThreadId) -> anyhow::Result<loft_protocol::Thread> {
    let kept = thread_workspace(client, thread.clone()).await?;
    let folder = project_of(client, chat.dir.clone()).await?;
    anyhow::ensure!(chat.holds(&kept, &folder), "Thread {thread} is not a thread of {}: name its project", chat.owner.as_ref().unwrap_or(&chat.dir));
    Ok(kept)
}

/// The thread of `chat` that changed last, if it has any.
async fn latest_of(client: &Client, chat: &Chat) -> anyhow::Result<Option<ThreadId>> {
    let threads = threads_of(client, chat).await?;
    Ok(threads.get(0).and_then(|thread| thread["thread_id"].as_str()).map(|id| ThreadId(id.to_string())))
}

/// The threads of `chat`, the one that changed last first: its IDE project's, else its
/// folder's.
pub(crate) async fn threads_of(client: &Client, chat: &Chat) -> anyhow::Result<Value> {
    let project_id = project_of(client, chat.dir.clone()).await?;
    let request = Request::ListChatThreads { project_id, owner: chat.owner.clone(), elsewhere: chat.elsewhere.clone() };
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
    use loft_protocol::{ChatRole, HarnessId, IdeBinding, PermissionMode, ProjectId, Thread, ThreadId, ThreadStatus};
    use serde_json::json;

    use super::{Chat, DEFAULT_AGENT, NewThread, Start};
    use crate::control::Settings;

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
    fn lead_excludes_project_threads_in_the_same_folder() {
        let folder = ProjectId::new();
        let lead = Chat {
            dir: "/src/shop".into(),
            owner: None,
            elsewhere: Vec::new(),
        };
        let project = thread(&folder, Some("/src/shop/Shop.sln"), Some(ChatRole::Project));
        assert!(!lead.holds(&project, &folder), "Lead accepted a bound project thread");
    }

    #[test]
    fn a_new_thread_takes_the_permission_mode_it_is_started_with_unless_the_message_sets_one() {
        let mode_of = |started_with, asked| {
            let starting = Start { agent: DEFAULT_AGENT.into(), new: NewThread::Lead, permission_mode: started_with, started_by: None };
            starting.settings(Settings { permission_mode: asked, ..Settings::default() }).permission_mode
        };
        let auto = Some(PermissionMode::Auto);
        assert_eq!(mode_of(auto, None), Some(auto));
        assert_eq!(mode_of(auto, Some(Some(PermissionMode::ReadOnly))), Some(Some(PermissionMode::ReadOnly)));
        assert_eq!(mode_of(auto, Some(None)), Some(None));
        assert_eq!(mode_of(None, None), None);
    }
}
