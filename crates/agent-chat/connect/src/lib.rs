//! Reaching `agent-chat-host` and starting a thread there: what every
//! client of the chat (the terminal one, the window) does first. code-code's
//! threads, a machine's Lead's and those bound to an IDE project's workspace,
//! are started and looked up here too.

mod connection;

pub use connection::{HostStream, Link, Linked, Stream, Where, connect};

use anyhow::{Result, bail};
use loft_client::Client;
use loft_protocol::{
    GitWorktree, HarnessId, IdeBinding, ProjectId, Request, Response, Thread, ThreadId,
};

/// A new thread with `harness` in `dir` (a folder on the host's computer).
pub async fn start_thread(client: &Client, dir: String, harness: HarnessId) -> Result<ThreadId> {
    let project_id = add_project(client, dir).await?;
    create_thread(client, project_id, harness).await
}

/// The thread in `dir` that changed last; when there is none, a new one with
/// `harness`.
pub async fn latest_thread(client: &Client, dir: String, harness: HarnessId) -> Result<ThreadId> {
    let project_id = add_project(client, dir).await?;
    match latest_in(client, project_id.clone()).await? {
        Some(thread_id) => Ok(thread_id),
        None => create_thread(client, project_id, harness).await,
    }
}

/// A new thread of a machine's Lead with `harness` in `dir` (a folder on the
/// host's computer).
pub async fn start_lead_thread(client: &Client, dir: String, harness: HarnessId) -> Result<Thread> {
    let project_id = add_project(client, dir).await?;
    let request = Request::CreateLeadThread {
        project_id,
        harness,
    };
    thread_of(client.request(request).await?)
}

/// A new thread with `harness` of the IDE project `binding` names, whose folder is
/// `dir`: working in that folder, or for a project that is not its folder's files,
/// in a folder of its own. Sent again with the same binding, it answers the thread
/// it made.
pub async fn start_project_thread(
    client: &Client,
    dir: String,
    harness: HarnessId,
    ide_binding: IdeBinding,
) -> Result<Thread> {
    let project_id = add_project(client, dir).await?;
    let request = Request::CreateProjectThread {
        project_id,
        harness,
        ide_binding,
    };
    thread_of(client.request(request).await?)
}

/// A new thread with `harness` of the IDE project `binding` names, whose folder is
/// `dir`, with the commit the folder's checkout is at now pinned: working in a Git
/// worktree of its own made from it when the binding is to a mapped checkout, else
/// in the folder until it moves there before its first message. Sent again with the
/// same binding, it answers the thread it made.
pub async fn start_worktree_thread(
    client: &Client,
    dir: String,
    harness: HarnessId,
    ide_binding: IdeBinding,
) -> Result<Thread> {
    let project_id = add_project(client, dir).await?;
    let request = Request::CreateWorktreeThread {
        project_id,
        harness,
        ide_binding,
    };
    thread_of(client.request(request).await?)
}

/// The thread `thread_id` as the host keeps it, its agent left as it is.
pub async fn thread_workspace(client: &Client, thread_id: ThreadId) -> Result<Thread> {
    let request = Request::GetThreadWorkspace { thread_id };
    thread_of(client.request(request).await?)
}

/// A new thread with `harness` of the IDE project `ide_binding` names, whose
/// folder is `dir`, working where the binding's provisioning says: in a Git
/// worktree of its own for a mapped checkout ([`start_worktree_thread`]), else
/// as [`start_project_thread`] makes it.
pub async fn start_bound_thread(
    client: &Client,
    dir: String,
    harness: HarnessId,
    ide_binding: IdeBinding,
) -> Result<Thread> {
    if ide_binding.provisioning == loft_protocol::MAPPED_CHECKOUT {
        start_worktree_thread(client, dir, harness, ide_binding).await
    } else {
        start_project_thread(client, dir, harness, ide_binding).await
    }
}

/// The thread `thread_id` once its worktree is made, or checked if it was made
/// before; a thread with no worktree as it is.
pub async fn prepare_thread_workspace(client: &Client, thread_id: ThreadId) -> Result<Thread> {
    let request = Request::PrepareThreadWorkspace { thread_id };
    thread_of(client.request(request).await?)
}

/// Where a thread made with its project's commit pinned works.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum WorkIn {
    /// The project's checkout.
    Local,
    /// A worktree of its own, made from the pinned commit.
    NewWorktree,
    /// The worktree of the project's repository made before at this path, on the
    /// branch it has ([`thread_worktrees`]).
    Existing(String),
}

impl WorkIn {
    /// The request having the thread `thread_id` work here.
    pub fn request(&self, thread_id: ThreadId) -> Request {
        Request::SetThreadWorkspace {
            thread_id,
            worktree: !matches!(self, Self::Local),
            base: None,
            path: match self {
                Self::Existing(path) => Some(path.clone()),
                Self::Local | Self::NewWorktree => None,
            },
        }
    }
}

/// Have the unstarted thread `thread_id`, made with its project's commit pinned,
/// work where `work_in` says.
pub async fn set_thread_workspace(
    client: &Client,
    thread_id: ThreadId,
    work_in: &WorkIn,
) -> Result<Thread> {
    thread_of(client.request(work_in.request(thread_id)).await?)
}

/// Have the thread `thread_id`, made with its project's commit pinned, work on
/// `branch` while it does not work: its worktree not made yet is made on it
/// (`None`: on a new one of its own); otherwise its folder switches to it.
pub async fn set_thread_branch(
    client: &Client,
    thread_id: ThreadId,
    branch: Option<String>,
) -> Result<Thread> {
    let request = Request::SetThreadBranch { thread_id, branch };
    thread_of(client.request(request).await?)
}

/// The worktrees of the project's repository made before that the thread
/// `thread_id` may work in instead of its own.
pub async fn thread_worktrees(client: &Client, thread_id: ThreadId) -> Result<Vec<GitWorktree>> {
    let request = Request::ListThreadWorktrees { thread_id };
    let Response::GitWorktrees { worktrees } = client.request(request).await? else {
        bail!("the host didn't answer with worktrees");
    };
    Ok(worktrees)
}

/// The thread a response holds.
fn thread_of(response: Response) -> Result<Thread> {
    let Response::Thread { thread } = response else {
        bail!("the host didn't answer with a thread");
    };
    Ok(thread)
}

/// The thread of `project_id` that changed last, if it has any.
async fn latest_in(client: &Client, project_id: ProjectId) -> Result<Option<ThreadId>> {
    let response = client
        .request(Request::ListThreads {
            query: None,
            project_id: Some(project_id),
            from: None,
        })
        .await?;
    let Response::Json { value } = response else {
        bail!("the host didn't answer with threads");
    };
    let latest = value
        .as_array()
        .and_then(|threads| threads.first())
        .and_then(|thread| thread.get("thread_id"))
        .and_then(|id| id.as_str());
    Ok(latest.map(|id| ThreadId(id.to_owned())))
}

/// The project of the folder at `path` on the host's computer, added there
/// if it is new.
pub async fn add_project(client: &Client, path: String) -> Result<ProjectId> {
    let response = client
        .request(Request::AddProject { path, name: None })
        .await?;
    let Response::Project { project } = response else {
        bail!("the host didn't answer with a project");
    };
    Ok(project.id)
}

async fn create_thread(
    client: &Client,
    project_id: ProjectId,
    harness: HarnessId,
) -> Result<ThreadId> {
    let response = client
        .request(Request::CreateThread {
            project_id,
            harness,
            title: None,
        })
        .await?;
    let Response::Thread { thread } = response else {
        bail!("the host didn't answer with a thread");
    };
    Ok(thread.id)
}
