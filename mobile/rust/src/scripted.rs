//! A computer's chat without the computer: the chat's host run inside the
//! app, whose one agent plays a script ([`agent`]), with a conversation
//! already started in its folder. The chat reaches it through a [`Link`],
//! as the phone will reach a computer's host, so all of the chat runs as
//! it will there, without SSH or a real agent.

pub mod agent;
pub mod machine;
#[cfg(test)]
pub(crate) mod watcher;

use std::future::Future;
use std::path::{Path, PathBuf};
use std::pin::Pin;
use std::sync::Arc;
use std::time::Duration;

use agent_chat_connect::{Link, Linked, Stream, Where};
use agent_chat_host::{Host, HostOptions};
use anyhow::{Context as _, Result};
use loft_client::Client;
use loft_config::Paths;
use loft_protocol::{ClientKind, HarnessId, Request};

use self::agent::ScriptedAgent;

/// The machine the chat names for the scripted host.
pub const MACHINE: &str = "Scripted";

/// The message that starts the conversation.
pub const FIRST_MESSAGE: &str = "Sessions time out while people are still typing. Find out why, fix it and commit the fix.";

/// The folder the conversation is in.
pub const PROJECT: &str = "api";

/// This app, as the host sees it connect.
const BUILD: &str = concat!(env!("CARGO_PKG_VERSION"), "+", env!("CARGO_PKG_NAME"));

/// The bytes a connection holds on its way, each way.
const BUFFER: usize = 64 * 1024;

/// The host inside the app, and the folder its agent works in.
#[derive(Clone)]
pub struct ScriptedHost {
    host: Arc<Host>,
    dir: PathBuf,
}

impl ScriptedHost {
    /// A host keeping its data in `home`, its agent taking steps `pace` apart,
    /// with the conversation started in the folder [`PROJECT`] there. Must be
    /// called within a tokio runtime.
    pub async fn start(home: &Path, pace: Duration) -> Result<Self> {
        let host = Host::open(HostOptions {
            paths: Paths::new(home.join(".agent-chat")),
            harnesses: vec![Arc::new(ScriptedAgent::new(pace))],
            capture_login_env: false,
            mcp_servers: Vec::new(),
        })?;
        let dir = home.join(PROJECT);
        std::fs::create_dir_all(&dir).with_context(|| format!("create {}", dir.display()))?;
        let this = Self { host: Arc::new(host), dir };
        this.start_conversation().await.context("start the scripted conversation")?;
        Ok(this)
    }

    /// The folder the agent works in, as the chat names it.
    pub fn dir(&self) -> String {
        self.dir.to_string_lossy().into_owned()
    }

    /// The agent the conversation runs.
    pub fn agent(&self) -> HarnessId {
        HarnessId(agent::ID.to_owned())
    }

    /// Where the chat finds the host.
    pub fn place(&self) -> Where {
        Where::Linked { machine: Some(MACHINE.to_owned()), id: None, link: Linked(Arc::new(self.link())) }
    }

    /// A thread in the folder, sent the first message.
    async fn start_conversation(&self) -> Result<()> {
        let stream = self.link().open().await?;
        let (client, _events) = Client::connect_over(stream, ClientKind::LocalUi, BUILD, &[]).await?;
        let thread_id = agent_chat_connect::start_thread(&client, self.dir(), self.agent()).await?;
        client.request(Request::SendMessage { thread_id, text: FIRST_MESSAGE.to_owned(), attachments: Vec::new() }).await?;
        Ok(())
    }

    /// A thread of the agent in the folder `dir`, made as a desktop makes one, in
    /// the IDE workspace `binding` names when one is given, and holding the draft
    /// `draft`, so that the folder's chat lists it.
    #[cfg(test)]
    pub(crate) async fn draft_thread(&self, dir: String, binding: Option<loft_protocol::IdeBinding>, draft: &str) -> Result<loft_protocol::ThreadId> {
        let stream = self.link().open().await?;
        let (client, _events) = Client::connect_over(stream, ClientKind::LocalUi, BUILD, &[]).await?;
        let thread_id = match binding {
            Some(binding) => agent_chat_connect::start_bound_thread(&client, dir, self.agent(), binding).await?.id,
            None => agent_chat_connect::start_thread(&client, dir, self.agent()).await?,
        };
        client.request(Request::SetDraft { thread_id: thread_id.clone(), text: draft.to_owned() }).await?;
        Ok(thread_id)
    }

    /// Use the same host revision check as the remote IDE when switching a branch.
    pub(crate) async fn switch_branch(&self, thread: String, revision: u64, branch: String) -> Result<()> {
        let stream = self.link().open().await?;
        let (client, _events) = Client::connect_over(stream, ClientKind::LocalUi, BUILD, &[]).await?;
        agent_chat_connect::set_thread_branch(&client, loft_protocol::ThreadId(thread), Some(branch), revision).await?;
        Ok(())
    }

    /// Close the thread `thread`, as code-code does one that works in its project's folder.
    pub(crate) async fn close(&self, thread: String, stop: bool) -> Result<Vec<String>> {
        code_code_chat::closing::close_over(self.link().open().await?, loft_protocol::ThreadId(thread), stop).await
    }

    /// How many times where the thread `thread` works changed, as the host keeps it.
    pub(crate) async fn workspace_revision(&self, thread: String) -> Result<u64> {
        let stream = self.link().open().await?;
        let (client, _events) = Client::connect_over(stream, ClientKind::LocalUi, BUILD, &[]).await?;
        Ok(agent_chat_connect::thread_workspace(&client, loft_protocol::ThreadId(thread)).await?.workspace_revision)
    }

    /// The threads in the folder `dir`, as the host keeps them, the one that changed
    /// last first.
    #[cfg(test)]
    pub(crate) async fn threads_in(&self, dir: String) -> Result<Vec<loft_protocol::Thread>> {
        let stream = self.link().open().await?;
        let (client, _events) = Client::connect_over(stream, ClientKind::LocalUi, BUILD, &[]).await?;
        let project_id = agent_chat_connect::add_project(&client, dir).await?;
        let listed = client.request(Request::ListThreads { query: None, project_id: Some(project_id), from: None }).await?;
        let loft_protocol::Response::Json { value } = listed else {
            anyhow::bail!("the host didn't answer with threads");
        };
        let mut threads = Vec::new();
        for id in value.as_array().into_iter().flatten().filter_map(|thread| thread.get("thread_id")?.as_str()) {
            threads.push(agent_chat_connect::thread_workspace(&client, loft_protocol::ThreadId(id.to_owned())).await?);
        }
        Ok(threads)
    }

    /// Have the thread `thread` work where `work_in` says, as of the revision
    /// `expected_revision` of where it works, as a person's chat asks it.
    #[cfg(test)]
    pub(crate) async fn move_thread(&self, thread: loft_protocol::ThreadId, expected_revision: u64, work_in: loft_protocol::WorkIn) -> Result<loft_protocol::Thread> {
        let stream = self.link().open().await?;
        let (client, _events) = Client::connect_over(stream, ClientKind::LocalUi, BUILD, &[]).await?;
        agent_chat_connect::choose_thread_workspace(&client, thread, expected_revision, work_in).await
    }

    /// The way to the host.
    fn link(&self) -> InProcess {
        InProcess(self.host.clone())
    }
}

/// Connections to a host inside this process.
struct InProcess(Arc<Host>);

impl Link for InProcess {
    fn open(&self) -> Pin<Box<dyn Future<Output = Result<Stream>> + Send>> {
        let host = self.0.clone();
        Box::pin(async move {
            let (ours, theirs) = tokio::io::duplex(BUFFER);
            host.serve(theirs);
            Ok(Box::new(ours) as Stream)
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use super::watcher::{Watcher, last_said, open_request};
    use loft_protocol::{DecisionKind, ItemBody, TurnStatus};

    /// Long enough between the agent's steps for its last answer to stream
    /// in after the approval.
    const PACE: Duration = Duration::from_millis(50);

    /// A watcher of a new scripted host's conversation, and the folder the
    /// host keeps its data in.
    async fn watch() -> (tempfile::TempDir, Watcher) {
        let home = tempfile::tempdir().unwrap();
        let host = ScriptedHost::start(home.path(), PACE).await.unwrap();
        let watcher = Watcher::of(&host).await;
        (home, watcher)
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn the_conversation_works_then_waits_for_its_approval() {
        let (_home, mut watcher) = watch().await;
        let model = watcher.until(|model| open_request(model).is_some()).await;
        let asked = model.items.iter().find_map(|item| match &item.body {
            ItemBody::UserMessage { text, .. } => Some(text.as_str()),
            _ => None,
        });
        assert_eq!(asked, Some(FIRST_MESSAGE));
        let tools: Vec<&str> = model.items.iter().filter_map(|item| match &item.body {
            ItemBody::ToolCall { tool, .. } => Some(tool.as_str()),
            _ => None,
        }).collect();
        assert_eq!(tools, ["Read", "Grep", "Edit", "Bash", "Bash"]);
        let tested = model.items.iter().find_map(|item| match &item.body {
            ItemBody::ToolCall { title, output, .. } if title == "cargo test session" => output.clone(),
            _ => None,
        });
        assert!(tested.is_some_and(|output| output.contains("3 passed")));
        assert!(last_said(model).starts_with("## Why sessions time out"));
        assert!(model.items.iter().any(|item| matches!(&item.body, ItemBody::Reasoning { text } if !text.is_empty())));
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn an_allowed_commit_is_made_and_said_as_it_streams() {
        let (_home, mut watcher) = watch().await;
        let model = watcher.decide(DecisionKind::AllowOnce).await;
        assert_eq!(model.turns.last().map(|turn| turn.status), Some(TurnStatus::Completed));
        assert!(open_request(model).is_none());
        assert!(last_said(model).starts_with("Committed as"));
        assert!(watcher.deltas > 1, "the last answer came in whole");
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn a_denied_commit_is_not_made() {
        let (_home, mut watcher) = watch().await;
        let model = watcher.decide(DecisionKind::Deny).await;
        assert_eq!(model.turns.last().map(|turn| turn.status), Some(TurnStatus::Completed));
        assert!(last_said(model).starts_with("Not committed"));
    }
}
