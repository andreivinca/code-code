//! Reaching `agent-chat-host` and starting a thread there: what every
//! client of the chat (the terminal one, the window) does first.

mod connection;

pub use connection::{HostStream, Link, Linked, Stream, Where, connect};

use anyhow::{Result, bail};
use loft_client::Client;
use loft_protocol::{HarnessId, ProjectId, Request, Response, ThreadId};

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
