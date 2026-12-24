//! Closing a thread with everything it started: its agent, at its chat's host, and the
//! workspace of its own it works in, with the apps and the terminals there, in the
//! code-code of the machine it is on ([`close_here`]). Every UI asks for it there
//! ([`close`]); what still runs keeps the thread open until its user agreed to stop it.

use std::future::Future;
use std::path::{Path, PathBuf};

use agent_chat_connect::Stream;
use agent_chat_model::closing::{close_at_host, still_running};
use code_code_core::Ide;
use code_code_core::ide::ProjectRef;
use code_code_core::machine_name::HERE;
use code_code_core::runtime::Model;
use loft_client::Client;
use loft_protocol::{Request, ThreadActivity, ThreadId};
use serde_json::{Value, json};

use crate::link::stream;
use crate::runtime;
use crate::threads::{Chat, connect, connect_over, of_chat, threads_of};

/// The MCP tool that closes a thread on the machine it is on.
pub const CLOSE_CHAT_THREAD: &str = "close_chat_thread";

/// What the tools call a machine's Lead where they name a project.
pub const LEAD: &str = "@lead";

/// Close `thread` of the chat of the project at `project` of this machine's `ide`, or of its
/// Lead: its agent ends, and the workspace of its own it works in, with what runs there,
/// unless another open thread works in it. Its files stay. While something of it still
/// runs, or is unsaved, it stays open unless `stop` says to end that; answers what.
pub async fn close_here(ide: &Model<Ide>, project: Option<usize>, thread: ThreadId, stop: bool) -> anyhow::Result<Vec<String>> {
    let (chat, owner, opening) = {
        let ide = ide.read();
        let chat = match project {
            Some(ix) => Chat::of_project(&ide, ix),
            None => Chat::of_lead(&ide)?,
        };
        (chat, project.map(|ix| ide.projects()[ix].reference()), ide.open_chat(None))
    };
    let link = opening.await?;
    let beside = owner.as_ref().and_then(|owner| ide.read().threads_beside(owner, &thread.0));
    let asked = thread.clone();
    let (client, kept, alone) = runtime::run(async move {
        let client = connect(link).await?;
        let kept = of_chat(&client, &chat, asked).await?;
        let alone = match beside {
            Some(beside) => !any_open(&client, &chat, &beside).await?,
            None => false,
        };
        Ok((client, kept, alone))
    })
    .await?;
    let own = owner.filter(|_| alone);
    if !stop {
        let mut running = still_running(&kept);
        if let Some(owner) = &own {
            running.extend(Ide::work_of_thread(ide, owner, &thread.0).await);
        }
        if !running.is_empty() {
            return Ok(running);
        }
    }
    let closing = Request::SetThreadActive { thread_id: thread.clone(), activity: ThreadActivity::Close, stop };
    runtime::run(async move { Ok(client.request(closing).await?) }).await?;
    if let Some(owner) = &own {
        ide.update(|ide| ide.close_thread_workspace(owner, &thread.0));
    }
    Ok(Vec::new())
}

/// Whether any of `threads` of `chat` is open.
async fn any_open(client: &Client, chat: &Chat, threads: &[String]) -> anyhow::Result<bool> {
    if threads.is_empty() {
        return Ok(false);
    }
    let listed = threads_of(client, chat).await?;
    let is_open = |row: &Value| row["active"] != json!(false) && row["thread_id"].as_str().is_some_and(|id| threads.iter().any(|thread| thread == id));
    Ok(listed.as_array().into_iter().flatten().any(is_open))
}

/// [`close_here`] on `machine` (this one for `None`), for a UI: `thread` is of the chat of
/// the project at `project` there, or of the Lead there.
pub async fn close(ide: Model<Ide>, machine: Option<String>, project: Option<PathBuf>, thread: ThreadId, stop: bool) -> anyhow::Result<Vec<String>> {
    let there = ide.read().machine(machine.as_deref().unwrap_or(HERE)).cloned();
    let Some(there) = there else {
        anyhow::ensure!(machine.is_none(), "No machine {} is added", machine.unwrap_or_default());
        let ix = project.map(|path| ide.read().index_of(&ProjectRef { machine: None, path })).transpose()?;
        return close_here(&ide, ix, thread, stop).await;
    };
    let answer = there.call_tool(CLOSE_CHAT_THREAD.to_string(), arguments(project.as_deref(), &thread, stop)).await;
    closed(answer, async move {
        let link = there.open_chat().await?;
        runtime::run(async move { close_over(stream(link), thread, stop).await }).await
    })
    .await
}

/// What [`CLOSE_CHAT_THREAD`] is called with, to close `thread` of the chat of the project
/// at `project`, or of the Lead.
pub fn arguments(project: Option<&Path>, thread: &ThreadId, stop: bool) -> Value {
    let project = project.map_or_else(|| LEAD.to_string(), |project| project.to_string_lossy().into_owned());
    json!({ "project": project, "thread": thread, "stop": stop })
}

/// What `answer`, of [`CLOSE_CHAT_THREAD`] on the machine of a thread, says still runs. When
/// the code-code there could not run the tool, an older one, `at_host` closes the thread
/// at its chat's host ([`close_over`]).
pub async fn closed(answer: anyhow::Result<Value>, at_host: impl Future<Output = anyhow::Result<Vec<String>>>) -> anyhow::Result<Vec<String>> {
    match answer {
        Ok(answer) => {
            let running = answer["running"].as_array().into_iter().flatten();
            Ok(running.filter_map(|line| line.as_str().map(str::to_string)).collect())
        }
        Err(refused) => at_host.await.map_err(|_| refused),
    }
}

/// Close `thread` at the chat's host at the other end of `stream` alone: its agent ends, as
/// [`close_here`] has it. On a tokio runtime.
pub async fn close_over(stream: Stream, thread: ThreadId, stop: bool) -> anyhow::Result<Vec<String>> {
    close_at_host(&connect_over(stream).await?, thread, stop).await
}
