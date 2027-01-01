//! Closing a thread with everything it started: its agent, at its chat's host, and the
//! workspace of its own it works in, with the apps and the terminals there, in the
//! code-code of the machine it is on ([`close_here`]). The threads started from it, by its
//! agent or for the user's side questions, close with it. Every UI asks for it there
//! ([`close`]); what still runs keeps the thread open until its user agreed to stop it.

use std::future::Future;
use std::path::{Path, PathBuf};

use agent_chat_connect::{Stream, thread_workspace};
use agent_chat_model::active::now_ms;
use agent_chat_model::closing::{ask_to_close, close_at_host, open_started_by, running_of_child, still_running};
use code_code_core::Ide;
use code_code_core::ide::ProjectRef;
use code_code_core::machine_name::HERE;
use code_code_core::runtime::Model;
use loft_client::Client;
use loft_protocol::{Thread, ThreadId};
use serde_json::{Value, json};

use crate::follow::is_gone;
use crate::link::stream;
use crate::runtime;
use crate::threads::{Chat, connect, connect_over, of_chat};

/// The MCP tool that closes a thread on the machine it is on.
pub const CLOSE_CHAT_THREAD: &str = "close_chat_thread";

/// What the tools call a machine's Lead where they name a project.
pub const LEAD: &str = "@lead";

/// Close `thread` of the chat of the project at `project` of this machine's `ide`, or of its
/// Lead: its agent ends, with the test runs it asked for, and the workspace of its own it
/// works in, with what runs there, unless another open thread works in it. Its files stay. The open threads started from
/// it, by its agent or for the user's side questions, and those started from them, close so
/// with it. While something of any of them still runs, or is unsaved, all stay open unless
/// `stop` says to end that; answers what.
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
    let (client, asked, started) = runtime::run(async move {
        let client = connect(link).await?;
        let asked = of_chat(&client, &chat, thread).await?;
        let started = open_started_by(&client, &asked.id).await?;
        Ok((client, asked, started))
    })
    .await?;
    let mut closing: Vec<_> = started.into_iter().map(|thread| (owner_of(&thread), thread)).collect();
    let asked_id = asked.id.clone();
    closing.push((owner, asked));
    let ending = workspaces_ending(ide, &client, &closing).await?;
    if !stop {
        let running = running_of(ide, &closing, &ending).await;
        if !running.is_empty() {
            return Ok(running);
        }
    }
    runtime::run(async move { ask_to_close(&client, asked_id, stop).await }).await?;
    for (_, thread) in &closing {
        ide.update(|ide| ide.stop_tests_of(&thread.id.0));
    }
    for (owner, thread) in &ending {
        ide.update(|ide| ide.close_thread_workspace(owner, &thread.0));
    }
    Ok(Vec::new())
}

/// The project of this machine `thread` was made for, if any.
fn owner_of(thread: &Thread) -> Option<ProjectRef> {
    let binding = thread.ide_binding.as_ref()?;
    Some(ProjectRef { machine: None, path: PathBuf::from(&binding.project_path) })
}

/// The workspaces of their own that end once the threads of `closing` closed, each given
/// with its project: by one of the threads that works there, when no other open thread does.
async fn workspaces_ending(ide: &Model<Ide>, client: &Client, closing: &[(Option<ProjectRef>, Thread)]) -> anyhow::Result<Vec<(ProjectRef, ThreadId)>> {
    let mut ending: Vec<(ProjectRef, ThreadId)> = Vec::new();
    for (owner, thread) in closing {
        let Some(owner) = owner else {
            continue;
        };
        let Some(mut beside) = ide.read().threads_beside(owner, &thread.id.0) else {
            continue;
        };
        if ending.iter().any(|(_, given)| beside.contains(&given.0)) {
            continue;
        }
        beside.retain(|other| !closing.iter().any(|(_, thread)| thread.id.0 == *other));
        let client = client.clone();
        if !runtime::run(async move { any_open(&client, beside).await }).await? {
            ending.push((owner.clone(), thread.id.clone()));
        }
    }
    Ok(ending)
}

/// What ends once the threads of `closing` close, the last of which the user closes and
/// the others with it, and the workspaces of `ending`; for people, that of the last first.
async fn running_of(ide: &Model<Ide>, closing: &[(Option<ProjectRef>, Thread)], ending: &[(ProjectRef, ThreadId)]) -> Vec<String> {
    let mut lines = Vec::new();
    for (ix, (_, thread)) in closing.iter().enumerate().rev() {
        let mut running = still_running(thread);
        if ide.read().awaits_tests(&thread.id.0) {
            running.push("The tests its agent waits for".to_string());
        }
        if let Some((owner, _)) = ending.iter().find(|(_, id)| *id == thread.id) {
            running.extend(Ide::work_of_thread(ide, owner, &thread.id.0).await);
        }
        match ix + 1 == closing.len() {
            true => lines.extend(running),
            false => lines.extend(running_of_child(thread, running)),
        }
    }
    lines
}

/// Whether any of `threads` is open.
async fn any_open(client: &Client, threads: Vec<String>) -> anyhow::Result<bool> {
    for thread in threads {
        match thread_workspace(client, ThreadId(thread)).await {
            Ok(kept) if kept.shared_activity(now_ms()) != Some(false) => return Ok(true),
            Ok(_) => {}
            Err(error) if is_gone(&error) => {}
            Err(error) => return Err(error),
        }
    }
    Ok(false)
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
