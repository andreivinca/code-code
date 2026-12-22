//! Switching the branch of the folder a thread works in, on the machine its project is
//! on: its chat's host switches it while none of the agents of that checkout works, once
//! code-code there found no unsaved documents among the workspaces loaded of it, which
//! a host in another process cannot see; then each of them reads its files again.

use std::path::PathBuf;

use agent_chat_connect::{set_thread_branch, thread_workspace};
use code_code_core::Ide;
use code_code_core::chat::ChatLink;
use code_code_core::ide::{checkout_root, checkout_switched};
use code_code_core::plugin::remote::ThreadTarget;
use code_code_core::runtime::{LocalFuture, Model};
use loft_protocol::ThreadId;
use serde_json::json;

use crate::runtime;
use crate::threads::connect;

/// Only sent inside a revision-checked ThreadTool. Older servers reject the unknown operation.
pub const SWITCH_THREAD_BRANCH: &str = "switch_thread_branch";

/// Have the thread `thread` of the chat's host at `link`, made with its project's commit
/// pinned, work on `branch` while it does not work: its worktree not made yet is made on
/// it (`None`: on a new one of its own); otherwise its folder switches to it, as
/// `git switch` does, once no workspace loaded in `ide` of that folder's Git checkout has
/// unsaved documents, and each of them reads its branch and files again.
pub async fn switch_thread_branch(ide: &Model<Ide>, link: ChatLink, thread: ThreadId, expected: u64, branch: Option<String>) -> anyhow::Result<()> {
    let asked = thread.clone();
    let (client, record) = runtime::run(async move {
        let client = connect(link).await?;
        let record = thread_workspace(&client, asked).await?;
        Ok((client, record))
    })
    .await?;
    let revision = record.workspace_revision;
    anyhow::ensure!(expected == revision, "Thread {thread} moved. Check its workspace before switching branches");
    let root = match record.checkout_folder() {
        Some(folder) => checkout_root(PathBuf::from(folder)).await,
        None => None,
    };
    if let Some(root) = &root {
        ide.read().ensure_checkout_saved(root)?;
    }
    runtime::run(async move { set_thread_branch(&client, thread, branch, revision).await }).await?;
    if let Some(root) = root {
        checkout_switched(ide, root, None).await;
    }
    Ok(())
}

/// [`switch_thread_branch`] for the thread `thread` of the project at `ix` of `ide`, on
/// the machine the project is on: through a revision-checked thread tool for a remote one.
pub fn thread_branch(ide: &Model<Ide>, ix: usize, thread: ThreadId, revision: u64, branch: String) -> LocalFuture<anyhow::Result<()>> {
    let remote = ide.read().projects().get(ix).and_then(|project| project.remote().map(|remote| (remote.clone(), project.path().to_path_buf())));
    if let Some((remote, project)) = remote {
        let target = ThreadTarget { thread: thread.0, revision };
        let args = json!({ "project": project, "branch": branch });
        return Box::pin(async move { remote.call_thread_tool(target, SWITCH_THREAD_BRANCH.to_string(), args).await.map(drop) });
    }
    let ide = ide.clone();
    let link = ide.read().open_chat(None);
    Box::pin(async move { switch_thread_branch(&ide, link.await?, thread, revision, Some(branch)).await })
}
