//! A coding agent that plays a script instead of thinking. Each turn it
//! thinks, reads a file, searches, edits it, runs the tests with their
//! output coming in, answers in Markdown with code and a table, then asks
//! to commit and waits for the answer, whatever the message was.

use std::time::Duration;

use loft_harness::{Capabilities, Harness, HarnessEvent, SessionCommand, SessionConfig, SessionEnds, SessionHandle, ToolResult};
use loft_protocol::{ContextUse, DecisionKind, DeltaChannel, HarnessId, ItemBody, ItemStatus, RequestKind, ToolKind, TurnStatus, Usage};
use serde_json::{Value, json};

/// The agent's id, as its threads name it.
pub const ID: &str = "scripted";

/// The model the agent says it runs.
const MODEL: &str = "script";

/// What the agent thinks before it starts.
const THINKING: &str = "The timeout is probably measured from login rather than from the last request. I'll read the session code, find who checks it, then fix it and run its tests.";

/// The file the agent reads.
pub(super) const SESSION_RS: &str = "use std::time::{Duration, Instant};

pub struct Session {
    started: Instant,
    ttl: Duration,
}

impl Session {
    pub fn expired(&self, now: Instant) -> bool {
        now - self.started > self.ttl
    }
}
";

/// Who checks a session's age.
const CALLERS: &str = "src/session.rs:10:    pub fn expired(&self, now: Instant) -> bool {
src/server.rs:52:        if session.expired(Instant::now()) {
tests/session.rs:9:    assert!(session.expired(later));
";

/// The code the edit replaces.
pub(super) const BEFORE: &str = "        now - self.started > self.ttl";
/// What replaces it.
pub(super) const AFTER: &str = "        now - self.last_used > self.ttl";

/// The command the agent runs.
const TEST: &str = "cargo test session";
/// What it prints, a line at a time.
const TEST_OUTPUT: &str = "   Compiling app v0.1.0
    Finished `test` profile in 2.31s
     Running tests/session.rs
running 3 tests
test a_session_expires_after_its_ttl ... ok
test a_request_keeps_the_session_alive ... ok
test an_idle_session_expires ... ok

test result: ok. 3 passed; 0 failed; 0 ignored
";

/// The agent's answer, once the tests pass.
const ANSWER: &str = "## Why sessions time out

The timeout counted from **login**, not from the last request, so a session ended after 30 minutes however busy it was.

### The fix

`Session` now remembers when it was last used, and each request touches it:

```rust
pub fn touch(&mut self, now: Instant) {
    self.last_used = now;
}

pub fn expired(&self, now: Instant) -> bool {
    now - self.last_used > self.ttl
}
```

| Test | Result |
| --- | --- |
| a_session_expires_after_its_ttl | passed |
| a_request_keeps_the_session_alive | passed, new |
| an_idle_session_expires | passed |

I'll commit it next.";

/// The command the agent asks to run.
const COMMIT: &str = "git commit -am \"Keep a session alive while it is used\"";
/// What it prints.
const COMMIT_OUTPUT: &str = "[main 3f2a91c] Keep a session alive while it is used
 2 files changed, 14 insertions(+), 3 deletions(-)
";

/// What the agent says last, when it committed.
const COMMITTED: &str = "Committed as `3f2a91c`. Sessions now stay open while they are used.";
/// What it says last when it was told not to.
const NOT_COMMITTED: &str = "Not committed: the fix is in the working tree for you to review.";

/// An agent whose every turn plays the script, its steps `pace` apart and
/// the words it writes a tenth of that.
pub struct ScriptedAgent {
    pace: Duration,
}

impl ScriptedAgent {
    pub fn new(pace: Duration) -> Self {
        Self { pace }
    }
}

impl Harness for ScriptedAgent {
    fn id(&self) -> HarnessId {
        HarnessId(ID.to_owned())
    }

    fn capabilities(&self) -> Capabilities {
        Capabilities { client_session_id: true, ..Capabilities::default() }
    }

    #[cfg(test)]
    fn list_models(
        &self,
        _: &std::collections::HashMap<String, String>,
        _: Option<std::path::PathBuf>,
    ) -> anyhow::Result<Vec<loft_protocol::ModelInfo>> {
        Ok(vec![loft_protocol::ModelInfo {
            id: "script-fast".into(),
            display_name: "Script Fast".into(),
            is_default: false,
            description: None,
            resolved_id: None,
            efforts: Vec::new(),
            default_effort: None,
        }])
    }

    fn plan_limits(
        &self,
        _: &std::collections::HashMap<String, String>,
        _: Option<std::path::PathBuf>,
    ) -> anyhow::Result<Option<Value>> {
        Ok(Some(json!({
            "subscription_type": "max",
            "rate_limits": {
                "limits": [
                    { "group": "session", "percent": 0, "resets_at": null, "severity": "normal" },
                    { "group": "weekly", "percent": 42, "resets_at": "2027-01-03T21:00:00+00:00", "severity": "normal" },
                    { "group": "weekly", "percent": 86, "resets_at": "2027-01-03T21:00:00+00:00", "severity": "normal", "scope": { "model": { "display_name": "Script" } } },
                ],
                "seven_day_breakdown": { "rows": [{ "display_name": "Code", "percent": 91 }, { "display_name": "Chats", "percent": 9 }] },
            },
        })))
    }

    fn open_session(&self, cfg: SessionConfig) -> anyhow::Result<SessionHandle> {
        let (handle, ends) = SessionHandle::pair();
        let session_id = cfg.resume.or(cfg.new_session_id).unwrap_or_else(|| ID.to_owned());
        tokio::spawn(Session { ends, pace: self.pace }.run(session_id));
        Ok(handle)
    }
}

/// Why a turn ended before its script did.
enum Stop {
    /// The user stopped it.
    Interrupted,
    /// The session is closing.
    Closed,
}

/// Answer what the session runs with, as agents that say it do.
fn say_session(reply: tokio::sync::oneshot::Sender<Result<Value, String>>) {
    let _ = reply.send(Ok(json!({ "session": { "model": MODEL, "effort": "medium" } })));
}

/// One conversation with the agent.
struct Session {
    ends: SessionEnds,
    pace: Duration,
}

impl Session {
    /// Play a turn for each message, until the session closes.
    async fn run(mut self, session_id: String) {
        self.ends.emit(HarnessEvent::SessionReady { native_session_id: session_id, model: Some(MODEL.to_owned()), slash_commands: Vec::new(), models: Vec::new() });
        let mut turn = 0;
        while let Some(command) = self.ends.commands.recv().await {
            match command {
                SessionCommand::Query { reply, .. } => say_session(reply),
                #[cfg(test)]
                SessionCommand::StartTurn(input) if input.text == "Publish a test artifact" => {
                    let publish = tool("mcp__code-code__publish_artifact", ToolKind::Mcp, "Publish", json!({"title": "Session report"}));
                    if self.call("report", publish, r#"{"name":"session-report","version":2}"#).await.is_err() {
                        break;
                    }
                    self.finish(TurnStatus::Completed);
                }
                #[cfg(test)]
                SessionCommand::StartTurn(input) if input.text == "Show a test image" => {
                    if self.write("image", message(), DeltaChannel::Text, "Here it is:\n\n![New header](header.png)").await.is_err() {
                        break;
                    }
                    self.finish(TurnStatus::Completed);
                }
                #[cfg(test)]
                SessionCommand::StartTurn(input) if input.text == "Leave a server running" => {
                    let server = tool("Shell", ToolKind::Command, "npm run dev", json!({ "command": "npm run dev" }));
                    self.ends.emit(HarnessEvent::ItemStarted { native_id: "server".into(), body: server, parent: None });
                    self.ends.emit(HarnessEvent::BackgroundTasks(vec![loft_harness::BackgroundTask {
                        id: "server".into(),
                        title: "npm run dev".into(),
                        started_at_ms: None,
                        call: Some("server".into()),
                        subagent: false,
                        stoppable: true,
                        wakes_agent: false,
                    }]));
                    self.finish(TurnStatus::Completed);
                }
                #[cfg(test)]
                SessionCommand::StopBackgroundTask(id) => {
                    self.ends.emit(HarnessEvent::BackgroundTasks(Vec::new()));
                    self.complete(&id, None, ItemStatus::Failed);
                }
                #[cfg(test)]
                SessionCommand::StartTurn(input) if input.text == "Answer the async question" => {
                    self.finish(TurnStatus::Completed);
                }
                #[cfg(test)]
                SessionCommand::StartTurn(input) if matches!(input.text.as_str(), "Ask an async question" | "Ask then continue") => {
                    use loft_harness_codex::translate::{Out, Translator};
                    let mut codex = Translator::new("/test".into(), None, None, None);
                    for method in ["item/started", "item/completed"] {
                        let event = json!({"method": method, "params": {"item": {
                            "type": "agentMessage", "id": "call_1", "delivery": "async",
                            "text": "Which branch?\n- main\n- dev",
                            "questions": [{"title": "Which branch?", "options": ["main", "dev"]}]
                        }}});
                        for output in codex.on_value(&event) {
                            if let Out::Event(event) = output {
                                self.ends.emit(event);
                            }
                        }
                    }
                    if input.text == "Ask then continue"
                        && self.write("summary", message(), DeltaChannel::Text, "Done.").await.is_err()
                    {
                        break;
                    }
                    self.finish(TurnStatus::Completed);
                }
                #[cfg(test)]
                SessionCommand::StartTurn(input) if input.text == "Ask a test question" => {
                    self.ends.emit(HarnessEvent::RequestOpened {
                        native_id: "question".into(),
                        kind: RequestKind::Question,
                        title: "Test question".into(),
                        detail: json!({"questions": [{"id": "choice", "question": "Which branch?", "options": [{"label": "main"}, {"label": "dev"}]}]}),
                        options: vec![DecisionKind::AllowOnce, DecisionKind::Deny],
                        related_item: None,
                    });
                    if self.decision("question").await.is_err() {
                        break;
                    }
                    self.ends.emit(HarnessEvent::RequestResolved { native_id: "question".into() });
                    self.finish(TurnStatus::Completed);
                }
                SessionCommand::StartTurn(_) => {
                    turn += 1;
                    self.ends.emit(HarnessEvent::TurnStarted);
                    match self.play(turn).await {
                        Ok(()) => {
                            self.finish(TurnStatus::Completed);
                        }
                        Err(Stop::Interrupted) => {
                            self.finish(TurnStatus::Interrupted);
                        }
                        Err(Stop::Closed) => {
                            break;
                        }
                    }
                }
                SessionCommand::Shutdown => {
                    break;
                }
                _ => {}
            }
        }
        self.ends.emit(HarnessEvent::Exited { code: Some(0), stderr_tail: String::new() });
    }

    /// The script, as turn `turn` of the session.
    async fn play(&mut self, turn: u32) -> Result<(), Stop> {
        let id = |step: &str| format!("{turn}-{step}");
        self.write(&id("thinking"), ItemBody::Reasoning { text: String::new() }, DeltaChannel::Reasoning, THINKING).await?;
        self.call(&id("read"), tool("Read", ToolKind::FileRead, "Read src/session.rs", json!({ "file_path": "src/session.rs" })), SESSION_RS).await?;
        self.call(&id("search"), tool("Grep", ToolKind::Search, "Grep expired(", json!({ "pattern": "expired(" })), CALLERS).await?;
        let edit = json!({ "file_path": "src/session.rs", "old_string": BEFORE, "new_string": AFTER });
        self.call(&id("edit"), tool("Edit", ToolKind::FileChange, "Edit src/session.rs", edit), "The file src/session.rs has been updated.").await?;
        self.run_command(&id("test"), TEST, TEST_OUTPUT).await?;
        self.write(&id("answer"), message(), DeltaChannel::Text, ANSWER).await?;
        let last = if self.ask_to_run(&id("commit"), COMMIT, COMMIT_OUTPUT).await? {
            COMMITTED
        } else {
            NOT_COMMITTED
        };
        self.write(&id("last"), message(), DeltaChannel::Text, last).await
    }

    /// Item `id`, `body` with `text` written into it on `channel` a word at a time.
    async fn write(&mut self, id: &str, body: ItemBody, channel: DeltaChannel, text: &str) -> Result<(), Stop> {
        self.ends.emit(HarnessEvent::ItemStarted { native_id: id.to_owned(), body, parent: None });
        for word in text.split_inclusive(' ') {
            self.pause(self.pace / 10).await?;
            self.ends.emit(HarnessEvent::ItemDelta { native_id: id.to_owned(), channel, text: word.to_owned() });
        }
        self.complete(id, None, ItemStatus::Completed);
        Ok(())
    }

    /// Tool call `id`, `body`, which gives back `output` after a step.
    async fn call(&mut self, id: &str, body: ItemBody, output: &str) -> Result<(), Stop> {
        self.ends.emit(HarnessEvent::ItemStarted { native_id: id.to_owned(), body, parent: None });
        self.pause(self.pace).await?;
        self.complete(id, Some(ToolResult { output: output.to_owned(), is_error: false, images: Vec::new() }), ItemStatus::Completed);
        Ok(())
    }

    /// Command `command` as tool call `id`, printing `output` a line at a time.
    async fn run_command(&mut self, id: &str, command: &str, output: &str) -> Result<(), Stop> {
        self.ends.emit(HarnessEvent::ItemStarted { native_id: id.to_owned(), body: shell(command), parent: None });
        for line in output.split_inclusive('\n') {
            self.pause(self.pace / 2).await?;
            self.ends.emit(HarnessEvent::ItemDelta { native_id: id.to_owned(), channel: DeltaChannel::Output, text: line.to_owned() });
        }
        self.complete(id, Some(ToolResult { output: output.to_owned(), is_error: false, images: Vec::new() }), ItemStatus::Completed);
        Ok(())
    }

    /// Ask to run `command` as tool call `id`, and run it, printing `output`,
    /// if allowed: whether it was.
    async fn ask_to_run(&mut self, id: &str, command: &str, output: &str) -> Result<bool, Stop> {
        self.ends.emit(HarnessEvent::ItemStarted { native_id: id.to_owned(), body: shell(command), parent: None });
        let request = format!("{id}-approval");
        self.ends.emit(HarnessEvent::RequestOpened {
            native_id: request.clone(),
            kind: RequestKind::ToolApproval,
            title: format!("Bash: {command}"),
            detail: json!({ "input": { "command": command } }),
            options: vec![DecisionKind::AllowOnce, DecisionKind::AllowSession, DecisionKind::Deny, DecisionKind::DenyAndStop],
            related_item: Some(id.to_owned()),
        });
        let decision = self.decision(&request).await?;
        self.ends.emit(HarnessEvent::RequestResolved { native_id: request });
        let allowed = matches!(decision, DecisionKind::AllowOnce | DecisionKind::AllowSession);
        if allowed {
            self.complete(id, Some(ToolResult { output: output.to_owned(), is_error: false, images: Vec::new() }), ItemStatus::Completed);
        } else {
            self.complete(id, Some(ToolResult { output: "denied by user".to_owned(), is_error: true, images: Vec::new() }), ItemStatus::Declined);
        }
        if decision == DecisionKind::DenyAndStop {
            return Err(Stop::Interrupted);
        }
        Ok(allowed)
    }

    /// What the user decided on request `request`.
    async fn decision(&mut self, request: &str) -> Result<DecisionKind, Stop> {
        loop {
            match self.ends.commands.recv().await {
                Some(SessionCommand::Respond { native_request_id, decision, .. }) if native_request_id == request => {
                    return Ok(decision);
                }
                Some(SessionCommand::Interrupt) => {
                    return Err(Stop::Interrupted);
                }
                Some(SessionCommand::Shutdown) | None => {
                    return Err(Stop::Closed);
                }
                Some(SessionCommand::Query { reply, .. }) => say_session(reply),
                Some(_) => {}
            }
        }
    }

    /// Wait `length`, unless the user stops the turn or the session closes meanwhile.
    async fn pause(&mut self, length: Duration) -> Result<(), Stop> {
        let sleep = tokio::time::sleep(length);
        tokio::pin!(sleep);
        loop {
            tokio::select! {
                () = &mut sleep => {
                    return Ok(());
                }
                command = self.ends.commands.recv() => match command {
                    Some(SessionCommand::Interrupt) => {
                        return Err(Stop::Interrupted);
                    }
                    Some(SessionCommand::Shutdown) | None => {
                        return Err(Stop::Closed);
                    }
                    Some(SessionCommand::Query { reply, .. }) => say_session(reply),
                    Some(_) => {}
                },
            }
        }
    }

    /// Item `id` is done, with `result` if it is a tool call.
    fn complete(&self, id: &str, result: Option<ToolResult>, status: ItemStatus) {
        self.ends.emit(HarnessEvent::ItemCompleted { native_id: id.to_owned(), body: None, tool_result: result, status });
    }

    /// The turn ends as `status`, with what it used.
    fn finish(&self, status: TurnStatus) {
        self.ends.emit(HarnessEvent::ContextUsed(ContextUse { tokens: 18_400, window: Some(200_000) }));
        let usage = Usage { input_tokens: 12_800, output_tokens: 1_150, cache_read_tokens: 4_450, cache_write_tokens: 0, cost_usd: Some(0.412), duration_ms: Some(187_400) };
        self.ends.emit(HarnessEvent::TurnCompleted { status, usage: Some(usage), error: None });
    }
}

/// An empty message of the agent's, to write into.
fn message() -> ItemBody {
    ItemBody::AssistantMessage { text: String::new() }
}

/// A call of `name`, of `kind`, shown as `title`, with `input`.
fn tool(name: &str, kind: ToolKind, title: &str, input: Value) -> ItemBody {
    ItemBody::ToolCall { tool: name.to_owned(), tool_kind: kind, title: title.to_owned(), input, output: None, is_error: false, images: Vec::new() }
}

/// A call that runs `command` in a shell.
fn shell(command: &str) -> ItemBody {
    tool("Bash", ToolKind::Command, command, json!({ "command": command }))
}
