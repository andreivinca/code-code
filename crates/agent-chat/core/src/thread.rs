// Taken from Agentloft (https://github.com/agentloft/agentloft, Apache-2.0) at 2413b70: crates/loft-core/src/thread.rs, and changed: the agent also gets the MCP servers of `CoreOptions::mcp_servers`, told its thread (`CoreOptions::mcp_servers_for`), and the checkpoints are code-code's (`crate::checkpoints`); a code-code project thread's worktree is made, or checked, before its agent starts (`crate::worktrees`), and an unstarted one can be moved to the project's folder and back, or to a worktree of the repository made before, and its branch switched while it does not work. The actor also serializes deletion with workspace changes. A closed thread's agent ends with all it runs, and so does one idle for a day. A thread keeps the one whose agent started it, and a turn what its agent reported of its task. The agent of a thread for side questions is told so with its first message (`crate::asides`). Suggestions are as in 3b67acf8; the actor keeps the questions an agent didn't stop for itself (`ThreadActor::questions`, D-13).
//! One actor per active thread. It owns the harness session, maps native ids
//! to app ids, turns harness events into domain events, and coalesces
//! streaming deltas into periodic item snapshots.

use code_code_checkout::Lease as TurnPass;
use crate::closing::{Closed, Closing};
use crate::{Core, CoreResult, internal, worktrees};
use loft_harness::{
    HandoffContext, HarnessEvent, SessionCommand, SessionConfig, SessionHandle, TurnInput,
};
mod test_runs;

use loft_protocol::{
    AttachmentRef, BackgroundTask, CheckoutOrigin, DecisionKind, Delivery, Delta, DeltaChannel, ErrorBody, ErrorCode, Event,
    ForkKind, HandoffDelivery, HandoffStrategy, HarnessId, IDLE_CLOSE_MS, Item, ItemBody, ItemId,
    ItemStatus, LOCAL_CHOICE, LimitStop, MAPPED_CHECKOUT, MessageId, PermissionMode, QueuedMessage, REUSE_ORIGINAL,
    RequestId, RequestKind, RequestStatus, Response, RuntimeRequest, TaskResult, TestRun, Thread, ThreadId,
    ThreadParent, ThreadStatus, ThreadWorkspace, Turn, TurnId, TurnStatus, WORKTREE_CHOICE, WorkIn,
};
use loft_store::now_ms;
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use tokio::sync::{mpsc, oneshot};

pub(crate) type Reply = oneshot::Sender<CoreResult<Response>>;

/// How long an agent with nothing to do is kept for its thread's next message.
const AGENT_IDLE: std::time::Duration = std::time::Duration::from_millis(IDLE_CLOSE_MS as u64);

/// A message of the user's, or one sent for them.
#[derive(Clone)]
pub(crate) struct Written {
    text: String,
    attachments: Vec<AttachmentRef>,
    /// Before it is sent, if it waited in the queue.
    at_ms: i64,
    /// What the client that sent it named it.
    id: Option<MessageId>,
    /// It was taken out of the queue to be sent: both are saved together.
    left_queue: bool,
}

impl Written {
    /// A message written now.
    pub(crate) fn now(text: String, attachments: Vec<AttachmentRef>, id: Option<MessageId>) -> Self {
        Self { text, attachments, at_ms: now_ms(), id, left_queue: false }
    }

    /// `message`, taken out of the queue.
    fn queued(message: &QueuedMessage) -> Self {
        Self {
            text: message.text.clone(),
            attachments: message.attachments.clone(),
            at_ms: message.queued_at_ms,
            id: message.message_id.clone(),
            left_queue: true,
        }
    }

    fn body(&self) -> ItemBody {
        ItemBody::UserMessage { text: self.text.clone(), attachments: self.attachments.clone(), message_id: self.id.clone() }
    }
}

/// The user's message, held while the conversation is compacted first.
struct Held {
    text: String,
    attachments: Vec<AttachmentRef>,
    /// The agent was told to stop compacting.
    stopping: bool,
}

pub(crate) enum ThreadCmd {
    /// The agent asks to do something that deletes or lasts beyond its
    /// turn (`Core::ask_agent`): ask the person; `decided` gets their
    /// answer (dropped unanswered if the turn ends first).
    AskAgent {
        title: String,
        reason: String,
        decided: oneshot::Sender<bool>,
    },
    /// A message its client named, taken once (see `Request::DeliverMessage`).
    Deliver {
        message: Written,
        delivery: Delivery,
        /// As in `SendMessage`.
        revision: Option<u64>,
        reply: Reply,
    },
    SendMessage {
        message: Written,
        /// The revision of where the thread works the sender saw
        /// (`Request::SendMessageAt`): refused once the thread moved since.
        revision: Option<u64>,
        reply: Reply,
    },
    Steer {
        message: Written,
        reply: Reply,
    },
    Interrupt {
        /// See `Request::Interrupt`.
        send_held: bool,
        reply: Reply,
    },
    ReconnectAgent {
        reply: Reply,
    },
    /// Hold a message until the running turn completes (see
    /// `Request::Enqueue`).
    Enqueue {
        message: Written,
        reply: Reply,
    },
    Dequeue {
        id: u64,
        reply: Reply,
    },
    MoveQueued {
        id: u64,
        to: u64,
        reply: Reply,
    },
    SendQueued {
        id: u64,
        reply: Reply,
    },
    /// Carry on when the usage limit resets, or don't.
    ResumeAtReset {
        on: bool,
        reply: Reply,
    },
    /// Internal: the usage limit that stopped this thread has reset.
    LimitReset,
    /// The agent's `show_ui` call, as its bridge saw it: answer with the
    /// item that holds it (`{ item_id }`). `make`: if the harness reported
    /// no call of its own (it ran inside some other tool), add an item for
    /// it; otherwise `item_id` is null and the caller asks again.
    ShowView {
        title: Option<String>,
        html: String,
        make: bool,
        reply: Reply,
    },
    StopBackgroundTask {
        task_id: String,
        reply: Reply,
    },
    StopSubagent {
        item_id: ItemId,
        reply: Reply,
    },
    AgentInfo {
        kind: loft_protocol::AgentInfoKind,
        reply: Reply,
    },
    Respond {
        request_id: RequestId,
        decision: DecisionKind,
        /// Answers to a question, or feedback on a plan.
        answer: Option<loft_protocol::RequestReply>,
        reply: Reply,
    },
    /// Internal: a `Respond` that answers one of [`ThreadActor::questions`].
    AnswerQuestion {
        request_id: RequestId,
        decision: DecisionKind,
        answer: loft_protocol::RequestReply,
        reply: Reply,
    },
    SetPermissionMode {
        mode: Option<PermissionMode>,
        reply: Reply,
    },
    SetModel {
        model: Option<String>,
        reply: Reply,
    },
    SetEffort {
        effort: Option<String>,
        reply: Reply,
    },
    /// The agent said which effort it runs the turn with.
    TurnEffort {
        turn_id: TurnId,
        effort: Option<String>,
    },
    SetHarness {
        harness: HarnessId,
        model: Option<String>,
        effort: Option<String>,
        reply: Reply,
    },
    /// Make the thread active; with `import`, only when nobody decided yet.
    Open {
        import: bool,
        reply: Reply,
    },
    /// Close the thread along with others (`crate::closing`).
    Close(Closing),
    Rename {
        title: String,
        reply: Reply,
    },
    /// The thread's agent was started by `parent`'s (`Request::SetThreadParent`).
    SetParent {
        parent: ThreadId,
        reply: Reply,
    },
    /// The titles of the threads the agent is woken for (`crate::waits`).
    SetWaits {
        titles: Vec<String>,
        reply: Reply,
    },
    /// How a test run stands (`Request::NoteTestRun`).
    NoteTestRun {
        run: Box<TestRun>,
        reply: Reply,
    },
    /// A test run ended with the code-code that ran it (`Request::InterruptTestRun`).
    InterruptTestRun {
        run_id: String,
        reply: Reply,
    },
    /// What the agent reports of the running turn's task (`Request::ReportResult`).
    ReportResult {
        result: TaskResult,
        reply: Reply,
    },
    SetDraft {
        draft: Option<String>,
        reply: Reply,
    },
    /// Internal: turn `turn_id` ended a while ago; ask for a suggestion if
    /// the agent hasn't offered its own (`suggestions::NATIVE_WAIT`).
    AskSuggestion {
        turn_id: TurnId,
    },
    /// Internal: an agent's guess at the next message after turn
    /// `turn_id` (`crate::suggestions`). Dropped if another turn started.
    Suggested {
        turn_id: TurnId,
        text: String,
    },
    /// Internal: the agent handed the person one of its browser tabs
    /// (`reason`, ADR-0017 §9), or one such handoff is over (`None`). The
    /// thread waits for its person meanwhile, as for an approval.
    Handover {
        reason: Option<String>,
    },
    /// Internal: an agent named the thread. Applied only while the title
    /// is still `placeholder` (a rename in between wins).
    GeneratedTitle {
        placeholder: String,
        title: String,
    },
    /// The worktree setup command finished (internal).
    SetupDone {
        turn_id: TurnId,
        item_id: ItemId,
        ok: bool,
        text: String,
    },
    /// Files were restored to before turn `ordinal`: show a notice and tell
    /// the agent before its next prompt.
    Reverted {
        ordinal: u32,
        files: usize,
        reply: Reply,
    },
    /// Check the current workspace before stopping the session for deletion.
    Delete {
        reply: Reply,
    },
    Shutdown {
        done: oneshot::Sender<()>,
    },
    /// Make the worktree the thread will work in if it has none yet, or check the one
    /// it has (`Request::PrepareThreadWorkspace`).
    PrepareWorkspace {
        reply: Reply,
    },
    /// Have an unstarted thread made with its project's commit pinned work where
    /// `work_in` says, as of `expected_revision` (`None` for a request that predates
    /// revisions) (`Request::ChooseThreadWorkspace`, `Request::SetThreadWorkspace`).
    ChooseWorkspace {
        expected_revision: Option<u64>,
        work_in: WorkIn,
        reply: Reply,
    },
    /// Have the thread work on a branch while it does not work
    /// (`Request::SetThreadBranch`).
    SetBranch {
        expected: u64,
        branch: Option<String>,
        reply: Reply,
    },
    /// Switch the checkout the thread works in to `branch`, for its own agent
    /// (`Request::SwitchBranchInTurn`).
    SwitchBranchInTurn {
        branch: String,
        reply: Reply,
    },
    /// Internal: a checkpoint around a turn was captured (ADR-0008).
    Checkpoint {
        turn_id: TurnId,
        before: bool,
        sha: Option<String>,
        /// After a turn: the files it changed.
        changes: Option<Vec<loft_protocol::DiffFileStat>>,
    },
    /// Internal: what GitHub says about the thread's pull request
    /// (`crate::pull_requests`). Saved only if it differs.
    SetPullRequest {
        pull_request: loft_protocol::PullRequest,
        reply: Reply,
    },
    /// Internal: whether the worktree's work is in its base branch
    /// (`crate::cleanup`). Saved only if it changed.
    SetLanded {
        landed: bool,
        reply: Reply,
    },
}

pub(crate) type ThreadHandle = mpsc::UnboundedSender<ThreadCmd>;

/// The session `harness` keeps the conversation of `thread` in, if it has one.
pub(crate) fn native_session(thread: &Thread, harness: &HarnessId) -> Option<String> {
    let kept = thread.harness_sessions.get(harness.as_str());
    kept.and_then(|session| session.native_session_id.clone()).or_else(|| {
        (thread.harness == *harness)
            .then(|| thread.native_session_id.clone())
            .flatten()
    })
}

pub(crate) fn spawn(core: Arc<Core>, thread: Thread) -> ThreadHandle {
    let (tx, rx) = mpsc::unbounded_channel();
    let queue = core.with_store(|s| s.queue(&thread.id)).unwrap_or_default();
    let handoff_pending = thread
        .parent
        .as_ref()
        .is_some_and(|p| p.kind == ForkKind::Handoff);
    let questions = core
        .with_store(|s| s.requests(&thread.id))
        .unwrap_or_default()
        .into_iter()
        .filter(|r| r.status == RequestStatus::Open && r.is_async_question())
        .collect();
    let actor = ThreadActor {
        queue,
        said: None,
        handoff_pending,
        limit_hit: None,
        resumed: false,
        send_next: false,
        suggest_after: None,
        self_tx: tx.downgrade(),
        pending_start: None,
        after_compact: None,
        undelivered: Vec::new(),
        session_model: None,
        codex_mode: None,
        pending_note: crate::asides::opening_note(&thread).or_else(|| crate::test_threads::opening_note(&thread)),
        core,
        thread,
        session: None,
        session_harness: None,
        session_pid: None,
        restart_session: false,
        ending: false,
        turn: None,
        checkout_pass: None,
        turn_started: false,
        turn_deferred_handoff: false,
        active_handoff: None,
        pending_handoff_ctx: None,
        items: HashMap::new(),
        subagents: HashMap::new(),
        requests: HashMap::new(),
        questions,
        setup_asked: None,
        agent_asked: HashMap::new(),
        handovers: 0,
        dirty: HashSet::new(),
        unsaved: Vec::new(),
        write_failed: false,
    };
    tokio::spawn(actor.run(rx));
    tx
}

struct ThreadActor {
    /// Final item bodies and the turn's closing transaction awaiting a durable
    /// commit. Never replay a prompt or a command to recover a failed write.
    unsaved: Vec<Event>,
    write_failed: bool,
    /// Stop looking up inherited context once the provider has it.
    handoff_pending: bool,
    /// Messages waiting for the running turn to complete, in order
    /// (mirrored in the store on every change).
    queue: Vec<QueuedMessage>,
    /// The named messages of the user's in the conversation, once one was looked for.
    said: Option<HashSet<MessageId>>,
    /// The agent said its usage limit is what ends the running turn.
    limit_hit: Option<loft_harness::LimitHit>,
    /// The running turn is one started by a limit's reset.
    resumed: bool,
    /// A turn completed with messages queued: send the first.
    send_next: bool,
    /// The turn an agent was asked to suggest a next message after; any
    /// newer turn makes the answer moot.
    suggest_after: Option<TurnId>,
    self_tx: mpsc::WeakUnboundedSender<ThreadCmd>,
    /// Prompt waiting for the "before" checkpoint before it is sent.
    pending_start: Option<(String, Vec<AttachmentRef>)>,
    /// The user's message, held while the conversation is compacted first
    /// (it had sat idle): it goes out, in the same turn, once that's done.
    after_compact: Option<Held>,
    /// The user's messages of the running turn that the agent does not have yet.
    undelivered: Vec<Item>,
    /// The model the running session said it uses (recorded on each turn).
    session_model: Option<String>,
    /// The last policy sent to Codex. Turns it starts on its own inherit it.
    codex_mode: Option<PermissionMode>,
    /// Said to the agent ahead of the next prompt (e.g. after a revert).
    pending_note: Option<String>,
    core: Arc<Core>,
    thread: Thread,
    session: Option<SessionHandle>,
    /// Which harness owns `self.session` (may differ from `self.thread.harness`
    /// while the thread is idle after switching harnesses before sending).
    session_harness: Option<HarnessId>,
    session_pid: Option<u32>,
    /// A setting the running session can't take live changed: restart it
    /// (resuming the conversation) once it's idle.
    restart_session: bool,
    /// The thread was closed while something of it ran: its agent ends once that is done.
    ending: bool,
    turn: Option<Turn>,
    /// The running turn's hold on its checkout (`checkout_gates.rs`), given back once no
    /// turn runs.
    checkout_pass: Option<TurnPass>,
    /// Whether the harness acknowledged `TurnStarted` for the running turn.
    turn_started: bool,
    /// True when the running turn is a slash command that deferred any
    /// pending cross-harness handoff (so completing it must not advance
    /// `last_seen_ordinal` past unseen turns from other harnesses).
    turn_deferred_handoff: bool,
    /// Active cross-harness handoff item for the running turn:
    /// `(item_id, target_had_prior_session)`.
    active_handoff: Option<(ItemId, bool)>,
    /// Prepared handoff context waiting for the pre-turn checkpoint before
    /// `start_prompt` dispatches `TurnInput`.
    pending_handoff_ctx: Option<HandoffContext>,
    /// native item id → app item id (current session).
    items: HashMap<String, ItemId>,
    /// Subagents (native id → item) for the whole session: background ones
    /// keep working after their turn ends, and their steps must still find
    /// their parent.
    subagents: HashMap<String, ItemId>,
    /// app request id → native request id.
    requests: HashMap<RequestId, String>,
    /// The open questions the agent asked without stopping for the answer (Codex's
    /// `request_user_input_async`), oldest first. The harness waits for none of them, so
    /// they outlive the turn, the session and the host.
    questions: Vec<RuntimeRequest>,
    /// The project's worktree setup command, asked about before it runs:
    /// the request asking, and the command.
    setup_asked: Option<(RequestId, String)>,
    /// What the agent asked to do through Agentloft's own tools, by the
    /// key its request is filed under in `requests`: who waits for the
    /// answer.
    agent_asked: HashMap<String, oneshot::Sender<bool>>,
    /// Browser tabs the agent handed the person that they haven't finished
    /// with (`ThreadCmd::Handover`).
    handovers: usize,
    /// Streaming items whose live text hasn't been snapshotted yet.
    dirty: HashSet<ItemId>,
}

impl ThreadActor {
    async fn run(mut self, mut rx: mpsc::UnboundedReceiver<ThreadCmd>) {
        let mut flush = tokio::time::interval(self.core.opts().flush_interval);
        flush.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
        let mut retry = tokio::time::interval(std::time::Duration::from_secs(2));
        retry.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
        loop {
            if self.turn.is_none() && self.pending_start.is_none() {
                self.checkout_pass = None;
            }
            let idle_from = tokio::time::Instant::now();
            tokio::select! {
                cmd = rx.recv() => match cmd {
                    Some(ThreadCmd::Delete { reply }) => {
                        let result = self.delete().await;
                        let deleted = result.is_ok();
                        let _ = reply.send(result);
                        if deleted {
                            return;
                        }
                    }
                    Some(ThreadCmd::Shutdown { done }) => {
                        let _ = self.flush_output();
                        self.stop_session().await;
                        let _ = done.send(());
                        return;
                    }
                    Some(ThreadCmd::Close(closing)) => self.close(closing).await,
                    Some(ThreadCmd::ReconnectAgent { reply }) => {
                        let result = if self.is_at_work() {
                            Err(ErrorBody::new(ErrorCode::Conflict,
                                "Wait for the turn and background work to finish before reconnecting."))
                        } else {
                            self.stop_session().await;
                            Ok(Response::Ok)
                        };
                        let _ = reply.send(result);
                    }
                    Some(ThreadCmd::PrepareWorkspace { reply }) => {
                        let res = self.ready_workspace().await.map(|_| Response::Thread {
                            thread: self.thread.without_commands(),
                        });
                        let _ = reply.send(res);
                    }
                    Some(ThreadCmd::ChooseWorkspace {
                        expected_revision,
                        work_in,
                        reply,
                    }) => {
                        let _ = reply.send(self.choose_workspace(expected_revision, work_in).await);
                    }
                    Some(ThreadCmd::SetBranch { branch, expected, reply }) => {
                        let _ = reply.send(self.set_branch(expected, branch).await);
                    }
                    Some(ThreadCmd::SwitchBranchInTurn { branch, reply }) => {
                        let _ = reply.send(self.switch_branch_in_turn(branch).await);
                    }
                    Some(cmd) => {
                        let Some(cmd) = self.as_undelivered(self.as_answer(cmd)) else {
                            continue;
                        };
                        if let Err(err) = self.workspace_for(&cmd).await {
                            refuse(cmd, err);
                            continue;
                        }
                        if self.session.is_some()
                            && self.session_harness.as_ref() != Some(&self.thread.harness)
                            && self.turn.is_none()
                            && self.pending_start.is_none()
                            && matches!(
                                cmd,
                                ThreadCmd::SendMessage { .. }
                                    | ThreadCmd::AnswerQuestion { .. }
                                    | ThreadCmd::AgentInfo { .. }
                                    | ThreadCmd::SendQueued { .. }
                                    | ThreadCmd::LimitReset
                            )
                        {
                            if !self.thread.background_tasks.is_empty() {
                                let err = ErrorBody::new(
                                    ErrorCode::Conflict,
                                    "Wait for background work to finish, or stop it, before switching agents.",
                                );
                                match cmd {
                                    ThreadCmd::SendMessage { reply, .. }
                                    | ThreadCmd::AnswerQuestion { reply, .. }
                                    | ThreadCmd::AgentInfo { reply, .. }
                                    | ThreadCmd::SendQueued { reply, .. } => {
                                        let _ = reply.send(Err(err));
                                    }
                                    ThreadCmd::LimitReset => {}
                                    _ => {}
                                }
                                continue;
                            }
                            self.stop_session().await;
                        }
                        if self.session.is_none()
                            && matches!(
                                cmd,
                                ThreadCmd::SendMessage { .. }
                                    | ThreadCmd::AnswerQuestion { .. }
                                    | ThreadCmd::Steer { .. }
                                    | ThreadCmd::Enqueue { .. }
                                    | ThreadCmd::AgentInfo { .. }
                                    | ThreadCmd::SendQueued { .. }
                                    | ThreadCmd::LimitReset
                            )
                        {
                            let _ = self.core.env_async().await;
                        }
                        self.on_command(cmd);
                    }
                    None => {
                        self.stop_session().await;
                        return;
                    }
                },
                event = next_event(&mut self.session) => match event {
                    Some(event) => self.on_harness_event(event).await,
                    None => self.on_session_lost(None, String::new()),
                },
                // Only while there is live text to save: an idle thread's
                // actor sleeps until a command or an event, instead of
                // waking four times a second for as long as the daemon runs.
                _ = flush.tick(), if !self.dirty.is_empty() => self.flush_dirty(),
                _ = retry.tick(), if !self.unsaved.is_empty() => {
                    let _ = self.flush_output();
                }
                // By then every chat closed the thread for being idle.
                _ = tokio::time::sleep_until(idle_from + AGENT_IDLE), if self.session.is_some() && !self.is_at_work() => {
                    self.restart_session = true;
                }
            }
            if self.ending && !self.send_next && !self.is_at_work() {
                self.ending = false;
                self.restart_session = true;
            }
            // Default omits the policy on turn/start. Reopen Codex so the
            // server cannot carry an explicit override into a default turn.
            let reset_codex = self.session_harness.as_ref().is_some_and(|id| id.as_str() == HarnessId::CODEX)
                && self.codex_mode.is_some()
                && self.thread.permission_mode.is_none();
            if (self.restart_session || reset_codex) && self.turn.is_none() && self.pending_start.is_none() {
                self.restart_session = false;
                self.stop_session().await;
            }
            if std::mem::take(&mut self.send_next) {
                self.send_next_queued();
            }
        }
    }

    // -- commands -----------------------------------------------------------

    fn on_command(&mut self, cmd: ThreadCmd) {
        match cmd {
            ThreadCmd::AskAgent {
                title,
                reason,
                decided,
            } => {
                if let Err(err) = self.ask_agent(title, reason, decided) {
                    tracing::warn!(?err, "ask about an agent's action");
                }
            }
            ThreadCmd::SendMessage { message, reply, .. } => {
                let _ = reply.send(self.send(message));
            }
            ThreadCmd::Steer { message, reply } => {
                let _ = reply.send(self.steer(message));
            }
            ThreadCmd::Enqueue { message, reply } => {
                let _ = reply.send(self.enqueue(message));
            }
            ThreadCmd::Dequeue { id, reply } => {
                let _ = reply.send(self.dequeue(id));
            }
            ThreadCmd::MoveQueued { id, to, reply } => {
                let res = if move_in_line(&mut self.queue, id, to) {
                    self.save_queue()
                } else {
                    Ok(())
                };
                let _ = reply.send(res.map(|_| Response::Ok));
            }
            ThreadCmd::SendQueued { id, reply } => {
                let _ = reply.send(self.send_queued(id));
            }
            ThreadCmd::ResumeAtReset { on, reply } => {
                let _ = reply.send(self.resume_at_reset(on));
            }
            ThreadCmd::LimitReset => self.on_limit_reset(),
            ThreadCmd::TurnEffort { turn_id, effort } => {
                if let Err(err) = self.set_turn_effort(&turn_id, effort) {
                    tracing::error!(thread = %self.thread.id, %err, "failed to keep a turn's effort");
                }
            }
            ThreadCmd::Interrupt { send_held, reply } => {
                let _ = reply.send(self.interrupt(send_held));
            }
            ThreadCmd::Checkpoint {
                turn_id,
                before,
                sha,
                changes,
            } => self.on_checkpoint(turn_id, before, sha, changes),
            ThreadCmd::SetDraft { draft, reply } => {
                // Not a change worth re-sorting the sidebar for.
                let res = if self.thread.draft == draft {
                    Ok(Response::Ok)
                } else {
                    self.thread.draft = draft;
                    // Keep `updated_at_ms`: typing mustn't re-sort the sidebar.
                    self.core
                        .commit(vec![Event::ThreadUpdated {
                            thread: self.thread.clone(),
                        }])
                        .map(|_| Response::Ok)
                };
                let _ = reply.send(res);
            }
            ThreadCmd::Open { import, reply } => {
                if import && self.thread.active_at_ms.is_some() {
                    let _ = reply.send(Ok(Response::Ok));
                    return;
                }
                let mut thread = self.thread.clone();
                thread.active_at_ms = Some(now_ms());
                let result = self.core.commit(vec![Event::ThreadUpdated {
                    thread: thread.clone(),
                }]).map(|_| {
                    self.thread = thread;
                    self.ending = false;
                    Response::Ok
                });
                let _ = reply.send(result);
            }
            ThreadCmd::SetParent { parent, reply } => {
                let _ = reply.send(self.set_parent(parent));
            }
            ThreadCmd::SetWaits { titles, reply } => {
                self.thread.waits_for_threads = titles;
                // Not activity: keep `updated_at_ms` (sidebar order).
                let saved = self.core.commit(vec![Event::ThreadUpdated { thread: self.thread.clone() }]);
                let _ = reply.send(saved.map(|_| Response::Ok));
            }
            ThreadCmd::NoteTestRun { run, reply } => {
                let _ = reply.send(self.note_test_run(*run));
            }
            ThreadCmd::InterruptTestRun { run_id, reply } => {
                let _ = reply.send(self.interrupt_test_run(&run_id));
            }
            ThreadCmd::ReportResult { result, reply } => {
                let _ = reply.send(self.report_result(result));
            }
            ThreadCmd::Rename { title, reply } => {
                self.thread.title = title;
                self.thread.updated_at_ms = now_ms();
                let res = self.save_thread().map(|_| Response::Thread {
                    thread: self.thread.clone(),
                });
                let _ = reply.send(res);
            }
            ThreadCmd::AskSuggestion { turn_id } => {
                if self.suggest_after.as_ref() == Some(&turn_id) && self.thread.suggestion.is_none()
                {
                    self.ask_for_suggestion(turn_id);
                }
            }
            ThreadCmd::Suggested { turn_id, text } => {
                if self.suggest_after.as_ref() == Some(&turn_id) {
                    self.offer_suggestion(text);
                }
            }
            ThreadCmd::Handover { reason } => self.on_handover(reason),
            ThreadCmd::GeneratedTitle { placeholder, title } => {
                if self.thread.title == placeholder && title != placeholder {
                    self.thread.title = title;
                    // Keep `updated_at_ms`: a new name mustn't re-sort the
                    // sidebar.
                    if let Err(err) = self.core.commit(vec![Event::ThreadUpdated {
                        thread: self.thread.clone(),
                    }]) {
                        tracing::warn!(?err, "save generated title");
                    }
                }
            }
            ThreadCmd::SetupDone {
                turn_id,
                item_id,
                ok,
                text,
            } => self.on_setup_done(turn_id, item_id, ok, text),
            ThreadCmd::ShowView {
                title,
                html,
                make,
                reply,
            } => {
                let _ = reply.send(self.show_view(title, html, make));
            }
            ThreadCmd::AgentInfo { kind, reply } => {
                // Starts the agent if it isn't running (it answers at once).
                if let Err(err) = self.ensure_session() {
                    let _ = reply.send(Err(err));
                } else if let Some(s) = &self.session {
                    let (tx, rx) = tokio::sync::oneshot::channel();
                    let _ = s.commands.send(SessionCommand::Query { kind, reply: tx });
                    tokio::spawn(async move {
                        let res = match tokio::time::timeout(std::time::Duration::from_secs(20), rx)
                            .await
                        {
                            Ok(Ok(Ok(info))) => Ok(Response::AgentInfo { info }),
                            Ok(Ok(Err(msg))) => Err(ErrorBody::new(ErrorCode::Harness, msg)),
                            Ok(Err(_)) => Err(ErrorBody::new(
                                ErrorCode::Unsupported,
                                "this agent doesn't report that",
                            )),
                            Err(_) => Err(ErrorBody::new(
                                ErrorCode::Harness,
                                "the agent didn't answer",
                            )),
                        };
                        let _ = reply.send(res);
                    });
                }
            }
            ThreadCmd::StopBackgroundTask { task_id, reply } => {
                let _ = reply.send(self.stop_background_task(task_id));
            }
            ThreadCmd::StopSubagent { item_id, reply } => {
                let native = self
                    .subagents
                    .iter()
                    .find(|(_, id)| **id == item_id)
                    .map(|(n, _)| n.clone());
                let res = match (&self.session, native) {
                    (Some(s), Some(native)) => {
                        let _ = s.commands.send(SessionCommand::StopSubagent(native));
                        // Mark it stopped (shown as such, never as done).
                        let item = match self.core.live().remove(&item_id) {
                            Some(item) => Some(item),
                            None => self.load_item(&item_id).ok().flatten(),
                        };
                        if let Some(mut item) = item {
                            item.status = ItemStatus::Declined;
                            item.updated_at_ms = now_ms();
                            let _ = self.core.commit(vec![Event::ItemUpserted { item }]);
                        }
                        Ok(Response::Ok)
                    }
                    _ => Err(ErrorBody::new(
                        ErrorCode::Conflict,
                        "that subagent isn't running",
                    )),
                };
                let _ = reply.send(res);
            }
            ThreadCmd::Respond {
                request_id,
                decision,
                answer,
                reply,
            } => {
                let _ = reply.send(self.respond(request_id, decision, answer));
            }
            ThreadCmd::AnswerQuestion {
                request_id,
                decision,
                answer,
                reply,
            } => {
                let _ = reply.send(self.answer_question(&request_id, decision, answer));
            }
            ThreadCmd::SetPermissionMode { mode, reply } => {
                let matches = self.session_matches_harness();
                let restart = matches
                    && self.core.harness(&self.thread.harness).is_some_and(|h| {
                        h.permission_mode_requires_restart(self.thread.permission_mode, mode)
                    });
                if restart && (self.turn.is_some() || !self.thread.background_tasks.is_empty()) {
                    let _ = reply.send(Err(ErrorBody::new(
                        ErrorCode::Conflict,
                        "Stop the turn and any background work before switching Full Access.",
                    )));
                    return;
                }
                let previous = self.thread.permission_mode;
                self.thread.permission_mode = mode;
                let res = self.save_thread().map(|_| Response::Ok);
                if res.is_err() {
                    self.thread.permission_mode = previous;
                } else if restart {
                    self.restart_session = true;
                } else if matches
                    && self.thread.harness.as_str() != HarnessId::CODEX
                    && let Some(s) = &self.session
                {
                    let _ = s.commands.send(SessionCommand::SetPermissionMode(mode));
                }
                let _ = reply.send(res);
            }
            ThreadCmd::SetModel { model, reply } => {
                // What the session said it ran no longer holds.
                self.session_model = None;
                self.thread.model = model.clone();
                if self.session_matches_harness()
                    && let Some(s) = &self.session
                {
                    let _ = s.commands.send(SessionCommand::SetModel(model));
                }
                let res = self.save_thread().map(|_| Response::Ok);
                let _ = reply.send(res);
            }
            ThreadCmd::SetEffort { effort, reply } => {
                let live = self
                    .core
                    .harness(&self.thread.harness)
                    .is_some_and(|h| h.capabilities().live_effort_switch);
                if self.thread.effort != effort
                    && self.session_matches_harness()
                    && let Some(s) = &self.session
                {
                    if live {
                        let _ = s.commands.send(SessionCommand::SetEffort(effort.clone()));
                    } else {
                        self.restart_session = true;
                    }
                }
                self.thread.effort = effort;
                let res = self.save_thread().map(|_| Response::Ok);
                let _ = reply.send(res);
            }
            ThreadCmd::SetHarness {
                harness,
                model,
                effort,
                reply,
            } => {
                let _ = reply.send(self.set_harness(harness, model, effort));
            }
            ThreadCmd::Reverted {
                ordinal,
                files,
                reply,
            } => {
                let text = if files == 0 {
                    format!(
                        "Nothing to undo: files already match how they were before turn {ordinal}."
                    )
                } else {
                    self.pending_note = Some(format!(
                        "[Agentloft: the user reverted the workspace files to their state before turn {ordinal}. Changes made from that turn on are gone; re-read files before relying on earlier edits.]"
                    ));
                    format!(
                        "Restored {files} file{} to how they were before turn {ordinal}.",
                        if files == 1 { "" } else { "s" }
                    )
                };
                let res = self
                    .new_item(
                        None,
                        ItemBody::Notice {
                            level: loft_protocol::NoticeLevel::Info,
                            text: text.clone(),
                        },
                        ItemStatus::Completed,
                    )
                    .and_then(|item| self.core.commit(vec![Event::ItemUpserted { item }]))
                    .map(|_| Response::Text { text });
                let _ = reply.send(res);
            }
            ThreadCmd::SetPullRequest {
                pull_request,
                reply,
            } => {
                let res = crate::pull_requests::apply(&self.core, &mut self.thread, pull_request);
                let _ = reply.send(res);
            }
            ThreadCmd::SetLanded { landed, reply } => {
                // Not over a turn that has started since the look began.
                let res = if self.thread.landed == landed || (landed && self.turn.is_some()) {
                    Ok(Response::Ok)
                } else {
                    // Without touching `updated_at_ms`: the sidebar keeps
                    // its order.
                    self.thread.landed = landed;
                    self.core
                        .commit(vec![Event::ThreadUpdated {
                            thread: self.thread.clone(),
                        }])
                        .map(|_| Response::Ok)
                };
                let _ = reply.send(res);
            }
            ThreadCmd::Delete { .. }
            | ThreadCmd::Close(_)
            | ThreadCmd::Shutdown { .. }
            | ThreadCmd::Deliver { .. }
            | ThreadCmd::ReconnectAgent { .. }
            | ThreadCmd::PrepareWorkspace { .. }
            | ThreadCmd::ChooseWorkspace { .. }
            | ThreadCmd::SetBranch { .. }
            | ThreadCmd::SwitchBranchInTurn { .. } => {
                unreachable!("handled in run loop")
            }
        }
    }

    // -- the queue ----------------------------------------------------------

    /// What the queue is now, for the store and whoever watches the thread.
    fn queue_now(&self) -> Event {
        Event::QueueUpdated {
            thread_id: self.thread.id.clone(),
            queue: self.queue.clone(),
        }
    }

    /// Tell the store and whoever watches the thread what the queue is now.
    fn save_queue(&self) -> CoreResult<()> {
        self.core.commit(vec![self.queue_now()]).map(|_| ())
    }

    /// `cmd`, a message its client named being the command it comes to now; `None` for one
    /// the thread took before, which is answered.
    fn as_undelivered(&mut self, cmd: ThreadCmd) -> Option<ThreadCmd> {
        let ThreadCmd::Deliver { message, delivery, revision, reply } = cmd else {
            return Some(cmd);
        };
        match self.has_taken(message.id.as_ref()) {
            Ok(true) => {
                let _ = reply.send(Ok(Response::TakenBefore));
                return None;
            }
            Ok(false) => {}
            Err(err) => {
                let _ = reply.send(Err(err));
                return None;
            }
        }
        let working = self.turn.is_some();
        Some(match delivery {
            Delivery::NextTurn if !working => ThreadCmd::SendMessage { message, revision, reply },
            Delivery::Steer if !working || self.can_steer() => ThreadCmd::Steer { message, reply },
            Delivery::NextTurn | Delivery::Steer | Delivery::Queue => ThreadCmd::Enqueue { message, reply },
        })
    }

    /// Whether the thread took the message `id` before: it waits in the queue, was taken
    /// out of it, or is in the conversation.
    fn has_taken(&mut self, id: Option<&MessageId>) -> CoreResult<bool> {
        let Some(id) = id else {
            return Ok(false);
        };
        if self.thread.dropped_messages.contains(id) || self.queue.iter().any(|message| message.message_id.as_ref() == Some(id)) {
            return Ok(true);
        }
        let said = match self.said.take() {
            Some(said) => said,
            None => self.core.with_store(|store| store.top_level_items(&self.thread.id))?.into_iter().filter_map(message_id).collect(),
        };
        Ok(self.said.insert(said).contains(id))
    }

    fn enqueue(&mut self, message: Written) -> CoreResult<Response> {
        // Nothing to wait for (the turn ended as this was on its way).
        if self.turn.is_none() && self.queue.is_empty() {
            return self.send(message);
        }
        let draft = self.take_draft_of(&message);
        self.queue.push(QueuedMessage {
            id: self.core.next_queued_id(),
            text: message.text,
            attachments: message.attachments,
            queued_at_ms: message.at_ms,
            message_id: message.id,
        });
        let mut events = vec![self.queue_now()];
        // Not activity: keep `updated_at_ms` (sidebar order).
        events.extend(draft.is_some().then(|| Event::ThreadUpdated { thread: self.thread.clone() }));
        if let Err(error) = self.core.commit(events) {
            // The sender keeps its draft on error. Do not send a second copy later.
            self.queue.pop();
            self.thread.draft = draft.or(self.thread.draft.take());
            return Err(error);
        }
        Ok(Response::Ok)
    }

    /// Take the draft `message` was typed as, if the thread still has it: a client that
    /// wrote it while it was not connected could not say that it was sent.
    fn take_draft_of(&mut self, message: &Written) -> Option<String> {
        self.thread.draft.take_if(|draft| message.id.is_some() && message.text.starts_with(draft.trim()))
    }

    /// Take the message `id` out of the queue, unsent.
    fn dequeue(&mut self, id: u64) -> CoreResult<Response> {
        let Some(index) = self.queue.iter().position(|message| message.id == id) else {
            return Ok(Response::Ok);
        };
        let message = self.queue.remove(index);
        let mut events = vec![self.queue_now()];
        if let Some(name) = &message.message_id {
            self.thread.dropped_messages.push(name.clone());
            // Not activity: keep `updated_at_ms` (sidebar order).
            events.push(Event::ThreadUpdated { thread: self.thread.clone() });
        }
        if let Err(error) = self.core.commit(events) {
            if message.message_id.is_some() {
                self.thread.dropped_messages.pop();
            }
            self.queue.insert(index, message);
            return Err(error);
        }
        Ok(Response::Ok)
    }

    /// A queued message, now: into the running turn if there is one (it
    /// stays queued if the agent can't take it), else as the next turn.
    fn send_queued(&mut self, id: u64) -> CoreResult<Response> {
        let Some(index) = self.queue.iter().position(|m| m.id == id) else {
            return Err(ErrorBody::new(
                ErrorCode::NotFound,
                "that message is no longer queued",
            ));
        };
        self.send_from_queue(index)
    }

    /// Send the message at `index` of the queue, where it stays when that fails.
    fn send_from_queue(&mut self, index: usize) -> CoreResult<Response> {
        let message = self.queue.remove(index);
        let sent = self.steer(Written::queued(&message));
        if sent.is_err() {
            self.queue.insert(index, message);
        }
        sent
    }

    /// A turn completed: the first message in line starts the next one.
    /// (After one that failed or was stopped the queue waits: the user
    /// sends the next when they have seen what happened.)
    fn send_next_queued(&mut self) {
        if self.turn.is_some() || self.queue.is_empty() {
            return;
        }
        if let Err(err) = self.send_from_queue(0) {
            tracing::warn!(thread = %self.thread.id, err = %err.message, "queued message not sent");
        }
    }

    // -- usage limits -------------------------------------------------------

    fn resume_at_reset(&mut self, on: bool) -> CoreResult<Response> {
        let Some(limit) = self.thread.limit.as_mut() else {
            return Err(ErrorBody::new(
                ErrorCode::Conflict,
                "this thread isn't stopped by a usage limit",
            ));
        };
        if on && limit.resets_at_ms.is_none() {
            return Err(ErrorBody::new(
                ErrorCode::Conflict,
                "the agent didn't say when the limit resets",
            ));
        }
        if limit.resume != on {
            limit.resume = on;
            let limit = *limit;
            // Not activity: keep `updated_at_ms` (sidebar order).
            self.core.commit(vec![Event::ThreadUpdated {
                thread: self.thread.clone(),
            }])?;
            self.core.limit_changed(&self.thread.id, Some(limit));
        }
        Ok(Response::Ok)
    }

    /// The limit reset and the thread was to carry on: do, unless the user
    /// got there first (a turn since clears the limit).
    fn on_limit_reset(&mut self) {
        if self.turn.is_some() || !self.thread.limit.is_some_and(|l| l.resume) {
            return;
        }
        self.resumed = true;
        if let Err(err) = self.send(Written::now("Continue where you left off.".to_owned(), Vec::new(), None)) {
            self.resumed = false;
            tracing::warn!(thread = %self.thread.id, err = %err.message, "resume after limit reset");
        }
    }

    fn session_matches_harness(&self) -> bool {
        self.session.is_some() && self.session_harness.as_ref() == Some(&self.thread.harness)
    }

    /// Switch the thread's active harness. Allowed before the first message
    /// and between turns on a started thread; context is handed off once the
    /// next message runs on the new harness.
    fn set_harness(
        &mut self,
        harness: HarnessId,
        model: Option<String>,
        effort: Option<String>,
    ) -> CoreResult<Response> {
        if self.core.harness(&harness).is_none() {
            return Err(ErrorBody::new(
                ErrorCode::BadRequest,
                format!("unknown harness `{harness}`"),
            ));
        }
        if self.turn.is_some() || self.pending_start.is_some() {
            return Err(ErrorBody::new(
                ErrorCode::Conflict,
                "Wait for the current turn to finish before switching agents.",
            ));
        }
        if !self.thread.background_tasks.is_empty() && harness != self.thread.harness {
            return Err(ErrorBody::new(
                ErrorCode::Conflict,
                "Wait for background work to finish, or stop it, before switching agents.",
            ));
        }
        if harness == self.thread.harness {
            let mut changed = false;
            if model.is_some() && self.thread.model != model {
                self.session_model = None;
                self.thread.model = model;
                changed = true;
            }
            if effort.is_some() && self.thread.effort != effort {
                self.thread.effort = effort;
                changed = true;
            }
            if changed {
                self.save_thread()?;
            }
            return Ok(Response::Thread {
                thread: self.thread.clone(),
            });
        }

        let turns = self.core.with_store(|s| s.turns(&self.thread.id))?;
        let started = !turns.is_empty();
        if !started && self.thread.aside_of().is_some() {
            return Err(ErrorBody::new(
                ErrorCode::Conflict,
                "Only this agent can take over what was said: ask your question first, then switch agents.",
            ));
        }
        let old_harness = self.thread.harness.clone();
        let mut events = Vec::new();

        if started {
            // Stamp legacy turns that predate `Turn::harness` so handoff
            // attribution and deltas stay exact.
            let mut max_terminal = 0u32;
            for mut t in turns {
                if t.harness.is_none() {
                    t.harness = Some(old_harness.clone());
                    if t.status.is_terminal() {
                        max_terminal = max_terminal.max(t.ordinal);
                    }
                    events.push(Event::TurnUpdated { turn: t });
                } else if t.harness.as_ref() == Some(&old_harness) && t.status.is_terminal() {
                    max_terminal = max_terminal.max(t.ordinal);
                }
            }
            let entry = self
                .thread
                .harness_sessions
                .entry(old_harness.as_str().to_owned())
                .or_default();
            if self.thread.native_session_id.is_some() {
                entry.native_session_id = self.thread.native_session_id.clone();
            }
            if entry.last_seen_ordinal == 0 && max_terminal > 0 {
                entry.last_seen_ordinal = max_terminal;
            }
            entry.model = self.thread.model.clone();
            entry.effort = self.thread.effort.clone();
        }

        let (default_model, default_mode, default_effort) =
            crate::thread_defaults(&self.core.config(), &harness);
        let saved = self.thread.harness_sessions.get(harness.as_str()).cloned();

        self.thread.harness = harness;
        self.thread.native_session_id = saved.as_ref().and_then(|s| s.native_session_id.clone());
        self.thread.model = model
            .or_else(|| saved.as_ref().and_then(|s| s.model.clone()))
            .or(default_model);
        self.thread.effort = effort
            .or_else(|| saved.as_ref().and_then(|s| s.effort.clone()))
            .or(default_effort);
        if !started {
            self.thread.permission_mode = default_mode;
        }
        self.thread.slash_commands.clear();
        self.thread.command_info.clear();
        if self.session_harness.as_ref() != Some(&self.thread.harness) {
            self.session_model = None;
        }
        self.thread.updated_at_ms = now_ms();
        events.push(Event::ThreadUpdated {
            thread: self.thread.clone(),
        });
        self.core.commit(events)?;
        Ok(Response::Thread {
            thread: self.thread.clone(),
        })
    }

    /// Decide whether sending `text` on the thread's current harness needs a
    /// cross-harness context handoff, and build the budgeted payload.
    fn plan_cross_harness_handoff(
        &self,
        text: &str,
        attachments: &[AttachmentRef],
    ) -> CoreResult<Option<PlannedHandoff>> {
        // Slash commands (e.g. `/compact`, `/status`, `/clear`) must reach
        // the harness bare; inline context waits for the next normal message.
        if is_slash_command(text) {
            return Ok(None);
        }
        let (turns, items) = self
            .core
            .with_store(|s| Ok((s.turns(&self.thread.id)?, s.items(&self.thread.id)?)))?;
        if turns.is_empty() {
            return Ok(None);
        }

        // Latest completed `/clear` turn resets the conversation boundary.
        let clear_turn_ids: HashSet<&TurnId> = items
            .iter()
            .filter_map(|i| match (&i.turn_id, &i.body) {
                (Some(tid), ItemBody::UserMessage { text, .. })
                    if text.split_whitespace().next() == Some("/clear") =>
                {
                    Some(tid)
                }
                _ => None,
            })
            .collect();
        let clear_boundary = turns
            .iter()
            .filter(|t| t.status == TurnStatus::Completed && clear_turn_ids.contains(&t.id))
            .map(|t| t.ordinal)
            .max()
            .unwrap_or(0);

        let target = &self.thread.harness;
        let saved = self.thread.harness_sessions.get(target.as_str());
        let saved_native = saved
            .and_then(|s| s.native_session_id.as_ref())
            .or(self.thread.native_session_id.as_ref());
        let saved_seen = saved.map(|s| s.last_seen_ordinal).unwrap_or(0);

        // If `/clear` ran after the target harness last saw this thread, its
        // saved native session still holds pre-clear history: start fresh.
        let reset_native_session = saved_native.is_some() && clear_boundary > saved_seen;
        let can_resume_target = !reset_native_session && saved_native.is_some() && saved_seen > 0;
        let since_ordinal = if can_resume_target {
            saved_seen.max(clear_boundary)
        } else {
            clear_boundary
        };

        let source_turns: Vec<&Turn> = turns
            .iter()
            .filter(|t| {
                t.ordinal > since_ordinal
                    && t.status.is_terminal()
                    && !clear_turn_ids.contains(&t.id)
            })
            .collect();

        let Some(from_turn) = source_turns
            .iter()
            .rev()
            .find(|t| t.harness.as_ref() != Some(target))
            .copied()
        else {
            return Ok(None);
        };

        let strategy = if can_resume_target {
            HandoffStrategy::Delta
        } else {
            HandoffStrategy::Full
        };
        let from_harness = from_turn.harness.clone().unwrap_or_else(|| target.clone());
        let from_model = from_turn.model.clone();
        let (target_used, target_window) = if can_resume_target {
            let last_ctx = turns
                .iter()
                .rev()
                .filter(|t| t.harness.as_ref() == Some(target))
                .find_map(|t| t.context);
            let window = turns
                .iter()
                .rev()
                .filter(|t| t.harness.as_ref() == Some(target))
                .find_map(|t| t.context.and_then(|c| c.window));
            (last_ctx.map(|c| c.tokens), window)
        } else {
            (None, None)
        };

        let token_cap = crate::handoff::handoff_token_cap();
        let budget = crate::handoff::handoff_budget(
            token_cap,
            text,
            attachments,
            target_used,
            target_window,
        );
        let excluded_turn_ids: HashSet<&TurnId> = turns
            .iter()
            .filter(|t| t.ordinal <= since_ordinal)
            .map(|t| &t.id)
            .collect();
        let min_unturned_ordinal = items
            .iter()
            .filter(|i| {
                i.turn_id
                    .as_ref()
                    .is_some_and(|tid| excluded_turn_ids.contains(tid))
            })
            .map(|i| i.ordinal + 1)
            .max()
            .unwrap_or(0);

        let mut prepared = crate::handoff::prepare_handoff(crate::handoff::HandoffInput {
            thread_id: &self.thread.id,
            strategy,
            covered_turns: &source_turns,
            items: &items,
            fallback_harness: &from_harness,
            include_inherited: strategy == HandoffStrategy::Full && clear_boundary == 0,
            min_unturned_ordinal,
            budget,
        });

        // If resuming a native session for a delta handoff fails (e.g. Codex
        // thread expired on disk), carry a full-thread fallback for the fresh session.
        if strategy == HandoffStrategy::Delta {
            let full_turns: Vec<&Turn> = turns
                .iter()
                .filter(|t| {
                    t.ordinal > clear_boundary
                        && t.status.is_terminal()
                        && !clear_turn_ids.contains(&t.id)
                })
                .collect();
            let full_budget =
                crate::handoff::handoff_budget(token_cap, text, attachments, None, target_window);
            let full_excluded: HashSet<&TurnId> = turns
                .iter()
                .filter(|t| t.ordinal <= clear_boundary)
                .map(|t| &t.id)
                .collect();
            let full_min_unturned = items
                .iter()
                .filter(|i| {
                    i.turn_id
                        .as_ref()
                        .is_some_and(|tid| full_excluded.contains(tid))
                })
                .map(|i| i.ordinal + 1)
                .max()
                .unwrap_or(0);
            let full = crate::handoff::prepare_handoff(crate::handoff::HandoffInput {
                thread_id: &self.thread.id,
                strategy: HandoffStrategy::Full,
                covered_turns: &full_turns,
                items: &items,
                fallback_harness: &from_harness,
                include_inherited: clear_boundary == 0,
                min_unturned_ordinal: full_min_unturned,
                budget: full_budget,
            });
            prepared.context.full_fallback = Some(Box::new(full.context));
        }

        Ok(Some(PlannedHandoff {
            from_harness,
            from_model,
            strategy,
            prepared,
            can_resume_target,
            reset_native_session,
        }))
    }

    /// Whether the agent's last turn was still going at `at_ms`.
    fn was_working_at(&self, at_ms: i64) -> CoreResult<bool> {
        let turns = self.core.with_store(|s| s.turns(&self.thread.id))?;
        Ok(turns.last().and_then(|turn| turn.ended_at_ms).is_some_and(|ended| at_ms < ended))
    }

    /// Start a turn with `message`. The agent is told when it was written before its last turn
    /// ended.
    fn send(&mut self, message: Written) -> CoreResult<Response> {
        if self.turn.is_some() {
            return Err(ErrorBody::new(
                ErrorCode::Conflict,
                "a turn is already running in this thread",
            ));
        }
        self.flush_output()?;
        let body = message.body();
        let Written { text, attachments, at_ms: written_at_ms, id, left_queue } = message;
        self.turn_started = false;
        self.turn_deferred_handoff =
            is_slash_command(&text) && text.split_whitespace().next() != Some("/clear");
        self.active_handoff = None;
        self.pending_handoff_ctx = None;

        // Plan any cross-harness handoff before starting the session or
        // deciding whether to idle-compact.
        let planned_handoff = self.plan_cross_harness_handoff(&text, &attachments)?;
        if planned_handoff
            .as_ref()
            .is_some_and(|p| p.reset_native_session)
        {
            self.thread.native_session_id = None;
            if let Some(entry) = self
                .thread
                .harness_sessions
                .get_mut(self.thread.harness.as_str())
            {
                entry.native_session_id = None;
                entry.last_seen_ordinal = 0;
            }
        }

        // Worked out before this turn joins the thread's turns. Not for a
        // message that compacts or clears the conversation itself, nor on a
        // cross-harness handoff.
        let command = text.split_whitespace().next().unwrap_or_default();
        let compact_first = (planned_handoff.is_none()
            && !matches!(command, "/compact" | "/clear"))
        .then(|| self.idle_compaction(now_ms()))
        .flatten();
        self.ensure_session()?;
        if self.thread.started_at_ms.is_none() || self.thread.draft.is_some() {
            self.thread.started_at_ms.get_or_insert_with(now_ms);
            self.thread.draft = None;
            self.save_thread()?;
        }

        let now = now_ms();
        let written_while_working = self.was_working_at(written_at_ms)?;
        let ordinal = self
            .core
            .with_store(|s| s.next_turn_ordinal(&self.thread.id))?;
        let turn = Turn {
            id: TurnId::new(),
            thread_id: self.thread.id.clone(),
            ordinal,
            status: TurnStatus::Running,
            started_at_ms: now,
            ended_at_ms: None,
            usage: None,
            error: None,
            checkpoint_before: None,
            checkpoint_after: None,
            native_turn: None,
            changes: None,
            context: None,
            model: None,
            effort: None,
            permission_mode: Some(self.thread.permission_mode),
            harness: Some(self.thread.harness.clone()),
            result: None,
        };
        let mut next_ord = self.next_item_ordinal()?;
        let handoff_item = if let Some(plan) = planned_handoff {
            let item = Item {
                id: ItemId::new(),
                thread_id: self.thread.id.clone(),
                turn_id: Some(turn.id.clone()),
                ordinal: next_ord,
                status: ItemStatus::InProgress,
                body: ItemBody::Handoff {
                    from_harness: plan.from_harness,
                    from_model: plan.from_model,
                    to_harness: self.thread.harness.clone(),
                    to_model: self.thread.model.clone(),
                    strategy: plan.strategy,
                    selected_items: plan.prepared.selected_items,
                    omitted_items: plan.prepared.omitted_items,
                    delivery: None,
                    text: plan.prepared.context.inline.clone(),
                },
                updated_at_ms: now,
                parent_id: None,
                started_at_ms: Some(now),
            };
            next_ord += 1;
            self.active_handoff = Some((item.id.clone(), plan.can_resume_target));
            self.pending_handoff_ctx = Some(plan.prepared.context);
            Some(item)
        } else {
            None
        };
        let user_item = Item {
            id: ItemId::new(),
            thread_id: self.thread.id.clone(),
            turn_id: Some(turn.id.clone()),
            ordinal: next_ord,
            status: ItemStatus::InProgress,
            body,
            updated_at_ms: now,
            parent_id: None,
            started_at_ms: Some(written_at_ms),
        };
        next_ord += 1;
        // A new worktree in place of one that was cleaned up: said in the
        // conversation, and to the agent with this prompt.
        let renewed = match self.core.take_pending_note(&self.thread.id) {
            Some((notice, note)) => {
                self.pending_note = Some(match self.pending_note.take() {
                    Some(earlier) => format!("{earlier}\n{note}"),
                    None => note,
                });
                Some(Item {
                    id: ItemId::new(),
                    thread_id: self.thread.id.clone(),
                    turn_id: Some(turn.id.clone()),
                    ordinal: next_ord,
                    status: ItemStatus::Completed,
                    body: ItemBody::Notice {
                        level: loft_protocol::NoticeLevel::Info,
                        text: notice,
                    },
                    updated_at_ms: now,
                    parent_id: None,
                    started_at_ms: Some(now),
                })
            }
            None => None,
        };
        if ordinal == 1 && self.thread.title == "New thread" {
            self.thread.title = title_from(&text);
            self.generate_title(&text, &attachments);
        }
        self.thread.active_at_ms = Some(now);
        self.ending = false;
        let previous_status = self.thread.status;
        self.thread.status = ThreadStatus::Running;
        self.thread.updated_at_ms = now;
        // The agent may change the worktree; looked at again when it ends.
        self.thread.landed = false;
        self.limit_hit = None;
        if self.thread.limit.take().is_some() {
            self.core.limit_changed(&self.thread.id, None);
        }
        self.thread.suggestion = None;
        self.suggest_after = None;
        let mut events = vec![Event::TurnStarted { turn: turn.clone() }];
        events.extend(handoff_item.map(|item| Event::ItemUpserted { item }));
        events.push(Event::ItemUpserted { item: user_item.clone() });
        events.extend(renewed.map(|item| Event::ItemUpserted { item }));
        events.extend(self.moot_questions());
        events.push(Event::ThreadUpdated {
            thread: self.thread.clone(),
        });
        events.extend(left_queue.then(|| self.queue_now()));
        if let Err(error) = self.core.commit(events) {
            self.thread.status = previous_status;
            return Err(error);
        }
        self.keep_said(id);
        self.questions.clear();
        self.turn = Some(turn.clone());
        self.undelivered = vec![user_item];
        let text = if written_while_working && !is_slash_command(&text) {
            format!("{text}\n\n{}", written_while_working_note(written_at_ms, now))
        } else {
            text
        };

        // Compact a conversation that sat idle first; the message follows
        // once that's done.
        let prompt = match compact_first {
            Some(why) => {
                let notice = self.new_item(
                    Some(turn.id.clone()),
                    ItemBody::Notice {
                        level: loft_protocol::NoticeLevel::Info,
                        text: why,
                    },
                    ItemStatus::Completed,
                )?;
                self.core
                    .commit(vec![Event::ItemUpserted { item: notice }])?;
                self.after_compact = Some(Held { text, attachments, stopping: false });
                ("/compact".to_owned(), Vec::new())
            }
            None => (text, attachments),
        };
        // Snapshot the work tree first; the prompt goes out once that's done
        // so the turn's diff covers exactly the agent's changes.
        self.pending_start = Some(prompt);
        // A new worktree's setup runs first, so the turn's checkpoint (and
        // diff) start after it.
        match self.core.take_pending_setup(&self.thread.id) {
            Some(cmd) if self.setup_needs_asking(&cmd) => self.ask_setup(&turn, cmd)?,
            Some(cmd) => self.run_setup(&turn, cmd)?,
            None => self.capture_checkpoint(&turn, true),
        }
        Ok(Response::Ok)
    }

    /// Remember that the conversation holds the message `id`.
    fn keep_said(&mut self, id: Option<MessageId>) {
        if let Some(said) = &mut self.said {
            said.extend(id);
        }
    }

    /// Whether the running turn takes messages.
    fn can_steer(&self) -> bool {
        let agent_takes = self
            .core
            .harness(&self.thread.harness)
            .is_some_and(|h| h.capabilities().steer);
        self.prompt_waits() || (agent_takes && self.session.as_ref().is_some_and(|session| !session.commands.is_closed()))
    }

    /// Whether the running turn's prompt is not sent yet (the checkpoint is being taken, or
    /// the conversation is being compacted first): a message joins it.
    fn prompt_waits(&self) -> bool {
        self.pending_start.is_some() || self.after_compact.is_some()
    }

    /// Stop the running turn, or with `send_held` only the compaction its message still waits
    /// for, unless that is being stopped already.
    fn interrupt(&mut self, send_held: bool) -> CoreResult<Response> {
        let held = self.after_compact.take();
        if send_held
            && self.setup_asked.is_none()
            && let Some(held) = held.filter(|held| !held.stopping)
        {
            return self.stop_compaction(held);
        }
        if self.pending_start.take().is_some() {
            // The prompt never reached the agent; just end the turn.
            if self.setup_asked.take().is_some() {
                let _ = self.resolve_request(Self::SETUP_REQUEST, Some(DecisionKind::DenyAndStop));
            }
            return self.finish_turn(TurnStatus::Interrupted, None, None).map(|_| Response::Ok);
        }
        match (&self.session, &self.turn) {
            (Some(s), Some(_)) => {
                let _ = s.commands.send(SessionCommand::Interrupt);
                Ok(Response::Ok)
            }
            _ if !self.unsaved.is_empty() => self.flush_output().map(|_| Response::Ok),
            _ => Err(ErrorBody::new(ErrorCode::Conflict, "no running turn")),
        }
    }

    /// Have `held` go to the agent without the compaction it waits for: in its place when the
    /// agent was not asked for it yet, else once the agent stopped compacting.
    fn stop_compaction(&mut self, held: Held) -> CoreResult<Response> {
        if let Some(prompt) = &mut self.pending_start {
            *prompt = (held.text, held.attachments);
            self.say_compaction_stopped()?;
            return Ok(Response::Ok);
        }
        self.after_compact = Some(Held { stopping: true, ..held });
        if let Some(session) = &self.session {
            let _ = session.commands.send(SessionCommand::Interrupt);
        }
        Ok(Response::Ok)
    }

    fn say_compaction_stopped(&self) -> CoreResult<()> {
        self.say(loft_protocol::NoticeLevel::Info, "Sending the message without compacting first".into())
    }

    /// Say `text` in the running turn.
    fn say(&self, level: loft_protocol::NoticeLevel, text: String) -> CoreResult<()> {
        let item = self.new_item(self.turn_id(), ItemBody::Notice { level, text }, ItemStatus::Completed)?;
        self.core.commit(vec![Event::ItemUpserted { item }])?;
        Ok(())
    }

    /// `message` into the running turn, without stopping it: it shows in
    /// the turn now, and the agent takes it in at its next step. With no
    /// turn running it's an ordinary message.
    fn steer(&mut self, message: Written) -> CoreResult<Response> {
        let Some(turn) = self.turn.clone() else {
            return self.send(message);
        };
        if !self.can_steer() {
            return Err(ErrorBody::new(
                ErrorCode::Conflict,
                "this agent can't take a message mid-turn; it will be sent when the turn ends",
            ));
        }
        let waits = self.prompt_waits();
        let status = if waits {
            ItemStatus::InProgress
        } else {
            ItemStatus::Completed
        };
        let mut item = self.new_item(Some(turn.id.clone()), message.body(), status)?;
        self.take_draft_of(&message);
        let Written { text, attachments, at_ms, id, left_queue } = message;
        item.started_at_ms = Some(at_ms);
        let mut events = vec![Event::ItemUpserted { item: item.clone() }];
        events.extend(self.moot_questions());
        self.questions.clear();
        self.stop_waiting();
        self.thread.updated_at_ms = now_ms();
        events.push(Event::ThreadUpdated {
            thread: self.thread.clone(),
        });
        events.extend(left_queue.then(|| self.queue_now()));
        self.core.commit(events)?;
        self.keep_said(id);
        if waits {
            self.undelivered.push(item);
        }
        let held = self.after_compact.as_mut().map(|held| (&mut held.text, &mut held.attachments));
        let pending = self.pending_start.as_mut().map(|(text, attachments)| (text, attachments));
        if let Some((prompt, images)) = held.or(pending) {
            prompt.push_str("\n\n");
            prompt.push_str(&text);
            images.extend(attachments);
            return Ok(Response::Ok);
        }
        let (text, images) = crate::agent_input(text, attachments);
        // An agent that ends just now fails the turn, with the message in it.
        if let Some(session) = &self.session {
            let _ = session.commands.send(SessionCommand::Steer(TurnInput {
                text,
                images,
                handoff: None,
            }));
        }
        Ok(Response::Ok)
    }

    /// The setup command comes from the project's own config: a cloned
    /// repository's, or one an agent just edited. It runs outside any
    /// agent's sandbox, so it is asked about first, unless this very
    /// command was allowed for the project before, or the thread has full
    /// access (its agent could run it anyway).
    fn setup_needs_asking(&self, cmd: &str) -> bool {
        let mode = self
            .core
            .mode_or_default(&self.thread.harness, self.thread.permission_mode);
        mode != PermissionMode::FullAccess
            && !self.core.setup_approved(&self.thread.project_id, cmd)
    }

    const SETUP_REQUEST: &'static str = "agentloft-worktree-setup";

    /// Open an approval card for what the agent asked to do through
    /// Agentloft's own tools (`ThreadCmd::AskAgent`).
    fn ask_agent(
        &mut self,
        title: String,
        reason: String,
        decided: oneshot::Sender<bool>,
    ) -> CoreResult<()> {
        let key = format!("agentloft-ask-{}", uuid::Uuid::new_v4());
        let request = RuntimeRequest {
            id: RequestId::new(),
            thread_id: self.thread.id.clone(),
            turn_id: self.turn_id(),
            item_id: None,
            kind: RequestKind::ToolApproval,
            title: format!("Agentloft: {title}"),
            detail: serde_json::json!({ "decision_reason": reason }),
            options: vec![DecisionKind::AllowOnce, DecisionKind::Deny],
            status: RequestStatus::Open,
            decision: None,
            opened_at_ms: now_ms(),
            reply: None,
        };
        self.requests.insert(request.id.clone(), key.clone());
        self.agent_asked.insert(key, decided);
        self.thread.status = ThreadStatus::WaitingApproval;
        self.thread.updated_at_ms = now_ms();
        self.core.commit(vec![
            Event::RequestOpened { request },
            Event::ThreadUpdated {
                thread: self.thread.clone(),
            },
        ])?;
        Ok(())
    }

    fn ask_setup(&mut self, turn: &Turn, cmd: String) -> CoreResult<()> {
        let request = RuntimeRequest {
            id: RequestId::new(),
            thread_id: self.thread.id.clone(),
            turn_id: Some(turn.id.clone()),
            item_id: None,
            kind: RequestKind::ToolApproval,
            title: format!("Worktree setup: {cmd}"),
            detail: serde_json::json!({
                "input": { "command": cmd },
                "decision_reason": "This project's .agentloft/config.toml asks to run this to set up \
                    the new worktree, outside the agent's sandbox. Allowed, it runs without asking \
                    until the command changes. Denied, the agent starts without it.",
            }),
            options: vec![
                DecisionKind::AllowOnce,
                DecisionKind::Deny,
                DecisionKind::DenyAndStop,
            ],
            status: RequestStatus::Open,
            decision: None,
            opened_at_ms: now_ms(),
            reply: None,
        };
        self.requests
            .insert(request.id.clone(), Self::SETUP_REQUEST.to_owned());
        self.setup_asked = Some((request.id.clone(), cmd));
        self.thread.status = ThreadStatus::WaitingApproval;
        self.thread.updated_at_ms = now_ms();
        self.core.commit(vec![
            Event::RequestOpened { request },
            Event::ThreadUpdated {
                thread: self.thread.clone(),
            },
        ])?;
        Ok(())
    }

    /// The person answered whether the setup command may run.
    fn answer_setup(&mut self, cmd: String, decision: DecisionKind) -> CoreResult<Response> {
        self.resolve_request_with(Self::SETUP_REQUEST, Some(decision), None)?;
        let Some(turn) = self.turn.clone() else {
            return Ok(Response::Ok);
        };
        match decision {
            DecisionKind::AllowOnce | DecisionKind::AllowSession => {
                self.core.approve_setup(&self.thread.project_id, &cmd);
                self.run_setup(&turn, cmd)?;
            }
            DecisionKind::Deny => {
                let notice = self.new_item(
                    Some(turn.id.clone()),
                    ItemBody::Notice {
                        level: loft_protocol::NoticeLevel::Warning,
                        text: format!("Worktree setup skipped: `{cmd}`"),
                    },
                    ItemStatus::Completed,
                )?;
                self.core
                    .commit(vec![Event::ItemUpserted { item: notice }])?;
                self.pending_note = Some(
                    "[Agentloft: the person chose not to run this project's worktree setup \
                     command, so dependencies may be missing.]"
                        .to_owned(),
                );
                self.capture_checkpoint(&turn, true);
            }
            DecisionKind::DenyAndStop => {
                self.pending_start = None;
                self.finish_turn(TurnStatus::Interrupted, None, None)?;
            }
        }
        Ok(Response::Ok)
    }

    fn run_setup(&mut self, turn: &Turn, cmd: String) -> CoreResult<()> {
        let item = self.new_item(
            Some(turn.id.clone()),
            ItemBody::Notice {
                level: loft_protocol::NoticeLevel::Info,
                text: format!("Setting up the worktree: `{cmd}`…"),
            },
            ItemStatus::InProgress,
        )?;
        let item_id = item.id.clone();
        self.core.commit(vec![Event::ItemUpserted { item }])?;
        let env = self.core.env();
        // A login shell, so the script sees what the user's terminal does;
        // `cmd /C` on Windows.
        let (shell, flag) = if cfg!(windows) {
            ("cmd.exe".to_owned(), "/C")
        } else {
            let shell = env
                .get("SHELL")
                .cloned()
                .unwrap_or_else(|| "/bin/sh".into());
            (shell, "-lc")
        };
        let cwd = self.thread.cwd.clone();
        let tx = self.self_tx.clone();
        let turn_id = turn.id.clone();
        tokio::spawn(async move {
            let started = std::time::Instant::now();
            let run = tokio::process::Command::new(&shell)
                .args([flag, &cmd])
                .current_dir(&cwd)
                .env_clear()
                .envs(env.iter())
                .stdin(std::process::Stdio::null())
                .kill_on_drop(true)
                .output();
            let (ok, text) =
                match tokio::time::timeout(std::time::Duration::from_secs(15 * 60), run).await {
                    Ok(Ok(out)) if out.status.success() => (
                        true,
                        format!(
                            "Worktree set up: `{cmd}` ({:.1}s)",
                            started.elapsed().as_secs_f64()
                        ),
                    ),
                    Ok(Ok(out)) => {
                        let all = format!(
                            "{}{}",
                            String::from_utf8_lossy(&out.stdout),
                            String::from_utf8_lossy(&out.stderr)
                        );
                        let tail: Vec<&str> = all.lines().rev().take(12).collect();
                        let tail: Vec<&str> = tail.into_iter().rev().collect();
                        (
                            false,
                            format!(
                                "Setup failed ({}): `{cmd}`\n{}",
                                out.status,
                                tail.join("\n")
                            ),
                        )
                    }
                    Ok(Err(err)) => (false, format!("Setup couldn't start: `{cmd}`: {err}")),
                    Err(_) => (false, format!("Setup timed out after 15 minutes: `{cmd}`")),
                };
            if let Some(tx) = tx.upgrade() {
                let _ = tx.send(ThreadCmd::SetupDone {
                    turn_id,
                    item_id,
                    ok,
                    text,
                });
            }
        });
        Ok(())
    }

    fn on_setup_done(&mut self, turn_id: TurnId, item_id: ItemId, ok: bool, text: String) {
        if let Ok(Some(mut item)) = self.load_item(&item_id) {
            item.status = ItemStatus::Completed;
            item.body = ItemBody::Notice {
                level: if ok {
                    loft_protocol::NoticeLevel::Info
                } else {
                    loft_protocol::NoticeLevel::Warning
                },
                text: text.clone(),
            };
            item.updated_at_ms = now_ms();
            let _ = self.core.commit(vec![Event::ItemUpserted { item }]);
        }
        // Stopped while setting up: nothing more to do.
        let Some(turn) = self.turn.clone().filter(|t| t.id == turn_id) else {
            return;
        };
        if self.pending_start.is_none() {
            return;
        }
        if !ok {
            // The agent goes ahead, but knows the environment may be incomplete.
            self.pending_note = Some(format!(
                "[Agentloft: the worktree setup command failed, so dependencies may be missing.]\n{text}"
            ));
        }
        self.capture_checkpoint(&turn, true);
    }

    fn capture_checkpoint(&self, turn: &Turn, before: bool) {
        let dir = std::path::PathBuf::from(&self.thread.cwd);
        let ref_name = format!(
            "{}/{}/{}-{}",
            crate::checkpoints::REF_PREFIX,
            self.thread.id,
            turn.ordinal,
            if before { "before" } else { "after" }
        );
        let message = format!(
            "code-code checkpoint: thread {} turn {} ({})",
            self.thread.id,
            turn.ordinal,
            if before { "before" } else { "after" }
        );
        let tx = self.self_tx.clone();
        let turn_id = turn.id.clone();
        let start = turn.checkpoint_before.clone().filter(|_| !before);
        tokio::spawn(async move {
            let (sha, changes) = tokio::task::spawn_blocking(move || {
                loft_git::repo_root(&dir)?;
                let sha = match crate::checkpoints::checkpoint(&dir, &ref_name, &message) {
                    Ok(sha) => sha,
                    Err(err) => {
                        tracing::warn!(%err, "checkpoint failed");
                        return None;
                    }
                };
                // What the turn changed, for its "changed files" card.
                let changes = start.and_then(|start| {
                    loft_git::turn_diff(&dir, &start, &sha, false)
                        .inspect_err(|err| tracing::warn!(%err, "turn diff stat failed"))
                        .ok()
                        .map(|d| d.files.into_iter().map(file_stat).collect())
                });
                Some((Some(sha), changes))
            })
            .await
            .ok()
            .flatten()
            .unwrap_or((None, None));
            if let Some(tx) = tx.upgrade() {
                let _ = tx.send(ThreadCmd::Checkpoint {
                    turn_id,
                    before,
                    sha,
                    changes,
                });
            }
        });
    }

    fn on_checkpoint(
        &mut self,
        turn_id: TurnId,
        before: bool,
        sha: Option<String>,
        changes: Option<Vec<loft_protocol::DiffFileStat>>,
    ) {
        if before {
            let Some(turn) = self.turn.as_mut().filter(|t| t.id == turn_id) else {
                return;
            };
            if sha.is_some() {
                turn.checkpoint_before = sha;
                let turn = turn.clone();
                let _ = self.core.commit(vec![Event::TurnUpdated { turn }]);
            }
            let Some((text, attachments)) = self.pending_start.take() else {
                return;
            };
            // A note waits for the user's message, not `/compact`.
            let note = if self.after_compact.is_some() {
                None
            } else {
                self.pending_note.take()
            };
            self.start_prompt(text, attachments, note);
        } else if let Some(sha) = sha {
            let turn = self
                .core
                .with_store(|s| s.turns(&self.thread.id))
                .ok()
                .and_then(|turns| turns.into_iter().find(|t| t.id == turn_id));
            if let Some(mut turn) = turn {
                turn.checkpoint_after = Some(sha);
                turn.changes = changes;
                let _ = self.core.commit(vec![Event::TurnUpdated { turn }]);
            }
        }
    }

    /// Send `text` to the agent as the running turn's prompt (after `note`).
    fn start_prompt(
        &mut self,
        text: String,
        attachments: Vec<AttachmentRef>,
        note: Option<String>,
    ) {
        let handoff = self.pending_handoff_ctx.take();
        // The summary belongs to the fork, not its composer. Read the
        // saved item here so it survives a restart before the first send.
        // Keep including it after a failed first turn; once a turn has
        // completed the provider's session carries the context forward.
        // Skip when a cross-harness handoff already carries inherited context.
        let context = if handoff.is_none() && self.handoff_pending && !text.starts_with('/') {
            self.core.with_store(|s| {
                let turns = s.turns(&self.thread.id)?;
                let items = s.items(&self.thread.id)?;
                let delivered = items.iter().any(|i| {
                    matches!(&i.body, ItemBody::UserMessage { text, .. } if !text.starts_with('/'))
                        && turns.iter().any(|t| {
                            i.turn_id.as_ref() == Some(&t.id) && t.status == TurnStatus::Completed
                        })
                });
                Ok((!delivered)
                    .then(|| {
                        items.into_iter().find_map(|i| match i.body {
                            ItemBody::ContextSummary { text } => Some(text),
                            _ => None,
                        })
                    })
                    .flatten())
            })
        } else {
            Ok(None)
        };
        if !text.starts_with('/') && matches!(&context, Ok(None)) {
            self.handoff_pending = false;
        }
        let text = match note {
            Some(note) => format!("{note}\n\n{text}"),
            None => text,
        };
        let text = match context {
            Ok(Some(context)) => format!("{context}\n\n## Next message\n{text}"),
            Ok(None) => text,
            Err(err) => {
                let _ = self.finish_turn(TurnStatus::Failed, None, Some(err.message));
                return;
            }
        };
        let (text, images) = crate::agent_input(text, attachments);
        let sent = self.session.as_ref().is_some_and(|s| {
            // Keep the policy with the prompt, including through setup and
            // compaction. Steering a running Codex turn cannot change it.
            if self.thread.harness.as_str() == HarnessId::CODEX {
                let mode = self.turn.as_ref().and_then(|turn| turn.permission_mode).flatten();
                if s.commands.send(SessionCommand::SetPermissionMode(mode)).is_err() {
                    return false;
                }
                self.codex_mode = mode;
            }
            s.commands
                .send(SessionCommand::StartTurn(TurnInput {
                    text,
                    images,
                    handoff,
                }))
                .is_ok()
        });
        if !sent {
            let _ = self.finish_turn(
                TurnStatus::Failed,
                None,
                Some("The agent session closed before the turn started.".into()),
            );
        } else if self.after_compact.is_none() {
            let delivered = self.end_undelivered(ItemStatus::Completed);
            if let Err(err) = self.core.commit(delivered) {
                tracing::error!(thread = %self.thread.id, %err, "failed to record that the agent has the message");
            }
        }
    }

    /// The messages the agent did not have yet no longer wait: each is `status` from now on.
    fn end_undelivered(&mut self, status: ItemStatus) -> Vec<Event> {
        self.undelivered.drain(..).map(|item| Event::ItemUpserted { item: Item { status, ..item } }).collect()
    }

    /// Why a message now should compact the conversation first, if it
    /// should: on (`threads.compact_when_idle`), an agent that can, idle
    /// past the prompt cache, and a context worth shrinking.
    fn idle_compaction(&self, now: i64) -> Option<String> {
        let cfg = self.core.config().threads;
        if !cfg.compact_when_idle
            || self.thread.native_session_id.is_none()
            || !self
                .core
                .harness(&self.thread.harness)
                .is_some_and(|h| h.capabilities().compact)
        {
            return None;
        }
        let turns = self.core.with_store(|s| s.turns(&self.thread.id)).ok()?;
        let own_turns: Vec<&Turn> = turns
            .iter()
            .filter(|t| t.harness.as_ref().unwrap_or(&self.thread.harness) == &self.thread.harness)
            .collect();
        let idle_ms = now - own_turns.last()?.ended_at_ms?;
        if idle_ms < i64::from(cfg.compact_idle_minutes) * 60_000 {
            return None;
        }
        let tokens = own_turns.iter().rev().find_map(|t| t.context)?.tokens;
        if tokens < cfg.compact_min_tokens.max(1) {
            return None;
        }
        Some(format!(
            "Compacting first: idle for {}, {} tokens in context",
            idle_for(idle_ms),
            short_tokens(tokens)
        ))
    }

    /// The compaction before a held message ended: send the message.
    fn after_compaction(
        &mut self,
        status: TurnStatus,
        error: Option<String>,
        held: Held,
    ) -> CoreResult<()> {
        match status {
            TurnStatus::Completed => {}
            TurnStatus::Interrupted => self.say_compaction_stopped()?,
            TurnStatus::Running | TurnStatus::Failed => {
                let why = error.unwrap_or_else(|| "the agent didn't say why".into());
                let text = format!("Couldn't compact ({why}); sending the message as it is");
                self.say(loft_protocol::NoticeLevel::Warning, text)?;
            }
        }
        let note = self.pending_note.take();
        self.start_prompt(held.text, held.attachments, note);
        Ok(())
    }

    fn respond(
        &mut self,
        request_id: RequestId,
        decision: DecisionKind,
        answer: Option<loft_protocol::RequestReply>,
    ) -> CoreResult<Response> {
        if let Some(ix) = self.questions.iter().position(|q| q.id == request_id) {
            let question = self.questions.remove(ix);
            return self.close_question(question, decision, answer);
        }
        if self
            .setup_asked
            .as_ref()
            .is_some_and(|(id, _)| *id == request_id)
            && let Some((_, cmd)) = self.setup_asked.take()
        {
            return self.answer_setup(cmd, decision);
        }
        let native = self
            .requests
            .get(&request_id)
            .cloned()
            .ok_or_else(|| ErrorBody::new(ErrorCode::NotFound, "request is not open"))?;
        if let Some(decided) = self.agent_asked.remove(&native) {
            self.resolve_request(&native, Some(decision))?;
            let allowed = matches!(
                decision,
                DecisionKind::AllowOnce | DecisionKind::AllowSession
            );
            let _ = decided.send(allowed);
            return Ok(Response::Ok);
        }
        let session = self
            .session
            .as_ref()
            .ok_or_else(|| ErrorBody::new(ErrorCode::Conflict, "session is not running"))?;
        let plan = self
            .find_open_request(&native)?
            .is_some_and(|r| r.kind == RequestKind::Plan);
        session
            .commands
            .send(SessionCommand::Respond {
                native_request_id: native.clone(),
                decision,
                reply: answer.clone(),
            })
            .map_err(|_| internal("harness session closed"))?;
        self.resolve_request_with(&native, Some(decision), answer)?;
        // An approved plan ends planning: the thread leaves read-only mode
        // (edits asked about, or accepted with "approve & accept edits").
        if plan {
            let mode = match decision {
                DecisionKind::AllowSession => Some(PermissionMode::AcceptEdits),
                DecisionKind::AllowOnce => Some(PermissionMode::AskAll),
                _ => None,
            };
            let current = self.thread.permission_mode;
            let keep = matches!(
                current,
                Some(PermissionMode::Auto | PermissionMode::FullAccess)
            ) || (current == Some(PermissionMode::AcceptEdits)
                && mode == Some(PermissionMode::AskAll));
            if let Some(mode) = mode.filter(|_| !keep) {
                self.thread.permission_mode = Some(mode);
                self.save_thread()?;
            }
            // The agent leaves plan mode for the thread's mode (one it
            // entered planning from on its own, e.g. Full access, stays).
            if mode.is_some()
                && self.thread.harness.as_str() != HarnessId::CODEX
                && let Some(s) = &self.session
            {
                let _ = s.commands.send(SessionCommand::SetPermissionMode(
                    self.thread.permission_mode,
                ));
            }
        }
        Ok(Response::Ok)
    }

    /// For a native fork's first session: the parent's provider session.
    /// For a native fork's first session: the parent's session and the
    /// turn marker to fork through (`None` = all of it).
    fn native_fork_source(&self) -> (Option<String>, Option<String>) {
        let Some(parent) = self.thread.parent.as_ref() else {
            return (None, None);
        };
        if self.thread.native_session_id.is_some() || parent.kind != ForkKind::Native {
            return (None, None);
        }
        let session = self
            .core
            .with_store(|s| s.thread(&parent.thread_id))
            .ok()
            .flatten()
            .and_then(|p| native_session(&p, &self.thread.harness));
        let at = parent.turn_id.as_ref().and_then(|turn_id| {
            self.core
                .with_store(|s| s.turns(&parent.thread_id))
                .ok()?
                .into_iter()
                .find(|t| &t.id == turn_id)?
                .native_turn
        });
        (session, at)
    }

    fn ensure_session(&mut self) -> CoreResult<()> {
        if self.session.is_some() {
            return Ok(());
        }
        if matches!(self.thread.workspace, ThreadWorkspace::NewWorktree { .. }) {
            return Err(unprepared());
        }
        let harness = self.core.harness(&self.thread.harness).ok_or_else(|| {
            ErrorBody::new(
                ErrorCode::Harness,
                format!("harness `{}` is not available", self.thread.harness),
            )
        })?;
        let opts = self.core.opts();
        let base_env = self.core.env();
        let hcfg = crate::harness_config(&self.core.config(), &self.thread.harness);
        let new_session_id = (self.thread.native_session_id.is_none()
            && harness.capabilities().client_session_id)
            .then(|| uuid::Uuid::new_v4().to_string());
        let (fork_from, fork_at) = self.native_fork_source();
        let cfg = SessionConfig {
            thread_label: self.thread.id.to_string(),
            cwd: self.thread.cwd.clone().into(),
            model: self.thread.model.clone(),
            effort: self.thread.effort.clone(),
            permission_mode: self.thread.permission_mode,
            resume: self.thread.native_session_id.clone(),
            new_session_id: new_session_id.clone(),
            fork_from,
            fork_at,
            env: std::sync::Arc::new(crate::session_env(
                &base_env,
                &hcfg,
                opts.mcp_bridge.as_ref(),
                &self.thread.id,
            )),
            binary: (hcfg.path != "auto").then(|| hcfg.path.clone().into()),
            extra_args: hcfg.extra_args.clone(),
            suggest_next: self.core.config().threads.suggest_next,
            mcp_servers: opts
                .mcp_bridge
                .as_ref()
                .map(|b| {
                    vec![loft_harness::McpServer {
                        name: "agentloft".into(),
                        command: b.exe.to_string_lossy().into_owned(),
                        args: vec![
                            "mcp".into(),
                            "--thread".into(),
                            self.thread.id.to_string(),
                            "--home".into(),
                            b.home.to_string_lossy().into_owned(),
                        ],
                    }]
                })
                .unwrap_or_default()
                .into_iter()
                .chain(opts.mcp_servers_for(&self.thread.id))
                .collect(),
            // Our own tools (browser panel, thread reading) don't need prompts.
            allowed_tools: if opts.mcp_bridge.is_some() {
                vec!["mcp__agentloft".into()]
            } else {
                vec![]
            },
        };
        let session = harness
            .open_session(cfg)
            .map_err(|e| ErrorBody::new(ErrorCode::Harness, format!("{e:#}")))?;
        if let Some(pid) = session.pid {
            self.core
                .record_process(pid, self.thread.harness.as_str(), &self.thread.id);
            self.session_pid = Some(pid);
        }
        self.session = Some(session);
        self.codex_mode = self.thread.permission_mode;
        self.session_harness = Some(self.thread.harness.clone());
        if let Some(id) = new_session_id {
            // Persist the pre-assigned id right away so a crash can resume it.
            self.thread.native_session_id = Some(id);
            self.save_thread()?;
        }
        Ok(())
    }

    /// Decide in the same queue as workspace moves. A rejected delete must
    /// leave the live agent and any in-flight turn alone.
    async fn delete(&mut self) -> CoreResult<Response> {
        if matches!(self.thread.workspace, ThreadWorkspace::Worktree { .. }) {
            return Err(ErrorBody::new(
                ErrorCode::Conflict,
                "A thread is kept while its worktree is: its work is only there.",
            ));
        }
        self.flush_output()?;
        self.stop_session().await;
        self.core.erase_thread(&self.thread).await
    }

    /// Whether something of the thread runs: a turn, work its agent left going in the
    /// background, or a question somebody is to answer.
    fn is_at_work(&self) -> bool {
        self.turn.is_some()
            || self.pending_start.is_some()
            || !self.thread.background_tasks.is_empty()
            || !self.requests.is_empty()
            || self.handovers > 0
            || self.items.values().any(|id| self.core.live().contains_key(id))
    }

    /// Hold still while the thread is kept closed along with others, then end its agent.
    async fn close(&mut self, closing: Closing) {
        let _ = closing.record.send(self.thread.clone());
        let Ok(Closed { thread, done }) = closing.closed.await else {
            return;
        };
        let limit_changed = self.thread.limit != thread.limit;
        self.thread = thread;
        if limit_changed {
            self.core.limit_changed(&self.thread.id, self.thread.limit);
        }
        self.end_agent(closing.stop);
        let _ = done.send(());
    }

    /// The thread was closed: its agent ends, with all it started. What still runs is
    /// stopped when `stop`, else it is waited for. The conversation is kept, and the
    /// thread's next message resumes it.
    fn end_agent(&mut self, stop: bool) {
        if self.is_at_work() && !stop {
            self.ending = true;
            return;
        }
        if self.turn.is_some() || !self.requests.is_empty() {
            if let Some(session) = &self.session {
                let _ = session.commands.send(SessionCommand::Interrupt);
            }
            self.setup_asked = None;
            if let Err(err) = self.finish_turn(TurnStatus::Interrupted, None, None) {
                tracing::error!(%err, "failed to record the turn stopped with its thread");
            }
        }
        self.ending = false;
        self.restart_session = true;
    }

    async fn stop_session(&mut self) {
        self.flush_dirty();
        self.session_harness = None;
        if let Some(session) = self.session.take() {
            let _ = session.commands.send(SessionCommand::Shutdown);
            // Give the adapter a moment to close stdin and stop the child.
            let mut events = session.events;
            let _ = tokio::time::timeout(std::time::Duration::from_secs(8), async {
                while events.recv().await.is_some() {}
            })
            .await;
            self.background_work_gone();
        }
        if let Some(pid) = self.session_pid.take() {
            self.core.forget_process(pid);
        }
    }

    // -- harness events -----------------------------------------------------

    /// Keep the pictures a tool answered with (an image file it read, a
    /// screenshot) with the thread's attachments, so the chat can show what
    /// the agent saw; they go when the thread does.
    fn store_tool_images(&self, images: Vec<loft_harness::ToolImage>) -> Vec<AttachmentRef> {
        use base64::Engine as _;
        const MAX_COUNT: usize = 10;
        const MAX_BYTES: usize = 20 * 1024 * 1024;
        if images.is_empty() {
            return Vec::new();
        }
        let dir = self
            .core
            .opts()
            .attachments_dir
            .join(self.thread.id.as_str());
        if let Err(err) = std::fs::create_dir_all(&dir) {
            tracing::warn!(thread = %self.thread.id, %err, "can't keep a tool's pictures");
            return Vec::new();
        }
        let mut stored = Vec::new();
        for image in images.into_iter().take(MAX_COUNT) {
            // Base64 is 4 characters per 3 bytes: too big is known undecoded.
            if image.data.len() / 4 * 3 > MAX_BYTES {
                continue;
            }
            let Ok(bytes) = base64::engine::general_purpose::STANDARD.decode(image.data.trim())
            else {
                continue;
            };
            let ext = match image.mime.as_str() {
                "image/jpeg" => "jpg",
                "image/gif" => "gif",
                "image/webp" => "webp",
                _ => "png",
            };
            let path = dir.join(format!("tool-{}.{ext}", uuid::Uuid::now_v7()));
            if let Err(err) = std::fs::write(&path, bytes) {
                tracing::warn!(thread = %self.thread.id, %err, "can't keep a tool's picture");
                continue;
            }
            stored.push(AttachmentRef {
                name: format!("image.{ext}"),
                mime: image.mime,
                path: path.to_string_lossy().into_owned(),
            });
        }
        stored
    }

    /// Ask the agent which effort it runs the running turn with; one that doesn't say
    /// leaves the turn without.
    fn ask_effort(&self) {
        let (Some(session), Some(turn)) = (&self.session, &self.turn) else {
            return;
        };
        let (reply, answer) = tokio::sync::oneshot::channel();
        let _ = session.commands.send(SessionCommand::Query { kind: loft_protocol::AgentInfoKind::Session, reply });
        let (tx, turn_id) = (self.self_tx.clone(), turn.id.clone());
        tokio::spawn(async move {
            let Ok(Ok(info)) = answer.await else {
                return;
            };
            let effort = info.pointer("/session/effort").and_then(|effort| effort.as_str()).map(str::to_owned);
            if let Some(tx) = tx.upgrade() {
                let _ = tx.send(ThreadCmd::TurnEffort { turn_id, effort });
            }
        });
    }

    /// Keep `effort` as what the turn `id` ran with; it may have ended since it was asked.
    fn set_turn_effort(&mut self, id: &TurnId, effort: Option<String>) -> CoreResult<()> {
        let turn = match self.turn.as_mut().filter(|turn| turn.id == *id) {
            Some(turn) => {
                turn.effort = effort;
                Some(turn.clone())
            }
            None => {
                let turns = self.core.with_store(|s| s.turns(&self.thread.id))?;
                turns.into_iter().find(|turn| turn.id == *id).map(|turn| Turn { effort, ..turn })
            }
        };
        match turn {
            Some(turn) if turn.effort.is_some() => self.core.commit(vec![Event::TurnUpdated { turn }]).map(|_| ()),
            _ => Ok(()),
        }
    }

    async fn on_harness_event(&mut self, event: HarnessEvent) {
        // A harness may initiate a turn on its own, without a send command.
        if matches!(event, HarnessEvent::TurnStarted)
            && self.turn.is_none()
            && self.pending_start.is_none()
            && let Err(error) = self.hold_checkout().await
        {
            if let Some(session) = &self.session {
                let _ = session.commands.send(SessionCommand::Interrupt);
            }
            let _ = self.notice(error.message);
            return;
        }
        if let Err(err) = self.apply_harness_event(event) {
            if err.code == ErrorCode::Internal {
                self.report_write_failure(&err);
            }
            tracing::error!(thread = %self.thread.id, %err, "failed to apply harness event");
        }
    }

    fn apply_harness_event(&mut self, event: HarnessEvent) -> CoreResult<()> {
        match event {
            HarnessEvent::ContextUsed(context) => {
                if let Some(turn) = self.turn.as_mut()
                    && turn.context != Some(context)
                {
                    // Keep a window the agent told us before if it doesn't
                    // repeat it every step.
                    let window = context.window.or(turn.context.and_then(|c| c.window));
                    turn.context = Some(loft_protocol::ContextUse { window, ..context });
                    let turn = turn.clone();
                    self.core.commit(vec![Event::TurnUpdated { turn }])?;
                }
            }
            HarnessEvent::TurnMarker { native_turn } => {
                if let Some(turn) = self.turn.as_mut() {
                    turn.native_turn = Some(native_turn);
                }
            }
            HarnessEvent::SessionReady {
                native_session_id,
                model,
                slash_commands,
                models,
            } => {
                if !models.is_empty() {
                    self.core.set_models(&self.thread.harness, models);
                }
                let mut changed = false;
                if !slash_commands.is_empty() && self.thread.slash_commands != slash_commands {
                    self.thread.slash_commands = slash_commands;
                    changed = true;
                }
                if !native_session_id.is_empty()
                    && self.thread.native_session_id.as_deref() != Some(&native_session_id)
                {
                    self.thread.native_session_id = Some(native_session_id.clone());
                    if let Some(entry) = self
                        .thread
                        .harness_sessions
                        .get_mut(self.thread.harness.as_str())
                    {
                        entry.native_session_id = Some(native_session_id);
                    }
                    changed = true;
                }
                if model.is_some() {
                    self.session_model.clone_from(&model);
                }
                if self.thread.model.is_none() && model.is_some() {
                    self.thread.model = model;
                    changed = true;
                }
                if changed {
                    self.save_thread()?;
                }
            }
            HarnessEvent::BackgroundTasks(tasks) => {
                let waiting_on: Vec<String> = tasks.iter().filter(|task| task.wakes_agent).map(|task| task.title.clone()).collect();
                let background_tasks = self.background_tasks_of(tasks);
                if self.thread.waiting_on != waiting_on || self.thread.background_tasks != background_tasks {
                    self.thread.waiting_on = waiting_on;
                    self.thread.background_tasks = background_tasks;
                    // Not activity: keep `updated_at_ms` (sidebar order).
                    self.core.commit(vec![Event::ThreadUpdated {
                        thread: self.thread.clone(),
                    }])?;
                }
            }
            HarnessEvent::CommandsAvailable(commands) => {
                self.core
                    .set_commands(&self.thread.harness, &self.thread.cwd, commands.clone());
                if self.thread.command_info != commands {
                    self.thread.command_info = commands;
                    // Not activity: keep `updated_at_ms` (sidebar order).
                    self.core.commit(vec![Event::ThreadUpdated {
                        thread: self.thread.clone(),
                    }])?;
                }
            }
            // A turn the agent started itself (Codex working toward a goal):
            // track it like one we started, without a message from the user.
            HarnessEvent::TurnStarted if self.turn.is_none() && self.pending_start.is_none() => {
                self.flush_output()?;
                let now = now_ms();
                let ordinal = self
                    .core
                    .with_store(|s| s.next_turn_ordinal(&self.thread.id))?;
                let turn = Turn {
                    id: TurnId::new(),
                    thread_id: self.thread.id.clone(),
                    ordinal,
                    status: TurnStatus::Running,
                    started_at_ms: now,
                    ended_at_ms: None,
                    usage: None,
                    error: None,
                    checkpoint_before: None,
                    checkpoint_after: None,
                    native_turn: None,
                    changes: None,
                    context: None,
                    model: None,
                    effort: None,
                    permission_mode: Some(match self.thread.harness.as_str() {
                        HarnessId::CODEX => self.codex_mode,
                        _ => self.thread.permission_mode,
                    }),
                    harness: Some(self.thread.harness.clone()),
                    result: None,
                };
                let mut thread = self.thread.clone();
                thread.status = ThreadStatus::Running;
                thread.updated_at_ms = now;
                self.core.commit(vec![
                    Event::TurnStarted { turn: turn.clone() },
                    Event::ThreadUpdated { thread: thread.clone() },
                ])?;
                self.thread = thread;
                self.turn = Some(turn);
                self.turn_started = true;
                self.ask_effort();
            }
            HarnessEvent::TurnStarted => {
                self.turn_started = true;
                self.ask_effort();
            }
            HarnessEvent::HandoffDelivered { injected } => {
                if let Some((handoff_id, _)) = &self.active_handoff
                    && let Some(mut item) = self.load_item(handoff_id)?
                    && let ItemBody::Handoff { delivery, .. } = &mut item.body
                {
                    *delivery = Some(if injected {
                        HandoffDelivery::Injected
                    } else {
                        HandoffDelivery::Inline
                    });
                    item.updated_at_ms = now_ms();
                    self.core.commit(vec![Event::ItemUpserted { item }])?;
                }
            }
            HarnessEvent::ItemStarted {
                native_id,
                body,
                parent,
            } => {
                let mut item = self.new_item(self.turn_id(), body, ItemStatus::InProgress)?;
                item.parent_id = parent.and_then(|p| {
                    self.items
                        .get(&p)
                        .or_else(|| self.subagents.get(&p))
                        .cloned()
                });
                if matches!(&item.body, ItemBody::ToolCall { tool_kind, .. }
                    if *tool_kind == loft_protocol::ToolKind::Subagent)
                {
                    self.subagents.insert(native_id.clone(), item.id.clone());
                }
                self.items.insert(native_id, item.id.clone());
                self.core.live().insert(item.id.clone(), item.clone());
                self.core.commit(vec![Event::ItemUpserted { item }])?;
            }
            HarnessEvent::ItemDelta {
                native_id,
                channel,
                text,
            } => self.on_delta(&native_id, channel, text),
            HarnessEvent::ToolInput {
                native_id,
                mut input,
                partial,
            } => {
                let Some(item_id) = self.items.get(&native_id).cloned() else {
                    return Ok(());
                };
                let Some(mut item) = self.core.live().get(&item_id).cloned() else {
                    return Ok(());
                };
                let ItemBody::ToolCall {
                    tool,
                    title,
                    input: slot,
                    ..
                } = &mut item.body
                else {
                    return Ok(());
                };
                let view = loft_view::is_tool_call(tool, title);
                if partial && let Some(map) = input.as_object_mut() {
                    // Marks an input that isn't all there yet.
                    map.insert(loft_view::PARTIAL.into(), true.into());
                }
                let html = input["html"].as_str().unwrap_or_default().to_owned();
                *slot = input;
                item.updated_at_ms = now_ms();
                self.core.live().insert(item_id.clone(), item.clone());
                // What is half-written stays in memory; the log gets the
                // input once, whole.
                if !partial {
                    self.core.commit(vec![Event::ItemUpserted { item }])?;
                }
                if view {
                    self.core
                        .view_written(&self.thread.id, &item_id, html, !partial);
                }
            }
            HarnessEvent::ToolOutput { native_id, result } => {
                let Some(item_id) = self.items.get(&native_id).cloned() else {
                    return Ok(());
                };
                let Some(mut item) = self.core.live().get(&item_id).cloned() else {
                    return Ok(());
                };
                let stored = self.store_tool_images(result.images);
                if let ItemBody::ToolCall {
                    output,
                    is_error,
                    images,
                    ..
                } = &mut item.body
                {
                    *output = Some(result.output);
                    *is_error = result.is_error;
                    if !stored.is_empty() {
                        *images = stored;
                    }
                }
                item.updated_at_ms = now_ms();
                self.core.live().insert(item_id, item.clone());
                self.core.commit(vec![Event::ItemUpserted { item }])?;
            }
            HarnessEvent::ItemReopened { native_id } => {
                let Some(item_id) = self
                    .items
                    .get(&native_id)
                    .or_else(|| self.subagents.get(&native_id))
                    .cloned()
                else {
                    return Ok(());
                };
                let item = match self.core.live().get(&item_id).cloned() {
                    Some(item) => Some(item),
                    None => self.load_item(&item_id)?,
                };
                let Some(mut item) = item else {
                    return Ok(());
                };
                item.status = ItemStatus::InProgress;
                item.updated_at_ms = now_ms();
                self.items.insert(native_id, item_id.clone());
                self.core.live().insert(item_id, item.clone());
                self.core.commit(vec![Event::ItemUpserted { item }])?;
            }
            HarnessEvent::ItemCompleted {
                native_id,
                body,
                tool_result,
                status,
            } => {
                let item_id = match self.items.get(&native_id) {
                    Some(id) => id.clone(),
                    None => return Ok(()),
                };
                let mut item = match self.core.live().remove(&item_id) {
                    Some(item) => item,
                    None => match self.load_item(&item_id)? {
                        Some(item) => item,
                        None => return Ok(()),
                    },
                };
                self.dirty.remove(&item_id);
                // Pictures an earlier answer (`ToolOutput`) brought stay
                // unless this one has its own.
                let kept = match &item.body {
                    ItemBody::ToolCall { images, .. } => images.clone(),
                    _ => Vec::new(),
                };
                if let Some(body) = body {
                    item.body = body;
                }
                if let (
                    Some(result),
                    ItemBody::ToolCall {
                        output,
                        is_error,
                        images,
                        ..
                    },
                ) = (tool_result, &mut item.body)
                {
                    let stored = self.store_tool_images(result.images);
                    *output = Some(result.output);
                    *is_error = result.is_error;
                    *images = if stored.is_empty() { kept } else { stored };
                }
                item.status = status;
                item.updated_at_ms = now_ms();
                self.unsaved.push(Event::ItemUpserted { item });
                if self.unsaved.len() == 1 {
                    self.flush_output()?;
                }
            }
            HarnessEvent::RequestOpened {
                native_id,
                kind,
                title,
                detail,
                options,
                related_item,
            } => {
                let request = RuntimeRequest {
                    id: RequestId::new(),
                    thread_id: self.thread.id.clone(),
                    turn_id: self.turn_id(),
                    item_id: related_item.and_then(|n| self.items.get(&n).cloned()),
                    kind,
                    title,
                    detail,
                    options,
                    status: RequestStatus::Open,
                    decision: None,
                    opened_at_ms: now_ms(),
                    reply: None,
                };
                // The agent goes on without the answer, which is sent as a message.
                if request.is_async_question() {
                    self.questions.push(request.clone());
                } else {
                    self.requests.insert(request.id.clone(), native_id);
                }
                self.thread.status = ThreadStatus::WaitingApproval;
                self.thread.updated_at_ms = now_ms();
                self.core.commit(vec![
                    Event::RequestOpened { request },
                    Event::ThreadUpdated {
                        thread: self.thread.clone(),
                    },
                ])?;
            }
            HarnessEvent::RequestResolved { native_id } => {
                self.resolve_request(&native_id, None)?;
            }
            // The compaction ahead of a held message is done: on with it.
            HarnessEvent::TurnCompleted {
                status,
                usage,
                error,
            } => match self.after_compact.take() {
                Some(held) => self.after_compaction(status, error, held)?,
                None => self.finish_turn(status, usage, error)?,
            },
            HarnessEvent::LimitReached(hit) => self.limit_hit = Some(hit),
            HarnessEvent::PromptSuggestion(text) => {
                if let Some(text) = crate::suggestions::clean(&text) {
                    self.offer_suggestion(text);
                }
            }
            HarnessEvent::Notice { level, text } => {
                let item = self.new_item(
                    self.turn_id(),
                    ItemBody::Notice { level, text },
                    ItemStatus::Completed,
                )?;
                self.core.commit(vec![Event::ItemUpserted { item }])?;
            }
            HarnessEvent::Exited { code, stderr_tail } => {
                self.session = None;
                self.on_session_lost(code, stderr_tail);
            }
        }
        Ok(())
    }

    /// `tasks` for the thread's clients: one it had keeps when it started and the call that
    /// started it, which the agent's later reports may come without.
    fn background_tasks_of(&self, tasks: Vec<loft_harness::BackgroundTask>) -> Vec<BackgroundTask> {
        tasks
            .into_iter()
            .map(|task| {
                let known = self.thread.background_tasks.iter().find(|known| known.id == task.id);
                let started_by = || task.call.as_ref().and_then(|call| self.items.get(call).cloned());
                BackgroundTask {
                    started_at_ms: known.map(|known| known.started_at_ms).or(task.started_at_ms).unwrap_or_else(now_ms),
                    item_id: known.and_then(|known| known.item_id.clone()).or_else(started_by),
                    id: task.id,
                    title: task.title,
                    subagent: task.subagent,
                    stoppable: task.stoppable,
                }
            })
            .collect()
    }

    fn stop_background_task(&self, task_id: String) -> CoreResult<Response> {
        let Some(task) = self.thread.background_tasks.iter().find(|task| task.id == task_id) else {
            return Err(ErrorBody::new(ErrorCode::Conflict, "that background task isn't running"));
        };
        let Some(session) = self.session.as_ref().filter(|_| task.stoppable) else {
            return Err(ErrorBody::new(ErrorCode::Unsupported, "this agent can't stop one of its background tasks"));
        };
        let _ = session.commands.send(SessionCommand::StopBackgroundTask(task_id));
        Ok(Response::Ok)
    }

    fn on_delta(&mut self, native_id: &str, channel: DeltaChannel, text: String) {
        let Some(item_id) = self.items.get(native_id).cloned() else {
            return;
        };
        let offset = {
            let mut live = self.core.live();
            let Some(item) = live.get_mut(&item_id) else {
                return;
            };
            let Some(buf) = item.body.stream_text_mut(channel) else {
                return;
            };
            let offset = buf.len();
            buf.push_str(&text);
            item.updated_at_ms = now_ms();
            offset
        };
        self.dirty.insert(item_id.clone());
        self.core.publish_delta(Delta {
            thread_id: self.thread.id.clone(),
            item_id,
            channel,
            offset,
            text,
        });
    }

    fn on_session_lost(&mut self, code: Option<i32>, stderr_tail: String) {
        self.session = None;
        self.session_harness = None;
        self.background_work_gone();
        if let Some(pid) = self.session_pid.take() {
            self.core.forget_process(pid);
        }
        if self.turn.is_some() {
            let mut msg = match code {
                Some(c) => format!("The agent process exited unexpectedly (code {c})."),
                None => "The agent process exited unexpectedly.".to_owned(),
            };
            let tail = stderr_tail.trim();
            if !tail.is_empty() {
                msg.push_str("\n\n");
                msg.push_str(tail);
            }
            if let Err(err) = self.finish_turn(TurnStatus::Failed, None, Some(msg)) {
                tracing::error!(%err, "failed to record session loss");
            }
        }
    }

    /// The session is gone and its background work with it: nothing is
    /// waited on any more, and subagents it left working (and their steps)
    /// are closed, since nothing more will come from them.
    fn background_work_gone(&mut self) {
        let mut events = Vec::new();
        if self.turn.is_none() {
            let subagents: HashSet<&ItemId> = self.subagents.values().collect();
            for item_id in self.items.values() {
                if let Some(mut item) = self.core.live().remove(item_id) {
                    item.status = if subagents.contains(item_id) {
                        // Shown as stopped, not as done.
                        ItemStatus::Declined
                    } else {
                        ItemStatus::Failed
                    };
                    item.updated_at_ms = now_ms();
                    events.push(Event::ItemUpserted { item });
                }
            }
            self.items.clear();
            self.dirty.clear();
        }
        self.subagents.clear();
        if !self.thread.background_tasks.is_empty() {
            self.thread.clear_background();
            events.push(Event::ThreadUpdated {
                thread: self.thread.clone(),
            });
        }
        if !events.is_empty()
            && let Err(err) = self.core.commit(events)
        {
            tracing::error!(%err, "failed to close what the session left open");
        }
    }

    fn finish_turn(
        &mut self,
        status: TurnStatus,
        usage: Option<loft_protocol::Usage>,
        error: Option<String>,
    ) -> CoreResult<()> {
        let mut events = Vec::new();
        // A subagent launched in the background works on after the turn,
        // whichever way that ended: it stays open until the agent says it
        // finished. It is the one call that is still open with its result
        // (a receipt, `HarnessEvent::ToolOutput`) already in. Its steps
        // carry on too: keep them (and their ids) unless the turn was
        // stopped or failed.
        let keep: HashMap<String, ItemId> = {
            let live = self.core.live();
            // A command left running (Codex's stays one item until it ends)
            // goes on however the turn ended.
            let left_running: HashSet<&ItemId> = self.thread.background_tasks.iter().filter(|task| !task.subagent).filter_map(|task| task.item_id.as_ref()).collect();
            self.items
                .iter()
                .filter(|(native, id)| {
                    live.get(*id).is_some_and(|i| {
                        let launched = self.subagents.contains_key(*native)
                            && matches!(
                                &i.body,
                                ItemBody::ToolCall {
                                    output: Some(_),
                                    ..
                                }
                            );
                        // Non-subagent background tools (e.g. Antigravity's
                        // backgrounded `run_command` / `schedule`) stay open
                        // after the turn until the agent reports them done.
                        let background_tool = status == TurnStatus::Completed
                            && !self.thread.waiting_on.is_empty()
                            && i.status == ItemStatus::InProgress
                            && matches!(&i.body, ItemBody::ToolCall { .. });
                        launched
                            || background_tool
                            || left_running.contains(*id)
                            || (i.parent_id.is_some() && status == TurnStatus::Completed)
                    })
                })
                .map(|(n, id)| (n.clone(), id.clone()))
                .collect()
        };
        // Close anything else still streaming.
        for item_id in self.items.values() {
            if keep.values().any(|k| k == item_id) {
                continue;
            }
            if let Some(mut item) = self.core.live().remove(item_id) {
                item.status = if status == TurnStatus::Failed {
                    ItemStatus::Failed
                } else {
                    ItemStatus::Completed
                };
                events.push(Event::ItemUpserted { item });
            }
        }
        self.dirty.retain(|id| keep.values().any(|k| k == id));
        self.items = keep;
        // Expire approvals that were never answered.
        let open: Vec<String> = self.requests.drain().map(|(_, n)| n).collect();
        // Whoever waits on the agent's own asks hears no.
        self.agent_asked.clear();
        for native in open {
            if let Some(mut request) = self.find_open_request(&native)? {
                request.status = RequestStatus::Expired;
                events.push(Event::RequestUpdated { request });
            }
        }
        if let Some(error) = error.clone().filter(|_| status == TurnStatus::Failed) {
            let item = self.new_item(
                self.turn_id(),
                ItemBody::Error { text: error },
                ItemStatus::Completed,
            )?;
            events.push(Event::ItemUpserted { item });
        }
        self.pending_start = None;
        self.after_compact = None;
        events.extend(self.end_undelivered(ItemStatus::Failed));
        self.pending_handoff_ctx = None;
        let was_turn_started = std::mem::take(&mut self.turn_started);
        let deferred_handoff = std::mem::take(&mut self.turn_deferred_handoff);
        let handoff_succeeded = status == TurnStatus::Completed
            || (status == TurnStatus::Interrupted && was_turn_started);
        if let Some((handoff_id, had_prior_session)) = self.active_handoff.take()
            && let Some(mut item) = self.load_item(&handoff_id)?
            && let ItemBody::Handoff { delivery, .. } = &mut item.body
        {
            if handoff_succeeded {
                item.status = ItemStatus::Completed;
                if delivery.is_none() {
                    *delivery = Some(HandoffDelivery::Inline);
                }
            } else {
                item.status = ItemStatus::Failed;
                // If a brand-new target session failed before the prompt
                // started, discard its native id so retry starts fresh.
                if !had_prior_session && !was_turn_started {
                    self.thread.native_session_id = None;
                    self.restart_session = true;
                }
            }
            item.updated_at_ms = now_ms();
            events.push(Event::ItemUpserted { item });
        }
        events.extend(self.questions_after_turn(status)?);
        if let Some(mut turn) = self.turn.take() {
            turn.status = status;
            turn.usage = usage;
            turn.error = error;
            turn.model = self
                .session_model
                .clone()
                .or_else(|| self.thread.model.clone());
            if turn.harness.is_none() {
                turn.harness = Some(self.thread.harness.clone());
            }
            turn.ended_at_ms = Some(now_ms());
            if handoff_succeeded {
                let entry = self
                    .thread
                    .harness_sessions
                    .entry(self.thread.harness.as_str().to_owned())
                    .or_default();
                if self.thread.native_session_id.is_some() {
                    entry.native_session_id = self.thread.native_session_id.clone();
                }
                if !deferred_handoff {
                    entry.last_seen_ordinal = entry.last_seen_ordinal.max(turn.ordinal);
                }
                entry.model = turn.model.clone();
                entry.effort = self.thread.effort.clone();
            }
            events.push(Event::TurnUpdated { turn });
        }
        self.thread.status = if self.waits_for_user() {
            ThreadStatus::WaitingApproval
        } else {
            ThreadStatus::Idle
        };
        self.thread.updated_at_ms = now_ms();
        // Stopped by the usage limit: say so on the thread, and carry on at
        // the reset if that is wanted (the setting, or a turn that was
        // itself such a carrying-on and met the next limit).
        let resumed = std::mem::take(&mut self.resumed);
        let limit = self
            .limit_hit
            .take()
            .filter(|_| status == TurnStatus::Failed)
            .map(|hit| LimitStop {
                resets_at_ms: hit.resets_at_ms,
                resume: hit.resets_at_ms.is_some_and(|at| at > now_ms())
                    && (resumed || self.core.config().threads.resume_at_reset),
            });
        if limit != self.thread.limit {
            self.thread.limit = limit;
            self.core.limit_changed(&self.thread.id, limit);
        }
        events.push(Event::ThreadUpdated {
            thread: self.thread.clone(),
        });
        self.unsaved.extend(events);
        self.flush_output()
    }

    fn report_write_failure(&mut self, error: &ErrorBody) {
        if !self.write_failed {
            self.write_failed = true;
            let _ = self.core.bus.send(crate::BusMsg::WriteFailed {
                thread_id: self.thread.id.clone(),
                error: error.clone(),
            });
        }
    }

    fn flush_output(&mut self) -> CoreResult<()> {
        if self.unsaved.is_empty() {
            return Ok(());
        }
        // Settings and drafts may have changed while waiting for space.
        if self.write_failed {
            for event in &mut self.unsaved {
                if let Event::ThreadUpdated { thread } = event {
                    thread.clone_from(&self.thread);
                }
            }
        }
        if let Err(error) = self.core.commit(self.unsaved.clone()) {
            self.report_write_failure(&error);
            return Err(error);
        }
        self.write_failed = false;
        let finished = self.unsaved.drain(..).find_map(|event| match event {
            Event::TurnUpdated { turn } => Some(turn),
            _ => None,
        });
        let Some(turn) = finished else { return Ok(()) };
        crate::pull_requests::turn_ended(&self.core, &self.thread);
        crate::cleanup::turn_ended(&self.core, &self.thread);
        if turn.checkpoint_before.is_some() {
            self.capture_checkpoint(&turn, false);
        }
        // The run loop sends it, after a session restart that was waiting
        // for the thread to be idle.
        self.send_next = turn.status == TurnStatus::Completed && !self.queue.is_empty();
        if turn.status == TurnStatus::Completed && self.queue.is_empty() && self.questions.is_empty() {
            self.want_suggestion(turn.id);
        }
        Ok(())
    }

    /// Offer `text` as the next message, if nothing has been sent since,
    /// suggestions are wanted and none is offered yet (the first one stays:
    /// text shouldn't change under the user's eyes).
    fn offer_suggestion(&mut self, text: String) {
        let text = text.trim();
        if text.is_empty()
            || self.turn.is_some()
            || self.pending_start.is_some()
            || !self.queue.is_empty()
            || !self.core.config().threads.suggest_next
            || self.thread.suggestion.is_some()
        {
            return;
        }
        self.thread.suggestion = Some(text.to_owned());
        // Not activity: keep `updated_at_ms` (sidebar order).
        if let Err(err) = self.core.commit(vec![Event::ThreadUpdated {
            thread: self.thread.clone(),
        }]) {
            tracing::warn!(?err, "save suggestion");
        }
    }

    /// Turn `turn_id` ended: have a next message offered, by the agent itself
    /// if it does that, else by asking it.
    fn want_suggestion(&mut self, turn_id: TurnId) {
        if !crate::suggestions::native(&self.thread.harness) {
            return self.ask_for_suggestion(turn_id);
        }
        self.suggest_after = Some(turn_id.clone());
        let (core, thread_id) = (self.core.clone(), self.thread.id.clone());
        tokio::spawn(async move {
            tokio::time::sleep(crate::suggestions::NATIVE_WAIT).await;
            if let Ok(handle) = core.thread_handle(&thread_id) {
                let _ = handle.send(ThreadCmd::AskSuggestion { turn_id });
            }
        });
    }

    /// Ask the thread's agent once, in the background, for the user's
    /// likely next message after `turn_id` (the way titles are written).
    fn ask_for_suggestion(&mut self, turn_id: TurnId) {
        if !self.core.config().threads.suggest_next
            || !crate::suggestions::can_ask(&self.thread.harness)
        {
            return;
        }
        let exchange = self.core.with_store(|s| {
            let thread = &self.thread.id;
            let reply = s.find_item_newest_first(thread, |i| match i.body {
                ItemBody::AssistantMessage { text }
                    if i.parent_id.is_none() && i.turn_id.as_ref() == Some(&turn_id) =>
                {
                    (!text.trim().is_empty()).then_some(text)
                }
                _ => None,
            })?;
            let prompt = s.find_item_newest_first(thread, |i| match i.body {
                ItemBody::UserMessage { text, .. } if i.turn_id.as_ref() == Some(&turn_id) => {
                    Some(text)
                }
                _ => None,
            })?;
            Ok((prompt, reply))
        });
        let Ok((prompt, Some(reply))) = exchange else {
            tracing::debug!(thread = %self.thread.id, "no reply to suggest a next message after");
            return;
        };
        let prompt = crate::suggestions::prompt(prompt.as_deref().unwrap_or(""), &reply);
        self.suggest_after = Some(turn_id.clone());
        let (core, thread_id) = (self.core.clone(), self.thread.id.clone());
        let harness = self.thread.harness.clone();
        let model = crate::suggestions::model(&harness, self.thread.model.as_deref());
        tokio::spawn(async move {
            let system = Some(crate::suggestions::SYSTEM);
            let text = match core
                .ask_once_as(system, prompt, harness.clone(), model)
                .await
            {
                Ok(Response::Text { text }) => {
                    tracing::debug!(%thread_id, answer = %text, "suggestion asked");
                    crate::suggestions::clean(&text)
                }
                Ok(_) => None,
                Err(err) => {
                    tracing::warn!(harness = %harness.as_str(), err = %err.message, "suggestion failed");
                    None
                }
            };
            if let Some(text) = text
                && let Ok(handle) = core.thread_handle(&thread_id)
            {
                let _ = handle.send(ThreadCmd::Suggested { turn_id, text });
            }
        });
    }

    // -- helpers ------------------------------------------------------------

    fn turn_id(&self) -> Option<TurnId> {
        self.turn.as_ref().map(|t| t.id.clone())
    }

    /// The item that holds a `show_ui` call (see [`ThreadCmd::ShowView`]).
    fn show_view(
        &mut self,
        title: Option<String>,
        html: String,
        make: bool,
    ) -> CoreResult<Response> {
        // The call as the harness reported it: still open, same page.
        let reported = self
            .core
            .live()
            .values()
            .filter(|i| i.thread_id == self.thread.id)
            .find(|i| {
                matches!(&i.body, ItemBody::ToolCall { tool, title, input, .. }
                    if loft_view::is_tool_call(tool, title)
                        && input["html"].as_str() == Some(html.as_str()))
            })
            .map(|i| i.id.clone());
        let item_id = match reported {
            Some(id) => Some(id),
            None if make => {
                let tool = format!("mcp__agentloft__{}", loft_view::TOOL);
                let item = self.new_item(
                    self.turn_id(),
                    ItemBody::ToolCall {
                        title: tool.clone(),
                        tool,
                        tool_kind: loft_protocol::ToolKind::Mcp,
                        input: serde_json::json!({ "title": title, "html": html }),
                        output: Some("Shown in the chat.".into()),
                        is_error: false,
                        images: Vec::new(),
                    },
                    ItemStatus::Completed,
                )?;
                let id = item.id.clone();
                self.core.commit(vec![Event::ItemUpserted { item }])?;
                Some(id)
            }
            None => None,
        };
        Ok(Response::Json {
            value: serde_json::json!({ "item_id": item_id.map(|id| id.0) }),
        })
    }

    fn next_item_ordinal(&self) -> CoreResult<u64> {
        let ordinal = self
            .core
            .with_store(|s| s.next_item_ordinal(&self.thread.id))?;
        // Live (uncommitted-ordinal) items must also be counted.
        let live_max = self
            .core
            .live()
            .values()
            .filter(|i| i.thread_id == self.thread.id)
            .map(|i| i.ordinal + 1)
            .max()
            .unwrap_or(0);
        let unsaved_max = self.unsaved.iter().filter_map(|event| match event {
            Event::ItemUpserted { item } => Some(item.ordinal + 1),
            _ => None,
        }).max().unwrap_or(0);
        Ok(ordinal.max(live_max).max(unsaved_max))
    }

    fn new_item(
        &self,
        turn_id: Option<TurnId>,
        body: ItemBody,
        status: ItemStatus,
    ) -> CoreResult<Item> {
        Ok(Item {
            id: ItemId::new(),
            thread_id: self.thread.id.clone(),
            turn_id,
            ordinal: self.next_item_ordinal()?,
            status,
            body,
            updated_at_ms: now_ms(),
            parent_id: None,
            started_at_ms: Some(now_ms()),
        })
    }

    fn load_item(&self, id: &ItemId) -> CoreResult<Option<Item>> {
        self.core.with_store(|s| s.item(&self.thread.id, id))
    }

    fn find_open_request(&self, native: &str) -> CoreResult<Option<RuntimeRequest>> {
        // Map native → app id through our table first.
        let app_id = self
            .requests
            .iter()
            .find(|(_, n)| n.as_str() == native)
            .map(|(id, _)| id.clone());
        let requests = self.core.with_store(|s| s.requests(&self.thread.id))?;
        Ok(requests.into_iter().find(|r| {
            r.status == RequestStatus::Open && !r.is_async_question() && app_id.as_ref().is_none_or(|id| &r.id == id)
        }))
    }

    /// Whether the thread waits for the user: an approval, a question or a browser tab
    /// handed to them.
    fn waits_for_user(&self) -> bool {
        !self.requests.is_empty() || !self.questions.is_empty() || self.handovers > 0
    }

    /// The thread waits no more once nothing is open: back to working or to rest.
    /// Whether that changed it.
    fn stop_waiting(&mut self) -> bool {
        if self.thread.status != ThreadStatus::WaitingApproval || self.waits_for_user() {
            return false;
        }
        self.thread.status = if self.turn.is_some() {
            ThreadStatus::Running
        } else {
            ThreadStatus::Idle
        };
        self.thread.updated_at_ms = now_ms();
        true
    }

    /// What closes the open [`Self::questions`] when the user sends a message instead.
    fn moot_questions(&self) -> impl Iterator<Item = Event> + '_ {
        self.questions.iter().cloned().map(expired)
    }

    /// A turn ended with `status`: a question outlives it when it completed and the agent
    /// said nothing after asking. Returns what closes the others.
    fn questions_after_turn(&mut self, status: TurnStatus) -> CoreResult<Vec<Event>> {
        if self.questions.is_empty() {
            return Ok(Vec::new());
        }
        let last_said = self.core.with_store(|s| {
            s.find_item_newest_first(&self.thread.id, |item| match item.body {
                ItemBody::AssistantMessage { text }
                    if item.parent_id.is_none() && !text.trim().is_empty() => Some(item.ordinal),
                _ => None,
            })
        })?;
        let mut open = Vec::new();
        let mut events = Vec::new();
        for question in std::mem::take(&mut self.questions) {
            let asked = match &question.item_id {
                Some(id) => self.load_item(id)?.map(|item| item.ordinal),
                None => None,
            };
            if status == TurnStatus::Completed && asked >= last_said {
                open.push(question);
            } else {
                events.push(expired(question));
            }
        }
        self.questions = open;
        Ok(events)
    }

    /// `cmd`, or the message it comes to when it answers a question the agent didn't
    /// stop for: that may start a turn, which needs what a message needs.
    fn as_answer(&self, cmd: ThreadCmd) -> ThreadCmd {
        match cmd {
            ThreadCmd::Respond {
                request_id,
                decision: decision @ (DecisionKind::AllowOnce | DecisionKind::AllowSession),
                answer: Some(answer),
                reply,
            } if self.questions.iter().any(|q| q.id == request_id) => ThreadCmd::AnswerQuestion {
                request_id,
                decision,
                answer,
                reply,
            },
            cmd => cmd,
        }
    }

    /// Send the agent the user's answer to a question it didn't stop for: into the
    /// running turn, else as the next one. Not sent, the question stays open.
    fn answer_question(
        &mut self,
        request_id: &RequestId,
        decision: DecisionKind,
        answer: loft_protocol::RequestReply,
    ) -> CoreResult<Response> {
        let Some(ix) = self.questions.iter().position(|q| &q.id == request_id) else {
            return Err(ErrorBody::new(ErrorCode::NotFound, "request is not open"));
        };
        let question = self.questions.remove(ix);
        let text = answer.format_answers(&question.questions());
        if !text.is_empty()
            && let Err(err) = self.steer(Written::now(text, Vec::new(), None))
        {
            self.questions.insert(ix, question);
            return Err(err);
        }
        self.close_question(question, decision, Some(answer))
    }

    /// Save what the user decided about `question`, no longer in [`Self::questions`].
    fn close_question(
        &mut self,
        mut question: RuntimeRequest,
        decision: DecisionKind,
        answer: Option<loft_protocol::RequestReply>,
    ) -> CoreResult<Response> {
        question.status = RequestStatus::Resolved;
        question.decision = Some(decision);
        question.reply = answer.map(|answer| masked_reply(&question.questions(), answer));
        let mut events = vec![Event::RequestUpdated { request: question }];
        if self.stop_waiting() {
            events.push(Event::ThreadUpdated {
                thread: self.thread.clone(),
            });
        }
        self.core.commit(events)?;
        Ok(Response::Ok)
    }

    fn resolve_request(&mut self, native: &str, decision: Option<DecisionKind>) -> CoreResult<()> {
        self.resolve_request_with(native, decision, None)
    }

    fn resolve_request_with(
        &mut self,
        native: &str,
        decision: Option<DecisionKind>,
        reply: Option<loft_protocol::RequestReply>,
    ) -> CoreResult<()> {
        let Some(mut request) = self.find_open_request(native)? else {
            return Ok(());
        };
        self.requests.retain(|_, n| n != native);
        request.status = RequestStatus::Resolved;
        if decision.is_some() {
            request.decision = decision;
        }
        if let Some(reply) = reply {
            // The agent was sent the answer itself; what is kept (and shown
            // to every window) hides what was typed as a secret.
            request.reply = Some(masked_reply(&request.questions(), reply));
        }
        let mut events = vec![Event::RequestUpdated { request }];
        // A browser tab handed to the person still waits for them.
        if self.stop_waiting() {
            events.push(Event::ThreadUpdated {
                thread: self.thread.clone(),
            });
        }
        self.core.commit(events)?;
        Ok(())
    }

    /// The agent handed the person a browser tab (`Some`), or the person
    /// finished with one (`None`, also when it was given up): the thread
    /// waits for them meanwhile, with the Dock badge and a notification as
    /// for an approval (ADR-0017 §9).
    fn on_handover(&mut self, reason: Option<String>) {
        match reason {
            Some(reason) => {
                self.handovers += 1;
                self.thread.handover = Some(reason);
                self.thread.status = ThreadStatus::WaitingApproval;
            }
            None => {
                self.handovers = self.handovers.saturating_sub(1);
                if self.handovers > 0 {
                    return;
                }
                self.thread.handover = None;
                self.stop_waiting();
            }
        }
        self.thread.updated_at_ms = now_ms();
        if let Err(err) = self.core.commit(vec![Event::ThreadUpdated {
            thread: self.thread.clone(),
        }]) {
            tracing::warn!(?err, "save a thread's handover");
        }
    }

    fn flush_dirty(&mut self) {
        if self.dirty.is_empty() {
            return;
        }
        let items: Vec<Item> = {
            let live = self.core.live();
            self.dirty
                .drain()
                .filter_map(|id| live.get(&id).cloned())
                .collect()
        };
        if let Err(error) = self.core.with_store(|s| {
            for item in &items {
                s.snapshot_item(item)?;
            }
            Ok(())
        }) {
            self.dirty.extend(items.into_iter().map(|item| item.id));
            self.report_write_failure(&error);
        }
    }

    fn save_thread(&mut self) -> CoreResult<()> {
        self.thread.updated_at_ms = now_ms();
        self.core.commit(vec![Event::ThreadUpdated {
            thread: self.thread.clone(),
        }])?;
        Ok(())
    }
}

impl ThreadActor {
    /// Keep that `parent`'s agent started this thread, which has not started working yet.
    fn set_parent(&mut self, parent: ThreadId) -> CoreResult<Response> {
        if self.thread.parent.is_some() || self.thread.is_started() {
            return Err(ErrorBody::new(
                ErrorCode::Conflict,
                "only a new thread can be given the thread that started it",
            ));
        }
        let mut thread = self.thread.clone();
        thread.parent = Some(ThreadParent {
            thread_id: parent,
            turn_id: None,
            kind: ForkKind::Spawned,
            detached: false,
            aside: false,
        });
        self.commit_thread(thread)?;
        Ok(Response::Ok)
    }

    /// Keep `result` with the running turn, whose task it is about.
    fn report_result(&mut self, result: TaskResult) -> CoreResult<Response> {
        let Some(turn) = self.turn.as_mut() else {
            return Err(ErrorBody::new(
                ErrorCode::Conflict,
                "no turn is running in this thread to report the result of",
            ));
        };
        let mut reported = turn.clone();
        reported.result = Some(result);
        self.core.commit(vec![Event::TurnUpdated {
            turn: reported.clone(),
        }])?;
        *turn = reported;
        Ok(Response::Ok)
    }

    /// Get the thread's workspace ready for `cmd` when it may start the agent: make the
    /// worktree a new worktree thread works in, or check the folder it works in. Asking
    /// the agent about itself never makes a worktree, and a message sent as of where the
    /// thread worked before it moved is refused.
    async fn workspace_for(&mut self, cmd: &ThreadCmd) -> CoreResult<()> {
        match cmd {
            ThreadCmd::SendMessage {
                revision: Some(revision),
                ..
            } if *revision != self.thread.workspace_revision => Err(moved()),
            ThreadCmd::SendMessage { .. }
            | ThreadCmd::SendQueued { .. }
            | ThreadCmd::Steer { .. }
            | ThreadCmd::AnswerQuestion { .. }
            | ThreadCmd::Enqueue { .. }
            | ThreadCmd::LimitReset => {
                if self.turn.is_none() && self.pending_start.is_none() {
                    self.hold_checkout().await
                } else {
                    self.ready_workspace().await
                }
            }
            ThreadCmd::AgentInfo { .. } => match self.thread.workspace {
                ThreadWorkspace::NewWorktree { .. } => Err(unprepared()),
                _ => self.ready_workspace().await,
            },
            _ => Ok(()),
        }
    }

    /// Hold the checkout the thread works in for the turn it starts, refused while its
    /// branch is being switched, and tell its agent when that branch changed since its
    /// last turn: another thread, the IDE or Git switched it, maybe while the host was
    /// not running. A folder outside Git is held by nothing.
    async fn hold_checkout(&mut self) -> CoreResult<()> {
        let draft = matches!(self.thread.workspace, ThreadWorkspace::NewWorktree { .. });
        if draft {
            self.ready_workspace().await?;
        }
        let dir = PathBuf::from(&self.thread.cwd);
        let held = tokio::task::spawn_blocking(move || {
            let Some(root) = worktrees::checkout_root(&dir) else {
                return Ok::<_, ErrorBody>(None);
            };
            let pass = crate::checkout_gates::enter_turn(root.clone())?;
            let branch = worktrees::checked_out(&root).ok();
            Ok(Some((pass, branch)))
        })
        .await
        .map_err(internal)??;
        if !draft {
            self.ready_workspace().await?;
        }
        let Some((pass, branch)) = held else {
            if self.thread.checkout_origin.is_some() {
                return Err(moved());
            }
            return Ok(());
        };
        self.checkout_pass = Some(pass);
        if branch == self.thread.seen_branch {
            return Ok(());
        }
        let before = std::mem::replace(&mut self.thread.seen_branch, branch.clone());
        self.save_thread()?;
        match before {
            Some(before) if self.thread.is_started() => {
                self.tell_branch_changed(&before, branch.as_deref())
            }
            _ => Ok(()),
        }
    }

    /// Say in the conversation that the branch of the thread's checkout changed from
    /// `before` to `now` since its last turn, by another hand than the thread's, and tell
    /// its agent with its next message.
    fn tell_branch_changed(&mut self, before: &str, now: Option<&str>) -> CoreResult<()> {
        let now = now.unwrap_or("no branch");
        self.note_for_agent(format!(
            "[code-code: since your last turn the checkout this thread works in was switched from the branch {before} to {now}, by another thread, the IDE or Git. Files may differ from what you saw; read them again before relying on earlier reads.]"
        ));
        self.notice(format!(
            "The checkout was switched from {before} to {now} since the last turn."
        ))
    }

    /// Make the worktree a new worktree thread works in, or check, before each turn,
    /// where a thread made with its project's commit pinned works: its worktree (its own,
    /// or one made before it was) or its project's checkout, holding its project. The
    /// thread's folder and workspace are saved together once a worktree is ready. Other
    /// threads are always ready.
    async fn ready_workspace(&mut self) -> CoreResult<()> {
        let ready = match &self.thread.workspace {
            ThreadWorkspace::NewWorktree { .. } => Ready::Make,
            ThreadWorkspace::Worktree { path, .. } => Ready::Worktree(PathBuf::from(path)),
            ThreadWorkspace::Local if self.thread.checkout_origin.is_some() => {
                Ready::Local(PathBuf::from(&self.thread.cwd))
            }
            _ => return Ok(()),
        };
        let origin = self.thread.checkout_origin.clone().ok_or_else(|| {
            ErrorBody::new(
                ErrorCode::Conflict,
                "This thread doesn't know where its worktree starts; open the original project instead.",
            )
        })?;
        let root = self.core.opts().worktrees_dir.clone();
        let checked = tokio::task::spawn_blocking(move || match ready {
            Ready::Make => worktrees::prepare(&root, &origin).map(Some),
            Ready::Worktree(path) if path == worktrees::worktree_path(&root, &origin) => {
                worktrees::reopen(&root, &origin).map(Some)
            }
            Ready::Worktree(path) => worktrees::existing(&root, &origin, &path).map(Some),
            Ready::Local(dir) => worktrees::check_project(&dir, &origin).map(|_| None),
        })
        .await
        .map_err(internal)?
        .map_err(refused)?;
        let Some(checkout) = checked else {
            return Ok(());
        };
        let mut candidate = self.thread.clone();
        if let Some(origin) = candidate.checkout_origin.as_ref()
            && checkout.path == worktrees::worktree_path(&self.core.opts().worktrees_dir, origin)
        {
            candidate.private_created = true;
        }
        work_in(&mut candidate, checkout);
        if candidate.cwd == self.thread.cwd && candidate.workspace == self.thread.workspace {
            return Ok(());
        }
        self.commit_thread(candidate)
    }

    /// Have the unstarted thread, made with its project's commit pinned, work where
    /// `work_in` says, as of the revision `expected` of where it works (`None`: as it is
    /// now): in a worktree of its own, made now (on the branch asked for) unless it was
    /// made before, checked then; in the worktree of the repository made before at a
    /// path, checked; or in its project's checkout, any worktree it had kept as it is.
    /// Where its own worktree starts stays pinned. Everything is checked before anything
    /// of the thread changes: refused, it stays where it was, at the revision it was.
    async fn choose_workspace(
        &mut self,
        expected: Option<u64>,
        work_in: WorkIn,
    ) -> CoreResult<Response> {
        if expected.is_some_and(|expected| expected != self.thread.workspace_revision) {
            return Err(moved());
        }
        let started = self.thread.started_at_ms.is_some()
            || self.turn.is_some()
            || self.session.is_some()
            || self.pending_start.is_some()
            || !self.queue.is_empty();
        let movable = matches!(
            self.thread.workspace,
            ThreadWorkspace::Local
                | ThreadWorkspace::NewWorktree { .. }
                | ThreadWorkspace::Worktree { .. }
        );
        let (Some(mut origin), Some(_)) = (
            self.thread.checkout_origin.clone(),
            self.thread.ide_binding.as_ref(),
        ) else {
            return Err(unmovable());
        };
        if started || !movable {
            return Err(unmovable());
        }
        let root = self.core.opts().worktrees_dir.clone();
        let mut candidate = self.thread.clone();
        if let ThreadWorkspace::Worktree { path, .. } = &self.thread.workspace
            && Path::new(path) == worktrees::worktree_path(&root, &origin)
        {
            candidate.private_created = true;
        }
        match work_in {
            WorkIn::Local => {
                let project = self
                    .core
                    .with_store(|s| s.project(&self.thread.project_id))?
                    .ok_or_else(|| ErrorBody::new(ErrorCode::NotFound, "project not found"))?;
                let dir = PathBuf::from(&project.root_path);
                let checking = origin.clone();
                tokio::task::spawn_blocking(move || worktrees::check_project(&dir, &checking))
                    .await
                    .map_err(internal)?
                    .map_err(refused)?;
                candidate.cwd = project.root_path;
                candidate.workspace = ThreadWorkspace::Local;
                bind_to(&mut candidate, LOCAL_CHOICE, REUSE_ORIGINAL);
            }
            WorkIn::NewWorktree { branch } => {
                origin.worktree_branch = branch.filter(|branch| *branch != origin.own_branch());
                let making = origin.clone();
                let created = candidate.private_created;
                let ready = tokio::task::spawn_blocking(move || worktrees::own(&root, &making, created))
                    .await
                    .map_err(internal)?
                    .map_err(refused)?;
                candidate.private_created = true;
                candidate.checkout_origin = Some(origin);
                work_in_worktree(&mut candidate, ready);
            }
            WorkIn::Existing { path } => {
                let path = PathBuf::from(path);
                let ready =
                    tokio::task::spawn_blocking(move || worktrees::existing(&root, &origin, &path))
                        .await
                        .map_err(internal)?
                        .map_err(refused)?;
                work_in_worktree(&mut candidate, ready);
            }
        }
        if candidate != self.thread {
            self.commit_thread(candidate)?;
        }
        Ok(Response::Thread {
            thread: self.thread.without_commands(),
        })
    }

    /// Have the thread work on `branch` while it does not work: its worktree, not made
    /// yet, is made on it (`None`: on a new branch of its own); otherwise its folder, its
    /// project's checkout or its worktree, switches to it as `git switch` does, forcing
    /// nothing, while no agent works in that checkout, and the agent of a thread that
    /// has started is told with its next message.
    async fn set_branch(&mut self, expected: u64, branch: Option<String>) -> CoreResult<Response> {
        if expected != self.thread.workspace_revision {
            return Err(moved());
        }
        let (mut origin, folder) = self.branch_switch()?;
        let Some(folder) = folder else {
            origin.worktree_branch = branch.filter(|branch| *branch != origin.own_branch());
            let chosen = origin.clone();
            tokio::task::spawn_blocking(move || match &chosen.worktree_branch {
                Some(branch) => worktrees::choosable(&chosen, branch),
                None => Ok(()),
            })
            .await
            .map_err(internal)?
            .map_err(refused)?;
            let mut candidate = self.thread.clone();
            candidate.checkout_origin = Some(origin);
            self.commit_thread(candidate)?;
            return Ok(Response::Thread {
                thread: self.thread.without_commands(),
            });
        };
        let branch = branch.ok_or_else(|| {
            ErrorBody::new(ErrorCode::BadRequest, "Name the branch to switch to.")
        })?;
        let (to, held) = (branch.clone(), folder.clone());
        let root = tokio::task::spawn_blocking(move || worktrees::checkout_root(&held))
            .await
            .map_err(internal)?
            .ok_or_else(|| {
                refused(anyhow::anyhow!("{} is in no Git repository", folder.display()))
            })?;
        let switching = crate::checkout_gates::enter_switch(root)?;
        let before = tokio::task::spawn_blocking(move || worktrees::switch(&folder, Some(&origin), &to))
            .await
            .map_err(internal)?
            .map_err(refused)?;
        drop(switching);
        self.keep_branch(&branch)?;
        if self.thread.started_at_ms.is_some() && before.as_deref() != Some(branch.as_str()) {
            self.tell_switched(before, &branch)?;
        }
        Ok(Response::Thread {
            thread: self.thread.without_commands(),
        })
    }

    /// Switch the checkout the thread works in to `branch`, as `git switch` does, forcing
    /// nothing, for its own agent, whose turn holds that checkout: refused while another
    /// agent works there. The agent asked for it, so it is told nothing.
    async fn switch_branch_in_turn(&mut self, branch: String) -> CoreResult<Response> {
        let dir = PathBuf::from(&self.thread.cwd);
        let (origin, to) = (self.thread.checkout_origin.clone(), branch.clone());
        let held = self.checkout_pass.take();
        let (pass, switched) = tokio::task::spawn_blocking(move || {
            let root = worktrees::checkout_root(&dir).ok_or_else(|| {
                refused(anyhow::anyhow!("{} is in no Git repository", dir.display()))
            })?;
            let pass = match held {
                Some(pass) => pass,
                None => crate::checkout_gates::enter_turn(root.clone())?,
            };
            let switched = crate::checkout_gates::switch_in_turn(&pass, &root, || {
                worktrees::switch(&dir, origin.as_ref(), &to)
            });
            Ok::<_, ErrorBody>((pass, switched))
        })
        .await
        .map_err(internal)??;
        self.checkout_pass = Some(pass);
        switched?.map_err(refused)?;
        self.keep_branch(&branch)?;
        Ok(Response::Thread {
            thread: self.thread.without_commands(),
        })
    }

    /// Keep that the thread's folder is on `branch` now, by its own switch.
    fn keep_branch(&mut self, branch: &str) -> CoreResult<()> {
        let mut candidate = self.thread.clone();
        if let ThreadWorkspace::Worktree { branch: switched, .. } = &mut candidate.workspace {
            *switched = branch.to_owned();
        }
        if self.thread.seen_branch.is_some() {
            candidate.seen_branch = Some(branch.to_owned());
        }
        if candidate.workspace != self.thread.workspace {
            self.commit_thread(candidate)?;
        } else if candidate.seen_branch != self.thread.seen_branch {
            self.thread.seen_branch = candidate.seen_branch;
            self.save_thread()?;
        }
        Ok(())
    }

    /// Where the thread's branch is switched, when it can be now: its pinned origin, and
    /// the folder that switches (`None` for a worktree not made yet, which is made on
    /// the branch chosen). Refused while it works, and for a thread not made with its
    /// project's commit pinned or whose worktree was removed.
    fn branch_switch(&self) -> CoreResult<(CheckoutOrigin, Option<PathBuf>)> {
        if self.turn.is_some() || self.pending_start.is_some() || !self.queue.is_empty() {
            return Err(ErrorBody::new(
                ErrorCode::Conflict,
                "Wait for the thread to stop working before switching its branch.",
            ));
        }
        let Some(origin) = self.thread.checkout_origin.clone() else {
            return Err(ErrorBody::new(
                ErrorCode::Conflict,
                "Only a thread made with its project's commit pinned switches its branch here.",
            ));
        };
        if let ThreadWorkspace::Released { .. } = &self.thread.workspace {
            return Err(ErrorBody::new(
                ErrorCode::Conflict,
                "This thread's worktree was removed.",
            ));
        }
        Ok((origin, self.thread.checkout_folder().map(PathBuf::from)))
    }

    /// Say in the conversation that the thread's folder switched from the branch `before`
    /// to `branch`, and tell its agent with its next message.
    fn tell_switched(&mut self, before: Option<String>, branch: &str) -> CoreResult<()> {
        let before = before.unwrap_or_else(|| "no branch".to_owned());
        self.note_for_agent(format!(
            "[code-code: the user switched the branch this thread works on from {before} to {branch}. Files may differ from what you saw; read them again before relying on earlier reads.]"
        ));
        self.notice(format!("Switched from {before} to {branch}."))
    }

    /// Tell the thread's agent `note` with its next message, after the notes waiting.
    fn note_for_agent(&mut self, note: String) {
        self.pending_note = Some(match self.pending_note.take() {
            Some(earlier) => format!("{earlier}\n{note}"),
            None => note,
        });
    }

    /// Say `text` in the conversation, as a notice.
    fn notice(&mut self, text: String) -> CoreResult<()> {
        let notice = self.new_item(
            None,
            ItemBody::Notice {
                level: loft_protocol::NoticeLevel::Info,
                text,
            },
            ItemStatus::Completed,
        )?;
        self.core
            .commit(vec![Event::ItemUpserted { item: notice }])?;
        Ok(())
    }

    /// Save `candidate` as the thread, then have it: at the next revision of where it
    /// works when that changed. Nothing of the thread changes when saving fails.
    fn commit_thread(&mut self, mut candidate: Thread) -> CoreResult<()> {
        if Place::of(&candidate) != Place::of(&self.thread) {
            candidate.workspace_revision += 1;
        }
        candidate.updated_at_ms = now_ms();
        self.core.commit(vec![Event::ThreadUpdated {
            thread: candidate.clone(),
        }])?;
        self.thread = candidate;
        Ok(())
    }
}

/// What a thread's workspace is checked for before a turn (`ThreadActor::ready_workspace`).
enum Ready {
    /// Its worktree, not made yet: made now.
    Make,
    /// The worktree it works in, at this path.
    Worktree(PathBuf),
    /// Its project's checkout, the folder it works in.
    Local(PathBuf),
}

/// Where a thread works, as its workspace revision counts it: its folder, its workspace
/// but for a worktree's branch, and the choice it is bound to.
#[derive(PartialEq)]
struct Place<'a> {
    cwd: &'a str,
    workspace: std::mem::Discriminant<ThreadWorkspace>,
    worktree: Option<&'a str>,
    choice: Option<(&'a str, &'a str)>,
}

impl<'a> Place<'a> {
    fn of(thread: &'a Thread) -> Self {
        let worktree = match &thread.workspace {
            ThreadWorkspace::Worktree { path, .. } | ThreadWorkspace::Released { path, .. } => {
                Some(path.as_str())
            }
            ThreadWorkspace::Local | ThreadWorkspace::NewWorktree { .. } => None,
        };
        Self {
            cwd: &thread.cwd,
            workspace: std::mem::discriminant(&thread.workspace),
            worktree,
            choice: thread
                .ide_binding
                .as_ref()
                .map(|binding| (binding.choice.as_str(), binding.provisioning.as_str())),
        }
    }
}

/// Have `thread` work in the worktree `ready`, made for its project's worktree choice.
fn work_in_worktree(thread: &mut Thread, ready: worktrees::Checkout) {
    work_in(thread, ready);
    bind_to(thread, WORKTREE_CHOICE, MAPPED_CHECKOUT);
}

/// Have `thread` work in the worktree `ready`, its base the branch pinned when it was made.
fn work_in(thread: &mut Thread, ready: worktrees::Checkout) {
    let base = thread
        .checkout_origin
        .as_ref()
        .map(|origin| origin.base_branch.clone())
        .unwrap_or_default();
    thread.cwd = ready.dir.to_string_lossy().into_owned();
    thread.workspace = ThreadWorkspace::Worktree {
        path: ready.path.to_string_lossy().into_owned(),
        branch: ready.branch,
        base,
    };
}

/// Bind `thread` to its project's workspace `choice`, provisioned as `provisioning` says.
fn bind_to(thread: &mut Thread, choice: &str, provisioning: &str) {
    if let Some(binding) = thread.ide_binding.as_mut() {
        binding.choice = choice.to_owned();
        binding.provisioning = provisioning.to_owned();
    }
}

/// The error for what Git or a check of a worktree refused, as it says.
fn refused(error: anyhow::Error) -> ErrorBody {
    ErrorBody::new(ErrorCode::Conflict, format!("{error:#}"))
}

/// The error for a thread whose worktree is not made yet: its first message makes it.
fn unprepared() -> ErrorBody {
    ErrorBody::new(
        ErrorCode::Conflict,
        "The thread's worktree is made when its first message is sent.",
    )
}

/// The error for a request made as of where a thread worked before it moved.
fn moved() -> ErrorBody {
    ErrorBody::new(
        ErrorCode::Conflict,
        "Where this thread works changed meanwhile; check where it works now and try again.",
    )
}

/// The error for a thread asked to change where it works when it can't.
fn unmovable() -> ErrorBody {
    ErrorBody::new(
        ErrorCode::Conflict,
        "Only a thread made for a worktree, before its first message, can change where it works.",
    )
}

/// Answer `cmd` with `err`, when it waits for an answer.
fn refuse(cmd: ThreadCmd, err: ErrorBody) {
    match cmd {
        ThreadCmd::SendMessage { reply, .. }
        | ThreadCmd::Steer { reply, .. }
        | ThreadCmd::AnswerQuestion { reply, .. }
        | ThreadCmd::Enqueue { reply, .. }
        | ThreadCmd::SendQueued { reply, .. }
        | ThreadCmd::AgentInfo { reply, .. } => {
            let _ = reply.send(Err(err));
        }
        _ => tracing::warn!(?err, "the thread's workspace is not ready"),
    }
}

/// What closes `question` unanswered.
fn expired(mut question: RuntimeRequest) -> Event {
    question.status = RequestStatus::Expired;
    Event::RequestUpdated { request: question }
}

/// What the client that sent the message `item` is named it.
fn message_id(item: Item) -> Option<MessageId> {
    match item.body {
        ItemBody::UserMessage { message_id, .. } => message_id,
        _ => None,
    }
}

async fn next_event(session: &mut Option<SessionHandle>) -> Option<HarnessEvent> {
    match session {
        Some(s) => s.events.recv().await,
        None => std::future::pending().await,
    }
}

impl ThreadActor {
    /// Ask an agent for a title in the background (`[titles]`); the
    /// first-line title stays until it answers, and if it can't.
    fn generate_title(&self, text: &str, attachments: &[AttachmentRef]) {
        let cfg = self.core.config().titles;
        let Some((harness, model)) = crate::titles::writer(&cfg, &self.thread.harness) else {
            return;
        };
        let prompt = crate::titles::prompt(text, attachments, &cfg.instructions);
        let placeholder = self.thread.title.clone();
        let (core, thread_id) = (self.core.clone(), self.thread.id.clone());
        tokio::spawn(async move {
            let title = match core.ask_once(prompt, harness.clone(), model).await {
                Ok(Response::Text { text }) => crate::titles::clean(&text),
                Ok(_) => None,
                Err(err) => {
                    tracing::warn!(harness = %harness.as_str(), err = %err.message, "title generation failed");
                    None
                }
            };
            // The thread's actor may have stopped meanwhile; this wakes it.
            if let Some(title) = title
                && let Ok(handle) = core.thread_handle(&thread_id)
            {
                let _ = handle.send(ThreadCmd::GeneratedTitle { placeholder, title });
            }
        });
    }
}

/// Cross-harness handoff planned for the turn being started.
struct PlannedHandoff {
    from_harness: HarnessId,
    from_model: Option<String>,
    strategy: HandoffStrategy,
    prepared: crate::handoff::PreparedHandoff,
    can_resume_target: bool,
    reset_native_session: bool,
}

/// Whether `text` opens with a slash command (a first token starting with `/`
/// that contains no second `/`, so filesystem paths like `/tmp/foo` are not
/// mistaken for commands).
fn is_slash_command(text: &str) -> bool {
    let Some(first) = text.split_whitespace().next() else {
        return false;
    };
    let Some(rest) = first.strip_prefix('/') else {
        return false;
    };
    !rest.is_empty() && !rest.contains('/')
}

/// What the agent is told after a message written at `written_at_ms`, while its last turn was
/// still going, and sent at `sent_at_ms`.
fn written_while_working_note(written_at_ms: i64, sent_at_ms: i64) -> String {
    format!(
        "[Written at {}, while you were still working on your last turn, and delivered at {}: whoever wrote it had not seen how that turn ended.]",
        crate::workbench::utc(written_at_ms),
        crate::workbench::utc(sent_at_ms),
    )
}

/// "2 h 5 min", "45 min", "3 days".
fn idle_for(ms: i64) -> String {
    let mins = ms / 60_000;
    match mins {
        m if m >= 2 * 1440 => format!("{} days", m / 1440),
        m if m >= 60 && m % 60 == 0 => format!("{} h", m / 60),
        m if m >= 60 => format!("{} h {} min", m / 60, m % 60),
        m => format!("{m} min"),
    }
}

/// "230K", "1.2M".
fn short_tokens(n: u64) -> String {
    match n {
        n if n >= 1_000_000 => format!("{:.1}M", n as f64 / 1e6),
        n if n >= 1_000 => format!("{}K", n / 1_000),
        n => n.to_string(),
    }
}

fn title_from(text: &str) -> String {
    let line = text
        .lines()
        .find(|l| !l.trim().is_empty())
        .unwrap_or("New thread")
        .trim();
    let mut title: String = line.chars().take(60).collect();
    if line.chars().count() > 60 {
        title.push('…');
    }
    title
}

pub(crate) fn file_stat(f: loft_git::FileStat) -> loft_protocol::DiffFileStat {
    loft_protocol::DiffFileStat {
        path: f.path,
        added: f.added,
        removed: f.removed,
        binary: f.binary,
    }
}

/// Move message `id` to where `to` is: after it when moving down, before
/// it when moving up. Whether anything moved.
fn move_in_line(queue: &mut Vec<QueuedMessage>, id: u64, to: u64) -> bool {
    let (Some(from), Some(at)) = (
        queue.iter().position(|m| m.id == id),
        queue.iter().position(|m| m.id == to),
    ) else {
        return false;
    };
    if from == at {
        return false;
    }
    let message = queue.remove(from);
    queue.insert(at, message);
    true
}

/// `reply` as it is kept: answers to questions marked secret (a password,
/// a key) replaced by dots.
fn masked_reply(
    questions: &[loft_protocol::Question],
    mut reply: loft_protocol::RequestReply,
) -> loft_protocol::RequestReply {
    for answer in &mut reply.answers {
        if questions.iter().any(|q| q.id == answer.id && q.secret) {
            answer.answers = vec!["•••".into()];
        }
    }
    reply
}

#[cfg(test)]
mod reply_tests {
    use super::*;

    #[test]
    fn a_secret_answer_is_not_kept() {
        let question = |id: &str, secret: bool| {
            serde_json::from_value::<loft_protocol::Question>(serde_json::json!({
                "id": id, "header": "", "question": "?", "secret": secret,
            }))
            .unwrap()
        };
        let answer = |id: &str, text: &str| loft_protocol::QuestionAnswer {
            id: id.into(),
            answers: vec![text.into()],
        };
        let kept = masked_reply(
            &[question("db", false), question("token", true)],
            loft_protocol::RequestReply {
                answers: vec![answer("db", "SQLite"), answer("token", "hunter2")],
                message: None,
            },
        );
        assert_eq!(kept.answers[0].answers, ["SQLite"]);
        assert_eq!(kept.answers[1].answers, ["•••"]);
    }
}

#[cfg(test)]
mod delivery_tests;

#[cfg(test)]
mod permission_tests {
    use super::*;
    use loft_harness::{Capabilities, Harness, SessionEnds};
    use std::time::Duration;

    pub(super) struct Codex(pub(super) mpsc::UnboundedSender<SessionEnds>);

    impl Harness for Codex {
        fn id(&self) -> HarnessId {
            HarnessId(HarnessId::CODEX.into())
        }

        fn capabilities(&self) -> Capabilities {
            Capabilities { live_mode_switch: true, ..Default::default() }
        }

        fn open_session(&self, _: SessionConfig) -> anyhow::Result<SessionHandle> {
            let (handle, ends) = SessionHandle::pair();
            self.0.send(ends).unwrap();
            Ok(handle)
        }
    }

    pub(super) async fn next(commands: &mut mpsc::UnboundedReceiver<SessionCommand>) -> SessionCommand {
        tokio::time::timeout(Duration::from_secs(5), told(commands)).await.unwrap().unwrap()
    }

    /// Whether the agent was told nothing for a moment.
    pub(super) async fn left_alone(commands: &mut mpsc::UnboundedReceiver<SessionCommand>) -> bool {
        tokio::time::timeout(Duration::from_millis(200), told(commands)).await.is_err()
    }

    /// What the agent is told next, besides the question every turn asks of its session,
    /// which this one doesn't answer.
    async fn told(commands: &mut mpsc::UnboundedReceiver<SessionCommand>) -> Option<SessionCommand> {
        loop {
            match commands.recv().await {
                Some(SessionCommand::Query { kind: loft_protocol::AgentInfoKind::Session, .. }) => {}
                command => return command,
            }
        }
    }

    #[tokio::test]
    async fn codex_receives_the_chosen_permissions_with_the_next_queued_prompt() {
        use loft_protocol::Request;

        let dir = tempfile::tempdir().unwrap();
        let mut opts = crate::CoreOptions { chats_dir: dir.path().into(), ..Default::default() };
        opts.config.titles.generate = false;
        let (tx, mut opened) = mpsc::unbounded_channel();
        let agent = Arc::new(Codex(tx));
        let harness = agent.id();
        let core = Core::new(loft_store::Store::open_in_memory().unwrap(), vec![agent], opts);
        let Response::Thread { thread } = core.handle(Request::CreateChat { harness }).await.unwrap() else {
            panic!("no chat");
        };
        let id = thread.id;
        let choose = |mode| Request::SetPermissionMode { thread_id: id.clone(), mode: Some(mode) };
        core.handle(choose(PermissionMode::AskAll)).await.unwrap();
        core.handle(Request::SendMessage { thread_id: id.clone(), text: "first".into(), attachments: vec![] })
            .await
            .unwrap();
        let mut session = opened.recv().await.unwrap();
        assert!(matches!(
            next(&mut session.commands).await,
            SessionCommand::SetPermissionMode(Some(PermissionMode::AskAll))
        ));
        assert!(matches!(next(&mut session.commands).await, SessionCommand::StartTurn(_)));
        session.emit(HarnessEvent::TurnStarted);
        core.handle(choose(PermissionMode::FullAccess)).await.unwrap();
        core.handle(Request::Enqueue { thread_id: id.clone(), text: "second".into(), attachments: vec![] })
            .await
            .unwrap();
        assert!(left_alone(&mut session.commands).await);
        session.emit(HarnessEvent::TurnCompleted { status: TurnStatus::Completed, usage: None, error: None });
        assert!(matches!(
            next(&mut session.commands).await,
            SessionCommand::SetPermissionMode(Some(PermissionMode::FullAccess))
        ));
        assert!(matches!(next(&mut session.commands).await, SessionCommand::StartTurn(_)));
        let turns = core.with_store(|store| store.turns(&id)).unwrap();
        assert_eq!(turns[0].permission_mode, Some(Some(PermissionMode::AskAll)));
        assert_eq!(turns[1].permission_mode, Some(Some(PermissionMode::FullAccess)));

        session.emit(HarnessEvent::TurnStarted);
        core.handle(Request::SetPermissionMode { thread_id: id.clone(), mode: None }).await.unwrap();
        core.handle(Request::Enqueue { thread_id: id.clone(), text: "third".into(), attachments: vec![] }).await.unwrap();
        session.emit(HarnessEvent::TurnCompleted { status: TurnStatus::Completed, usage: None, error: None });
        assert!(matches!(next(&mut session.commands).await, SessionCommand::Shutdown));
        drop(session);
        let mut reopened = tokio::time::timeout(Duration::from_secs(5), opened.recv()).await.unwrap().unwrap();
        assert!(matches!(next(&mut reopened.commands).await, SessionCommand::SetPermissionMode(None)));
        assert!(matches!(next(&mut reopened.commands).await, SessionCommand::StartTurn(_)));
        let turns = core.with_store(|store| store.turns(&id)).unwrap();
        assert_eq!(turns[2].permission_mode, Some(None));
    }
}

#[cfg(test)]
mod closing_tests {
    use super::permission_tests::{Codex, left_alone, next};
    use super::*;
    use loft_harness::{Harness as _, SessionEnds};
    use loft_protocol::{Request, ThreadActivity, ThreadId};
    use std::time::Duration;

    /// A thread whose agent the test plays.
    struct Played {
        core: Arc<Core>,
        id: ThreadId,
        opened: mpsc::UnboundedReceiver<SessionEnds>,
        _dir: tempfile::TempDir,
    }

    impl Played {
        async fn new() -> Self {
            let dir = tempfile::tempdir().unwrap();
            let mut opts = crate::CoreOptions { chats_dir: dir.path().into(), ..Default::default() };
            opts.config.titles.generate = false;
            let (tx, opened) = mpsc::unbounded_channel();
            let agent = Arc::new(Codex(tx));
            let harness = agent.id();
            let core = Core::new(loft_store::Store::open_in_memory().unwrap(), vec![agent], opts);
            let Response::Thread { thread } = core.handle(Request::CreateChat { harness }).await.unwrap() else {
                panic!("no chat");
            };
            Self { core, id: thread.id, opened, _dir: dir }
        }

        async fn ask(&self, request: Request) {
            self.core.handle(request).await.unwrap();
        }

        /// Send `text`, and the session of the agent that takes it, its turn started.
        async fn send(&mut self, text: &str) -> SessionEnds {
            self.ask(Request::SendMessage { thread_id: self.id.clone(), text: text.into(), attachments: vec![] }).await;
            let mut session = tokio::time::timeout(Duration::from_secs(5), self.opened.recv()).await.unwrap().unwrap();
            while !matches!(next(&mut session.commands).await, SessionCommand::StartTurn(_)) {}
            session.emit(HarnessEvent::TurnStarted);
            session
        }

        async fn set_active(&self, activity: ThreadActivity, stop: bool) {
            self.ask(Request::SetThreadActive { thread_id: self.id.clone(), activity, stop }).await;
        }

        fn thread(&self) -> Thread {
            self.core.with_store(|store| store.thread(&self.id)).unwrap().unwrap()
        }

        /// Wait until the thread is as `wanted`.
        async fn until(&self, wanted: impl Fn(&Thread) -> bool) {
            for _ in 0..500 {
                if wanted(&self.thread()) {
                    return;
                }
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
            panic!("the thread stayed {:?}", self.thread());
        }
    }

    fn completed() -> HarnessEvent {
        HarnessEvent::TurnCompleted { status: TurnStatus::Completed, usage: None, error: None }
    }

    fn dev_server(wakes_agent: bool) -> loft_harness::BackgroundTask {
        loft_harness::BackgroundTask { id: "b1".into(), title: "a dev server".into(), started_at_ms: Some(7), call: Some("serve".into()), subagent: false, stoppable: true, wakes_agent }
    }

    /// What the agent is asked of its session once a turn started.
    async fn asked_of_session(session: &mut SessionEnds) -> tokio::sync::oneshot::Sender<Result<serde_json::Value, String>> {
        let asked = tokio::time::timeout(Duration::from_secs(5), session.commands.recv()).await.unwrap();
        let Some(SessionCommand::Query { kind: loft_protocol::AgentInfoKind::Session, reply }) = asked else {
            panic!("the agent was not asked what it runs with");
        };
        reply
    }

    #[tokio::test]
    async fn a_turn_keeps_the_effort_the_agent_says_even_once_it_ended() {
        let mut played = Played::new().await;
        let effort = |played: &Played, turn: usize| played.core.with_store(|store| store.turns(&played.id)).unwrap()[turn].effort.clone();
        let says = |effort: &str| Ok(serde_json::json!({ "session": { "model": "m", "effort": effort } }));
        let mut session = played.send("first").await;
        asked_of_session(&mut session).await.send(says("medium")).unwrap();
        while effort(&played, 0).is_none() {
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
        session.emit(completed());
        played.until(|thread| thread.status == ThreadStatus::Idle).await;
        assert_eq!((effort(&played, 0).as_deref(), played.thread().effort), (Some("medium"), None));

        played.core.handle(Request::SendMessage { thread_id: played.id.clone(), text: "second".into(), attachments: vec![] }).await.unwrap();
        while !matches!(next(&mut session.commands).await, SessionCommand::StartTurn(_)) {}
        session.emit(HarnessEvent::TurnStarted);
        let reply = asked_of_session(&mut session).await;
        session.emit(completed());
        played.until(|thread| thread.status == ThreadStatus::Idle).await;
        assert_eq!(effort(&played, 1), None);
        reply.send(says("high")).unwrap();
        while effort(&played, 1).is_none() {
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
        assert_eq!((effort(&played, 0).as_deref(), effort(&played, 1).as_deref()), (Some("medium"), Some("high")));
    }

    #[tokio::test]
    async fn a_message_queued_while_the_agent_worked_says_so_and_keeps_its_time() {
        let mut played = Played::new().await;
        let mut session = played.send("first").await;
        played.ask(Request::Enqueue { thread_id: played.id.clone(), text: "second".into(), attachments: vec![] }).await;
        played.ask(Request::Enqueue { thread_id: played.id.clone(), text: "/compact".into(), attachments: vec![] }).await;
        let queue = played.core.with_store(|store| store.queue(&played.id)).unwrap();
        tokio::time::sleep(Duration::from_millis(20)).await;

        session.emit(completed());
        let prompt = next_prompt(&mut session).await;
        assert!(prompt.starts_with("second\n\n[Written at "), "{prompt}");
        let items = played.core.with_store(|store| store.items(&played.id)).unwrap();
        let second = items
            .iter()
            .find(|item| matches!(&item.body, ItemBody::UserMessage { text, .. } if text == "second"))
            .expect("the conversation shows the message as it was written");
        assert_eq!(second.started_at_ms, Some(queue[0].queued_at_ms));
        assert!(second.updated_at_ms > queue[0].queued_at_ms);

        session.emit(HarnessEvent::TurnStarted);
        session.emit(completed());
        assert_eq!(next_prompt(&mut session).await, "/compact");

        session.emit(HarnessEvent::TurnStarted);
        session.emit(completed());
        played.until(|thread| thread.status == ThreadStatus::Idle).await;
        played.ask(Request::SendMessage { thread_id: played.id.clone(), text: "third".into(), attachments: vec![] }).await;
        assert_eq!(next_prompt(&mut session).await, "third");
    }

    /// The agent asks which color to use, and doesn't stop for the answer.
    fn asks_a_color(session: &SessionEnds) {
        let questions = serde_json::json!([{ "id": "q0", "header": "", "question": "Which color?", "options": [], "allow_other": true }]);
        session.emit(HarnessEvent::ItemStarted {
            native_id: "ask".into(),
            body: ItemBody::ToolCall {
                tool: "AskUserQuestion".into(),
                tool_kind: loft_protocol::ToolKind::Other,
                title: "Which color?".into(),
                input: serde_json::json!({ "questions": questions }),
                output: None,
                is_error: false,
                images: Vec::new(),
            },
            parent: None,
        });
        session.emit(HarnessEvent::RequestOpened {
            native_id: "async-q:ask".into(),
            kind: RequestKind::Question,
            title: "Question: Which color?".into(),
            detail: serde_json::json!({ "questions": questions, "async": true }),
            options: vec![DecisionKind::AllowOnce, DecisionKind::Deny],
            related_item: Some("ask".into()),
        });
        session.emit(HarnessEvent::ItemCompleted { native_id: "ask".into(), body: None, tool_result: None, status: ItemStatus::Completed });
    }

    /// What the next turn the agent is told to start begins with.
    async fn next_prompt(session: &mut SessionEnds) -> String {
        loop {
            if let SessionCommand::StartTurn(input) = next(&mut session.commands).await {
                return input.text;
            }
        }
    }

    fn says(session: &SessionEnds, text: &str) {
        session.emit(HarnessEvent::ItemStarted { native_id: text.into(), body: ItemBody::AssistantMessage { text: text.into() }, parent: None });
        session.emit(HarnessEvent::ItemCompleted { native_id: text.into(), body: None, tool_result: None, status: ItemStatus::Completed });
    }

    impl Played {
        fn requests(&self) -> Vec<RuntimeRequest> {
            self.core.with_store(|store| store.requests(&self.id)).unwrap()
        }

        fn turns_ended(&self) -> usize {
            let turns = self.core.with_store(|store| store.turns(&self.id)).unwrap();
            turns.iter().filter(|turn| turn.status == TurnStatus::Completed).count()
        }

        async fn until_turns_ended(&self, count: usize) {
            self.until(|_| self.turns_ended() == count).await;
        }

        fn answer(&self) -> Request {
            let answers = vec![loft_protocol::QuestionAnswer { id: "q0".into(), answers: vec!["Blue".into()] }];
            Request::RespondRequest {
                thread_id: self.id.clone(),
                request_id: self.requests().last().unwrap().id.clone(),
                decision: DecisionKind::AllowOnce,
                reply: Some(loft_protocol::RequestReply { answers, message: None }),
            }
        }
    }

    #[tokio::test]
    async fn a_question_not_stopped_for_outlives_its_turn_and_its_answer_starts_the_next() {
        let mut played = Played::new().await;
        let mut session = played.send("first").await;
        asks_a_color(&session);
        session.emit(completed());
        played.until_turns_ended(1).await;
        assert_eq!(played.thread().status, ThreadStatus::WaitingApproval);
        played.ask(played.answer()).await;
        assert_eq!(next_prompt(&mut session).await, "Which color?: Blue");
        let question = played.requests().pop().unwrap();
        assert_eq!((question.status, question.decision), (RequestStatus::Resolved, Some(DecisionKind::AllowOnce)));
        assert_eq!(played.thread().status, ThreadStatus::Running);
    }

    #[tokio::test]
    async fn a_question_not_stopped_for_expires_once_the_agent_or_the_user_goes_on() {
        let mut played = Played::new().await;
        let session = played.send("first").await;
        asks_a_color(&session);
        says(&session, "I took red.");
        session.emit(completed());
        played.until_turns_ended(1).await;
        assert_eq!((played.requests()[0].status, played.thread().status), (RequestStatus::Expired, ThreadStatus::Idle));

        played.ask(Request::SendMessage { thread_id: played.id.clone(), text: "again".into(), attachments: vec![] }).await;
        asks_a_color(&session);
        session.emit(completed());
        played.until_turns_ended(2).await;
        assert_eq!(played.thread().status, ThreadStatus::WaitingApproval);
        played.ask(Request::SendMessage { thread_id: played.id.clone(), text: "never mind".into(), attachments: vec![] }).await;
        assert!(played.requests().iter().all(|request| request.status == RequestStatus::Expired));
        assert_eq!(played.thread().status, ThreadStatus::Running);
    }

    #[tokio::test]
    async fn a_question_not_stopped_for_is_still_answered_after_the_host_restarts() {
        let mut played = Played::new().await;
        let session = played.send("first").await;
        asks_a_color(&session);
        session.emit(completed());
        played.until_turns_ended(1).await;
        played.core.shutdown().await;
        played.core.recover().unwrap();
        assert_eq!((played.requests()[0].status, played.thread().status), (RequestStatus::Open, ThreadStatus::WaitingApproval));
        played.ask(played.answer()).await;
        let mut session = tokio::time::timeout(Duration::from_secs(5), played.opened.recv()).await.unwrap().unwrap();
        assert_eq!(next_prompt(&mut session).await, "Which color?: Blue");
    }

    #[tokio::test]
    async fn an_approval_that_ends_leaves_a_question_not_stopped_for_open() {
        let mut played = Played::new().await;
        let session = played.send("first").await;
        asks_a_color(&session);
        session.emit(HarnessEvent::RequestResolved { native_id: "an approval already answered".into() });
        session.emit(completed());
        played.until_turns_ended(1).await;
        assert_eq!(played.requests()[0].status, RequestStatus::Open);
    }

    #[tokio::test]
    async fn closing_an_idle_thread_ends_its_agent_and_the_next_message_starts_it_again() {
        let mut played = Played::new().await;
        let mut session = played.send("first").await;
        session.emit(completed());
        played.until(|thread| thread.status == ThreadStatus::Idle).await;
        played.set_active(ThreadActivity::Close, false).await;
        assert!(matches!(next(&mut session.commands).await, SessionCommand::Shutdown));
        drop(session);
        played.send("second").await;
        assert!(played.thread().active_at_ms.is_some_and(|at| at > 0));
    }

    #[tokio::test]
    async fn a_thread_worked_in_stays_active_although_no_window_opened_it() {
        let mut played = Played::new().await;
        assert_eq!(played.thread().active_at_ms, None);
        let session = played.send("first").await;
        session.emit(completed());
        played.until(|thread| thread.status == ThreadStatus::Idle).await;
        assert_eq!(played.thread().shared_activity(now_ms()), Some(true));
    }

    #[tokio::test]
    async fn closing_a_thread_at_work_waits_for_it_unless_told_to_stop_it() {
        let mut played = Played::new().await;
        let mut session = played.send("first").await;
        played.set_active(ThreadActivity::Close, false).await;
        assert!(left_alone(&mut session.commands).await, "the turn goes on");
        session.emit(HarnessEvent::BackgroundTasks(vec![dev_server(true)]));
        session.emit(completed());
        played.until(Thread::is_waiting).await;
        assert!(left_alone(&mut session.commands).await, "what the agent left running goes on");
        session.emit(HarnessEvent::BackgroundTasks(Vec::new()));
        assert!(matches!(next(&mut session.commands).await, SessionCommand::Shutdown));
        drop(session);

        let mut session = played.send("second").await;
        session.emit(HarnessEvent::BackgroundTasks(vec![dev_server(true)]));
        played.until(|thread| !thread.waiting_on.is_empty()).await;
        played.set_active(ThreadActivity::Close, true).await;
        assert!(matches!(next(&mut session.commands).await, SessionCommand::Interrupt));
        assert!(matches!(next(&mut session.commands).await, SessionCommand::Shutdown));
        drop(session);
        played.until(|thread| thread.waiting_on.is_empty()).await;
        let closed = played.thread();
        assert_eq!((closed.active_at_ms, closed.status), (Some(0), ThreadStatus::Idle));
        let turns = played.core.with_store(|store| store.turns(&played.id)).unwrap();
        assert_eq!(turns.last().unwrap().status, TurnStatus::Interrupted);
    }

    #[tokio::test]
    async fn a_thread_opened_again_while_it_works_keeps_its_agent() {
        let mut played = Played::new().await;
        let mut session = played.send("first").await;
        played.set_active(ThreadActivity::Close, false).await;
        played.set_active(ThreadActivity::Open, false).await;
        session.emit(completed());
        played.until(|thread| thread.status == ThreadStatus::Idle).await;
        assert!(left_alone(&mut session.commands).await);
    }

    #[tokio::test]
    async fn a_command_the_agent_left_running_prints_and_ends_after_its_turn() {
        let mut played = Played::new().await;
        let mut session = played.send("first").await;
        let command = ItemBody::ToolCall {
            tool: "Shell".into(),
            tool_kind: loft_protocol::ToolKind::Command,
            title: "npm run dev".into(),
            input: serde_json::json!({ "command": "npm run dev" }),
            output: None,
            is_error: false,
            images: Vec::new(),
        };
        session.emit(HarnessEvent::ItemStarted { native_id: "serve".into(), body: command, parent: None });
        session.emit(HarnessEvent::BackgroundTasks(vec![dev_server(false)]));
        session.emit(HarnessEvent::TurnCompleted { status: TurnStatus::Interrupted, usage: None, error: None });
        played.until(|thread| thread.status == ThreadStatus::Idle).await;
        let thread = played.thread();
        assert!(!thread.is_waiting(), "the agent does not go on once it ends");
        let [task] = thread.background_tasks.as_slice() else {
            panic!("{:?}", thread.background_tasks);
        };
        let call = task.item_id.clone().expect("the call that started it");
        let shown = || played.core.with_store(|store| store.item(&played.id, &call)).unwrap().unwrap();
        assert_eq!(task.started_at_ms, 7, "when the agent said it started");
        assert_eq!(shown().status, ItemStatus::InProgress, "stopping the turn leaves it");

        let stop = |task_id: &str| Request::StopBackgroundTask { thread_id: played.id.clone(), task_id: task_id.into() };
        assert!(played.core.handle(stop("another")).await.is_err());
        played.ask(stop("b1")).await;
        assert!(matches!(next(&mut session.commands).await, SessionCommand::StopBackgroundTask(id) if id == "b1"));
        session.emit(HarnessEvent::ItemDelta { native_id: "serve".into(), channel: DeltaChannel::Output, text: "bye".into() });
        session.emit(HarnessEvent::BackgroundTasks(Vec::new()));
        session.emit(HarnessEvent::ItemCompleted { native_id: "serve".into(), body: None, tool_result: None, status: ItemStatus::Failed });
        played.until(|thread| thread.background_tasks.is_empty()).await;
        for _ in 0..500 {
            if shown().status == ItemStatus::Failed {
                break;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        let ended = shown();
        assert_eq!(ended.status, ItemStatus::Failed);
        assert!(matches!(ended.body, ItemBody::ToolCall { output: Some(said), .. } if said == "bye"));
    }

    #[tokio::test]
    async fn an_agent_idle_for_a_day_ends_but_not_one_with_work_in_the_background() {
        let mut played = Played::new().await;
        let mut session = played.send("first").await;
        session.emit(HarnessEvent::BackgroundTasks(vec![dev_server(true)]));
        session.emit(completed());
        played.until(Thread::is_waiting).await;
        tokio::time::pause();
        tokio::time::advance(AGENT_IDLE * 2).await;
        assert!(left_alone(&mut session.commands).await);
        session.emit(HarnessEvent::BackgroundTasks(Vec::new()));
        played.until(|thread| thread.waiting_on.is_empty()).await;
        tokio::time::advance(AGENT_IDLE / 2).await;
        assert!(left_alone(&mut session.commands).await);
        tokio::time::advance(AGENT_IDLE).await;
        assert!(matches!(next(&mut session.commands).await, SessionCommand::Shutdown));
    }
}

#[cfg(test)]
mod spawned_tests {
    use super::permission_tests::{Codex, left_alone, next};
    use super::*;
    use loft_harness::{Harness as _, SessionEnds};
    use loft_protocol::{Request, TaskOutcome};
    use std::time::Duration;

    /// A host whose agents the test plays.
    struct Agents {
        core: Arc<Core>,
        harness: HarnessId,
        opened: mpsc::UnboundedReceiver<SessionEnds>,
        _dir: tempfile::TempDir,
    }

    impl Agents {
        fn new() -> Self {
            let dir = tempfile::tempdir().unwrap();
            let mut opts = crate::CoreOptions { chats_dir: dir.path().into(), ..Default::default() };
            opts.config.titles.generate = false;
            let (tx, opened) = mpsc::unbounded_channel();
            let agent = Arc::new(Codex(tx));
            let harness = agent.id();
            let core = Core::new(loft_store::Store::open_in_memory().unwrap(), vec![agent], opts);
            Self { core, harness, opened, _dir: dir }
        }

        async fn thread(&self) -> ThreadId {
            let Response::Thread { thread } = self.core.handle(Request::CreateChat { harness: self.harness.clone() }).await.unwrap() else {
                panic!("no chat");
            };
            thread.id
        }

        async fn spawned_by(&self, parent: &ThreadId) -> ThreadId {
            let thread_id = self.thread().await;
            self.core.handle(Request::SetThreadParent { thread_id: thread_id.clone(), parent: parent.clone() }).await.unwrap();
            thread_id
        }

        async fn start(&mut self, thread_id: &ThreadId) -> SessionEnds {
            self.core.handle(Request::SendMessage { thread_id: thread_id.clone(), text: "go".into(), attachments: vec![] }).await.unwrap();
            let mut session = tokio::time::timeout(Duration::from_secs(5), self.opened.recv()).await.unwrap().unwrap();
            while !matches!(next(&mut session.commands).await, SessionCommand::StartTurn(_)) {}
            session.emit(HarnessEvent::TurnStarted);
            session
        }

        async fn json(&self, request: Request) -> serde_json::Value {
            let Response::Json { value } = self.core.handle(request).await.unwrap() else {
                panic!("no JSON");
            };
            value
        }
    }

    #[tokio::test]
    async fn a_thread_lists_those_its_agent_started_and_stopping_it_stops_them() {
        let mut agents = Agents::new();
        let lead = agents.thread().await;
        let child = agents.spawned_by(&lead).await;
        let grandchild = agents.spawned_by(&child).await;
        let other = agents.thread().await;
        let mut working = agents.start(&grandchild).await;
        let mut apart = agents.start(&other).await;

        let spawned = agents.json(Request::ListSpawnedThreads { thread_id: lead.clone() }).await;
        assert_eq!(spawned.as_array().unwrap().len(), 1);
        assert_eq!(spawned[0]["thread_id"], child.as_str());
        assert_eq!(spawned[0]["spawned"][0]["thread_id"], grandchild.as_str());
        assert_eq!(spawned[0]["spawned"][0]["status"], "running");
        let outcome = agents.json(Request::ThreadOutcome { thread_id: child.clone(), from: None }).await;
        assert_eq!(outcome["spawned_by"], lead.as_str());

        agents.core.handle(Request::Interrupt { thread_id: lead, send_held: false }).await.unwrap();
        assert!(matches!(next(&mut working.commands).await, SessionCommand::Interrupt));
        assert!(left_alone(&mut apart.commands).await);
    }

    #[tokio::test]
    async fn only_a_new_thread_is_given_the_one_that_started_it() {
        let mut agents = Agents::new();
        let lead = agents.thread().await;
        let started = agents.thread().await;
        let _session = agents.start(&started).await;
        let given = |thread_id: &ThreadId, parent: &ThreadId| Request::SetThreadParent { thread_id: thread_id.clone(), parent: parent.clone() };
        assert_eq!(agents.core.handle(given(&started, &lead)).await.unwrap_err().code, ErrorCode::Conflict);
        assert_eq!(agents.core.handle(given(&lead, &lead)).await.unwrap_err().code, ErrorCode::NotFound);
        assert_eq!(agents.core.handle(given(&lead, &ThreadId::new())).await.unwrap_err().code, ErrorCode::NotFound);
        let child = agents.spawned_by(&lead).await;
        assert_eq!(agents.core.handle(given(&child, &started)).await.unwrap_err().code, ErrorCode::Conflict);
    }

    #[tokio::test]
    async fn a_result_belongs_to_the_turn_it_was_reported_in() {
        let mut agents = Agents::new();
        let id = agents.thread().await;
        let report = Request::ReportResult {
            thread_id: id.clone(),
            result: TaskResult { outcome: TaskOutcome::Done, summary: "Added the filter".into(), commits: vec!["abc123".into()], checks: vec![], open: vec![] },
        };
        assert_eq!(agents.core.handle(report.clone()).await.unwrap_err().code, ErrorCode::Conflict);
        let mut session = agents.start(&id).await;
        agents.core.handle(report).await.unwrap();
        session.emit(HarnessEvent::TurnCompleted { status: TurnStatus::Completed, usage: None, error: None });
        let outcome = || agents.json(Request::ThreadOutcome { thread_id: id.clone(), from: None });
        while outcome().await["status"] != "idle" {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        assert_eq!(outcome().await["result"]["outcome"], "done");
        assert_eq!(outcome().await["result"]["commits"][0], "abc123");

        agents.core.handle(Request::SendMessage { thread_id: id.clone(), text: "more".into(), attachments: vec![] }).await.unwrap();
        while !matches!(next(&mut session.commands).await, SessionCommand::StartTurn(_)) {}
        assert!(outcome().await["result"].is_null());
    }
}
