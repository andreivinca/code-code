// Taken from Agentloft (https://github.com/agentloft/agentloft, Apache-2.0) at 2413b70: crates/loft-protocol/src/model.rs, and changed: a turn's outline also carries its work (`TurnOutline::work`); a thread keeps who started it (`Thread::role`), the IDE workspace code-code bound it to (`Thread::ide_binding`) where its worktree starts (`Thread::checkout_origin`) and how often where it works changed (`Thread::workspace_revision`), the branch its agent last saw (`Thread::seen_branch`), the folder of the checkout it works in (`Thread::checkout_folder`), and whether it is an IDE project's (`Thread::belongs_to_project`) or for the side questions of another (`ThreadParent::aside`); a thread tells which threads its agent waits for (`Thread::waits_for_threads`); a turn keeps what its agent reported of its task (`Turn::result`); a user's message keeps the name its client gave it (`QueuedMessage::message_id`), sent as a `Delivery` says; where a thread is asked to work (`WorkIn`); a repository's worktrees a thread may move to (`GitWorktree`) and its branches (`ThreadBranch`). Clients are sent a tool's output cut (`ItemBody::clip_output`, 820d8f6e), and questions asked without stopping are told apart (`is_async_question`, 3f5012ba). The app's own slash commands are in `agent_chat_model::commands`, and Codex's list only those it does.
//! Domain model shared over the wire (PLAN §1.4).

use crate::ids::*;
use crate::test_runs::{TestRun, ThreadTests};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct Project {
    pub id: ProjectId,
    pub name: String,
    pub root_path: String,
    pub created_at_ms: i64,
    /// What new threads in this project start with (unset = the global
    /// defaults).
    #[serde(default, skip_serializing_if = "ProjectDefaults::is_empty")]
    pub defaults: ProjectDefaults,
    /// An image chosen as its icon (else its favicon, else initials).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub icon: Option<String>,
}

/// A project's own defaults for new threads.
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
pub struct ProjectDefaults {
    /// The agent new threads use.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub agent: Option<HarnessId>,
    /// Its model (for `agent`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub model: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub effort: Option<String>,
    /// `Some(true)`: a new worktree each; `Some(false)`: the checkout.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub worktree: Option<bool>,
}

impl ProjectDefaults {
    pub fn is_empty(&self) -> bool {
        *self == Self::default()
    }
}

/// A thread whose conversation mentions what was searched for.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct SearchHit {
    pub thread_id: ThreadId,
    /// The first message that matches.
    pub item_id: ItemId,
    /// Whether it was the user's message (else the agent's).
    pub from_user: bool,
    /// A line of that message around the match.
    pub snippet: String,
    /// Byte range of the match within `snippet`.
    pub start: usize,
    pub end: usize,
    /// How many messages in the thread match.
    pub count: u32,
}

/// A slash command the agent accepts.
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
pub struct SlashCommandInfo {
    pub name: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub description: String,
    /// What to type after it, e.g. `<model>`.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub argument_hint: String,
    /// One of the agent's own commands (vs. a skill or plugin).
    #[serde(default)]
    pub builtin: bool,
    /// What picking it puts in the composer when not `/name` (e.g. a
    /// Codex skill's `$name`).
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub insert: String,
}

/// The commands Agentloft runs for Codex (through its app-server); its skills come on top, once its session reports them.
pub fn codex_builtin_commands() -> Vec<SlashCommandInfo> {
    let c = |name: &str, hint: &str, description: &str| SlashCommandInfo {
        name: name.into(),
        description: description.into(),
        argument_hint: hint.into(),
        builtin: true,
        insert: String::new(),
    };
    vec![
        c(
            "review",
            "[instructions]",
            "Review the uncommitted changes (or follow your instructions)",
        ),
        c(
            "compact",
            "",
            "Free up context by summarizing the conversation so far",
        ),
        c(
            "goal",
            "[objective | pause | resume | clear]",
            "Set a goal Codex keeps working toward until it is done (no argument: show it)",
        ),
        c(
            "init",
            "",
            "Create an AGENTS.md with instructions for this repository",
        ),
    ]
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct Thread {
    pub id: ThreadId,
    /// Host time of the last opening or message, zero when closed. Older threads have
    /// no shared state until a client first opens, closes or writes in them.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub active_at_ms: Option<i64>,
    /// The other threads the host closed in the same change when it last closed this one:
    /// those above and under it. Each has an event of its own, which may come later.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub closed_with: Vec<ThreadId>,
    pub project_id: ProjectId,
    pub title: String,
    pub harness: HarnessId,
    /// Working directory the agent runs in (repo root or worktree).
    pub cwd: String,
    pub model: Option<String>,
    /// `None` = the harness's own default (decided; PLAN §2.7).
    pub permission_mode: Option<PermissionMode>,
    /// Reasoning effort (`low` … `max`); `None` = the model's default.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub effort: Option<String>,
    /// Provider session id (Claude session UUID, Codex thread id, …).
    pub native_session_id: Option<String>,
    pub status: ThreadStatus,
    pub created_at_ms: i64,
    pub updated_at_ms: i64,
    /// Where the agent works: the project checkout or its own worktree.
    #[serde(default)]
    pub workspace: ThreadWorkspace,
    /// Set on forks: the thread this one was forked from.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub parent: Option<ThreadParent>,
    /// Slash commands the agent reported (composer completions).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub slash_commands: Vec<String>,
    /// The same commands with what they do, when the agent says so.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub command_info: Vec<SlashCommandInfo>,
    /// When the first message was sent. Unstarted threads stay out of the
    /// sidebar unless they hold a draft.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub started_at_ms: Option<i64>,
    /// Unsent composer text, kept across restarts.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub draft: Option<String>,
    /// Background work the agent started that hasn't finished (what each
    /// is): with no turn running, the thread is waiting on these.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub waiting_on: Vec<String>,
    /// All the agent left running in the background, also what it does not
    /// wait for. A host from before it only tells `waiting_on`.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub background_tasks: Vec<BackgroundTask>,
    /// The titles of the threads, of this machine and of others, whose work its agent is
    /// woken for once it is done (`Request::SetWaitedThreads`).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub waits_for_threads: Vec<String>,
    /// The last turn was stopped by the agent's usage limit. Gone when the
    /// next turn starts.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub limit: Option<LimitStop>,
    /// Started by this automation (one of its runs).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub automation_id: Option<AutomationId>,
    /// The pull request for its branch, as GitHub last described it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pull_request: Option<PullRequest>,
    /// Everything on its worktree's branch is in the base branch (merged
    /// back, or its pull request merged) and nothing is left uncommitted:
    /// the worktree can be cleaned up without losing anything.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub landed: bool,
    /// The agent's guess at the user's next message, offered in the empty
    /// composer. Gone when the next turn starts.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub suggestion: Option<String>,
    /// The agent handed the person one of its browser tabs and waits for
    /// them there (`browser_handoff`, ADR-0017 §9): what for. The thread is
    /// `WaitingApproval` meanwhile. Cleared when the daemon starts.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub handover: Option<String>,
    /// Native session state remembered per harness across mid-thread
    /// cross-harness handoffs. The active harness's session id is also
    /// mirrored in `native_session_id`.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub harness_sessions: BTreeMap<String, HarnessSessionState>,
    /// Who started it: a machine's Lead, or a project's chat. `None` for a thread
    /// made before the host kept it, which says nothing of who started it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub role: Option<ChatRole>,
    /// The IDE workspace code-code bound it to when it made it. `None` for a
    /// thread made before (it works in its project's folder) and for the Lead's.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ide_binding: Option<IdeBinding>,
    /// Where its worktree starts, pinned when it was made; kept when it switches
    /// to the project checkout before its first message, to switch back.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub checkout_origin: Option<CheckoutOrigin>,
    /// Counts the changes of where the thread works (its folder, its workspace, its
    /// binding's choice), and of nothing else: a client that saw one revision asks for
    /// a change, or sends the first message, as of it, and the host refuses when the
    /// thread moved since. A thread bound to a workspace starts at 1; 0 for threads
    /// made before the host counted.
    #[serde(default)]
    pub workspace_revision: u64,
    /// A successful private checkout was recorded, even if the draft has since left it.
    #[serde(default)]
    pub private_created: bool,
    /// The branch of the checkout it works in when its agent last started a turn
    /// there; its agent is told at its next turn when another thread, the IDE or Git
    /// switched it since. `None` outside Git and before its first turn.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub seen_branch: Option<String>,
    /// The user's messages taken out of its queue unsent, by the names their clients gave
    /// them: one sent again is not taken for a new one.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub dropped_messages: Vec<MessageId>,
    /// Set on a thread for the test runs of another (`Request::OpenTests`): how they stand.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tests: Option<ThreadTests>,
}

/// Who started a thread, which decides what its agent is told.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum ChatRole {
    /// The Lead of a machine, which coordinates the work of its projects.
    Lead,
    /// A project's chat, whose agent works in the project.
    Project,
}

/// The IDE workspace of a project a thread works in, as code-code chose it when
/// it made the thread: the project, the plugin's choice and its settings. Plain
/// fields, which code-code reads; the host checks what it acts on.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct IdeBinding {
    /// What code-code opened as the project (a project file or a folder), in this
    /// machine's spelling: the original, even for a thread in a worktree.
    pub project_path: String,
    /// The kind of project: its plugin's (`dotnet`), or `folder`.
    pub project_kind: String,
    /// The id of the plugin's choice (`local`, `worktree`, `session`).
    pub choice: String,
    /// How code-code gives the thread its workspace: `reuse_original`,
    /// `mapped_checkout` or `new_instance`.
    pub provisioning: String,
    /// What the plugin keeps of the choice's settings; never a secret.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub settings: Option<BindingSettings>,
    /// What the workspace is called where threads are listed, when the choice's
    /// name does not say enough.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub label: Option<String>,
    /// Whether the project is its folder's files, so Git looks there.
    #[serde(default = "files_by_default")]
    pub files: bool,
    /// The gesture that made the thread (a click on +, a tool call): asking again
    /// with it finds this thread instead of making another.
    pub request_id: String,
    /// The choice and provisioning the thread was made with, which the host keeps
    /// as they were when the thread moves: a request sent again must ask for them.
    /// Set by the host; `None` for a thread made before it kept them.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub made_as: Option<Box<MadeAs>>,
}

/// What a project's thread was first bound to (`IdeBinding::made_as`).
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct MadeAs {
    pub choice: String,
    pub provisioning: String,
}

impl IdeBinding {
    /// Whether a request to make a thread bound to `asked` asks for what made the thread
    /// bound to this, which may have moved since: the same project, choice and settings.
    pub fn made_by(&self, asked: &IdeBinding) -> bool {
        let (choice, provisioning) = match &self.made_as {
            Some(made) => (&made.choice, &made.provisioning),
            None => (&self.choice, &self.provisioning),
        };
        self.project_path == asked.project_path
            && self.project_kind == asked.project_kind
            && *choice == asked.choice
            && *provisioning == asked.provisioning
            && self.settings == asked.settings
            && self.label == asked.label
            && self.files == asked.files
    }
}

/// What a binding is when it names a Git worktree of the thread's own.
pub const MAPPED_CHECKOUT: &str = "mapped_checkout";

/// What a binding is when the thread shares the original project.
pub const REUSE_ORIGINAL: &str = "reuse_original";

/// What a binding is when the thread has a model of its own.
pub const NEW_INSTANCE: &str = "new_instance";

/// The choice of a Git project's thread that works in the project's own folder.
pub const LOCAL_CHOICE: &str = "local";

/// The choice of a Git project's thread that works in a worktree of its own.
pub const WORKTREE_CHOICE: &str = "worktree";

/// The prefix of the branch of a thread's own worktree: `code-code/<name>`.
pub const WORKTREE_BRANCH_PREFIX: &str = "code-code/";

fn files_by_default() -> bool {
    true
}

/// A plugin's settings for a thread: opaque, read by the plugin by their version.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct BindingSettings {
    pub version: u32,
    pub value: String,
}

/// Where a thread's worktree starts, as the original checkout was when the
/// thread was made; paths in this machine's spelling.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct CheckoutOrigin {
    /// The branch checked out in the original then.
    pub base_branch: String,
    /// The original checkout's top folder.
    pub repo_root: String,
    /// The repository's common Git folder, which a worktree of it shares.
    pub common_dir: String,
    /// The project's folder relative to `repo_root`; empty for the top folder.
    #[serde(default)]
    pub relative_path: String,
    /// The name of the project file in that folder, for a project opened as a file
    /// (`Shop.slnx`); `None` for a project that is the folder itself, and for a thread
    /// pinned before the host kept it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub project_file: Option<String>,
    /// The commit `base_branch` was at: the worktree starts there, wherever the
    /// branch went since.
    pub base_oid: String,
    /// The worktree's name, reserved when the thread was made: its folder's and
    /// its branch's.
    pub worktree_name: String,
    /// A branch of the repository the worktree is made on, chosen before it is
    /// made, in place of a new one of its own from `base_oid`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub worktree_branch: Option<String>,
}

impl CheckoutOrigin {
    /// The branch the worktree is made on: the one chosen, else its own.
    pub fn branch(&self) -> String {
        self.worktree_branch
            .clone()
            .unwrap_or_else(|| self.own_branch())
    }

    /// The branch of the worktree's own, made with it: `code-code/<name>`.
    pub fn own_branch(&self) -> String {
        format!("{WORKTREE_BRANCH_PREFIX}{}", self.worktree_name)
    }
}

/// Per-harness session state kept across cross-harness handoffs.
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
pub struct HarnessSessionState {
    /// Provider's native session id for this harness on this thread.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub native_session_id: Option<String>,
    /// Highest turn ordinal whose conversation has been delivered to
    /// (or produced by) this harness session.
    #[serde(default)]
    pub last_seen_ordinal: u32,
    /// Model last used by this harness on this thread.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub model: Option<String>,
    /// Effort last used by this harness on this thread.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub effort: Option<String>,
}

/// A chat releases a thread after one day without activity.
pub const IDLE_CLOSE_MS: i64 = 24 * 60 * 60 * 1000;

/// Work an agent started that goes on beside its turns.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BackgroundTask {
    /// Names it in [`crate::Request::StopBackgroundTask`].
    pub id: String,
    /// What it is, for people: its description, or the command it runs.
    pub title: String,
    pub started_at_ms: i64,
    /// The tool call that started it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub item_id: Option<ItemId>,
    /// A subagent, whose own item shows what it does.
    #[serde(default)]
    pub subagent: bool,
    /// Whether it can be stopped by itself.
    #[serde(default)]
    pub stoppable: bool,
}

impl Thread {
    /// Shared membership, or no decision yet for a legacy thread.
    pub fn shared_activity(&self, now: i64) -> Option<bool> {
        match (self.active_at_ms, self.status) {
            (Some(0), _) | (_, ThreadStatus::Archived) => Some(false),
            (_, ThreadStatus::Running | ThreadStatus::WaitingApproval) => Some(true),
            (at, _) => at.map(|at| self.is_waiting() || now.saturating_sub(at.max(self.updated_at_ms)) < IDLE_CLOSE_MS),
        }
    }

    /// Idle, but waiting on background work it started.
    pub fn is_waiting(&self) -> bool {
        !self.waiting_on.is_empty() && matches!(self.status, ThreadStatus::Idle)
    }

    /// Idle, but its agent goes on by itself: once background work ends, or a thread it
    /// sent work to is done.
    pub fn goes_on(&self) -> bool {
        self.is_waiting() || (self.status == ThreadStatus::Idle && !self.waits_for_threads.is_empty())
    }

    /// What each thing its agent left running in the background is.
    pub fn in_background(&self) -> Vec<&str> {
        if self.background_tasks.is_empty() {
            return self.waiting_on.iter().map(String::as_str).collect();
        }
        self.background_tasks.iter().map(|task| task.title.as_str()).collect()
    }

    /// Nothing runs in the background any more.
    pub fn clear_background(&mut self) {
        self.waiting_on.clear();
        self.background_tasks.clear();
    }
}

impl Thread {
    /// Whether a message was ever sent (threads from before
    /// `started_at_ms` have a native session by then).
    pub fn is_started(&self) -> bool {
        self.started_at_ms.is_some() || self.native_session_id.is_some()
    }

    /// The thread whose side questions are asked in this one, if it is for those.
    pub fn aside_of(&self) -> Option<&ThreadId> {
        self.parent.as_ref().filter(|parent| parent.aside).map(|parent| &parent.thread_id)
    }

    /// The thread whose test runs go to this one, if it is for those.
    pub fn tests_of(&self) -> Option<&ThreadId> {
        self.parent.as_ref().filter(|_| self.tests.is_some()).map(|parent| &parent.thread_id)
    }

    /// Lead conversations and legacy conversations without a project binding.
    pub fn belongs_to_lead(&self) -> bool {
        self.ide_binding.is_none() && self.role != Some(ChatRole::Project)
    }

    /// Listing, selecting the latest and addressing a thread by ID use one scope.
    /// A remembered ID in another folder still has to belong to this chat.
    pub fn belongs_to_chat(&self, folder: &ProjectId, owner: Option<&str>, elsewhere: &[String]) -> bool {
        let belongs = match owner {
            Some(owner) => self.belongs_to_project(owner),
            None => self.belongs_to_lead(),
        };
        belongs && (self.project_id == *folder || elsewhere.contains(&self.id.0))
    }

    /// Whether it is listed among the threads of the IDE project `owner`: bound to it,
    /// whatever kind the project was then (a plugin may have come to know its folder
    /// since), or bound to none (every project of its folder shares those), and not the
    /// Lead's.
    pub fn belongs_to_project(&self, owner: &str) -> bool {
        match &self.ide_binding {
            Some(binding) => binding.project_path == owner,
            None => self.role != Some(ChatRole::Lead),
        }
    }

    /// The folder of the checkout it works in, once there is one: its project's, or a
    /// worktree; `None` while its worktree is not made, or once it was removed.
    pub fn checkout_folder(&self) -> Option<&str> {
        match &self.workspace {
            ThreadWorkspace::Local => Some(&self.cwd),
            ThreadWorkspace::Worktree { path, .. } => Some(path),
            ThreadWorkspace::NewWorktree { .. } | ThreadWorkspace::Released { .. } => None,
        }
    }

    /// The draft, if it has anything in it.
    pub fn draft_text(&self) -> Option<&str> {
        self.draft.as_deref().filter(|d| !d.trim().is_empty())
    }

    /// A copy without the agent's commands, for whoever lists or labels
    /// threads. The commands are most of a thread (a hundred or so, each
    /// with a description: tens of kilobytes), and a list drawn on every
    /// frame has no use for them.
    pub fn without_commands(&self) -> Thread {
        // Every field by name: a new one is a compile error here, not a
        // value that goes missing from the copy.
        let Thread {
            id,
            active_at_ms,
            closed_with,
            project_id,
            title,
            harness,
            cwd,
            model,
            permission_mode,
            effort,
            native_session_id,
            status,
            created_at_ms,
            updated_at_ms,
            workspace,
            parent,
            slash_commands: _,
            command_info: _,
            started_at_ms,
            draft,
            waiting_on,
            waits_for_threads,
            background_tasks,
            limit,
            automation_id,
            pull_request,
            landed,
            suggestion,
            handover,
            harness_sessions,
            role,
            ide_binding,
            checkout_origin,
            workspace_revision,
            private_created,
            seen_branch,
            dropped_messages,
            tests,
        } = self;
        Thread {
            id: id.clone(),
            active_at_ms: *active_at_ms,
            closed_with: closed_with.clone(),
            project_id: project_id.clone(),
            title: title.clone(),
            harness: harness.clone(),
            cwd: cwd.clone(),
            model: model.clone(),
            permission_mode: *permission_mode,
            effort: effort.clone(),
            native_session_id: native_session_id.clone(),
            status: *status,
            created_at_ms: *created_at_ms,
            updated_at_ms: *updated_at_ms,
            workspace: workspace.clone(),
            parent: parent.clone(),
            slash_commands: Vec::new(),
            command_info: Vec::new(),
            started_at_ms: *started_at_ms,
            draft: draft.clone(),
            waiting_on: waiting_on.clone(),
            waits_for_threads: waits_for_threads.clone(),
            background_tasks: background_tasks.clone(),
            limit: *limit,
            automation_id: automation_id.clone(),
            pull_request: pull_request.clone(),
            landed: *landed,
            suggestion: suggestion.clone(),
            handover: handover.clone(),
            harness_sessions: harness_sessions.clone(),
            role: *role,
            ide_binding: ide_binding.clone(),
            checkout_origin: checkout_origin.clone(),
            workspace_revision: *workspace_revision,
            private_created: *private_created,
            seen_branch: seen_branch.clone(),
            dropped_messages: dropped_messages.clone(),
            tests: tests.clone(),
        }
    }
}

/// A thread's pull request (kept small: a thread is logged whole on every
/// change).
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct PullRequest {
    pub number: u64,
    pub url: String,
    pub title: String,
    pub state: PullRequestState,
    /// How its checks stand (all zero: none reported).
    #[serde(default, skip_serializing_if = "PullRequestChecks::is_empty")]
    pub checks: PullRequestChecks,
    /// What reviewers decided, when the repository asks for reviews or
    /// someone has reviewed.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub review: Option<ReviewDecision>,
    /// The commit its branch was at on GitHub (what a merge took).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub head: Option<String>,
    /// When GitHub last said something new about it. A look that finds it
    /// unchanged is not recorded.
    #[serde(default)]
    pub refreshed_at_ms: i64,
}

impl PullRequest {
    /// Still open (a draft is): its checks and reviews can change.
    pub fn is_open(&self) -> bool {
        matches!(self.state, PullRequestState::Open | PullRequestState::Draft)
    }

    /// The same pull request in the same state, whenever each was fetched.
    pub fn same_as(&self, other: &PullRequest) -> bool {
        // Every field by name: a new one must be compared (or left out) here.
        let PullRequest {
            number,
            url,
            title,
            state,
            checks,
            review,
            head,
            refreshed_at_ms: _,
        } = self;
        *number == other.number
            && *url == other.url
            && *title == other.title
            && *state == other.state
            && *checks == other.checks
            && *review == other.review
            && *head == other.head
    }
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum PullRequestState {
    Open,
    Draft,
    Merged,
    Closed,
}

/// A pull request's checks, counted by how each stands. Skipped checks are
/// left out.
#[derive(Debug, Clone, Copy, Default, Serialize, Deserialize, PartialEq, Eq)]
pub struct PullRequestChecks {
    #[serde(default, skip_serializing_if = "is_zero")]
    pub passing: u32,
    #[serde(default, skip_serializing_if = "is_zero")]
    pub failing: u32,
    /// Queued or running.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub pending: u32,
}

fn is_zero(n: &u32) -> bool {
    *n == 0
}

impl PullRequestChecks {
    pub fn is_empty(&self) -> bool {
        *self == Self::default()
    }

    /// All of them in one word: failing if any failed, else running if any
    /// is still going, else passing. `None`: there are no checks.
    pub fn rollup(&self) -> Option<ChecksState> {
        if self.failing > 0 {
            Some(ChecksState::Failing)
        } else if self.pending > 0 {
            Some(ChecksState::Pending)
        } else if self.passing > 0 {
            Some(ChecksState::Passing)
        } else {
            None
        }
    }

    /// "3 passing, 1 failing, 2 running" (`None`: there are no checks).
    pub fn summary(&self) -> Option<String> {
        let parts: Vec<String> = [
            (self.passing, "passing"),
            (self.failing, "failing"),
            (self.pending, "running"),
        ]
        .into_iter()
        .filter(|(n, _)| *n > 0)
        .map(|(n, what)| format!("{n} {what}"))
        .collect();
        (!parts.is_empty()).then(|| parts.join(", "))
    }
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum ChecksState {
    Passing,
    Failing,
    Pending,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum ReviewDecision {
    Approved,
    ChangesRequested,
    ReviewRequired,
}

/// A turn the agent's usage limit stopped (`Thread::limit`).
#[derive(Debug, Clone, Copy, Default, Serialize, Deserialize, PartialEq, Eq)]
pub struct LimitStop {
    /// When the limit resets, if the agent said.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub resets_at_ms: Option<i64>,
    /// Carry on by itself when it resets (`Request::ResumeAtReset`).
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub resume: bool,
}

/// A message waiting in a thread's queue: sent, in order, as each turn
/// completes. The daemon holds it, so it outlives the window that typed it.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct QueuedMessage {
    /// Stays the same while others are sent or moved around it.
    pub id: u64,
    pub text: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub attachments: Vec<AttachmentRef>,
    pub queued_at_ms: i64,
    /// What the client that sent it named it (`Request::DeliverMessage`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub message_id: Option<MessageId>,
}

/// How a message of the user's goes to the agent (`Request::DeliverMessage`). None is
/// refused for what the agent does by the time it arrives.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum Delivery {
    /// As the next turn; in the queue while one runs.
    NextTurn,
    /// In the queue; as the next turn when none runs and nothing waits.
    Queue,
    /// Into the running turn; in the queue when the agent takes none there, and as the next
    /// turn when none runs.
    Steer,
}

/// Where a fork came from (ADR-0011).
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct ThreadParent {
    pub thread_id: ThreadId,
    /// The parent's last turn at the fork point.
    #[serde(default)]
    pub turn_id: Option<TurnId>,
    pub kind: ForkKind,
    /// Shown as a thread of its own in the sidebar, not under its parent
    /// (still linked: who started it can follow it).
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub detached: bool,
    /// The user asks their side questions about the parent in it
    /// (`Request::OpenAside`): a parent has one.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub aside: bool,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum ForkKind {
    /// The provider's own fork: the full conversation carries over.
    Native,
    /// A different provider: the new thread starts from a handoff digest.
    Handoff,
    /// Started by another thread's agent (orchestration): a fresh
    /// conversation with its own prompt.
    Spawned,
}

/// An attachment stored by the daemon (`~/.agentloft/attachments`).
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct AttachmentRef {
    pub name: String,
    pub mime: String,
    pub path: String,
}

/// The image types agents take as pictures; any other attachment is a file
/// the agent reads from its path.
pub const IMAGE_MIMES: [&str; 4] = ["image/png", "image/jpeg", "image/gif", "image/webp"];

impl AttachmentRef {
    /// A picture the agent sees, not a file it reads.
    pub fn is_image(&self) -> bool {
        IMAGE_MIMES.contains(&self.mime.as_str())
    }
}

/// A thread's workspace (ADR-0008, PLAN §5.2).
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum ThreadWorkspace {
    /// The project checkout itself.
    #[default]
    Local,
    /// A worktree is created when the first message is sent, on a branch
    /// named after it, starting from `base` (default: the main branch).
    NewWorktree {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        base: Option<WorktreeBase>,
    },
    /// A git worktree on its own `agentloft/<slug>` branch.
    Worktree {
        path: String,
        branch: String,
        /// Branch (or commit) it was created from; merge-back target.
        base: String,
    },
    /// Its worktree was cleaned up once its work was in `base`. The next
    /// message makes a new one at `path` (so the agent's session, kept per
    /// folder, carries on) on a new branch from `base`.
    Released {
        path: String,
        /// The branch it had.
        branch: String,
        base: String,
        /// Where that branch was when it was deleted (`None`: it was kept),
        /// to bring it back.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        tip: Option<String>,
    },
}

/// Where a new worktree starts: a branch, as the local copy has it or (with
/// `remote`) as fetched from that remote.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct WorktreeBase {
    pub branch: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub remote: Option<String>,
}

/// A worktree folder or an Agentloft branch that no active thread works
/// in (`WorktreeLeftovers`).
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct WorktreeLeftover {
    pub project_id: ProjectId,
    /// The worktree's folder, if it still has one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub path: Option<String>,
    /// Its branch (`agentloft/<slug>`), if it has one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub branch: Option<String>,
    /// The archived thread it belongs to, if any.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub thread_id: Option<ThreadId>,
    /// Everything on it is in the main branch (and the folder, if any, has
    /// nothing uncommitted): removing it loses nothing.
    pub landed: bool,
    /// Commits on the branch that the main branch doesn't have.
    #[serde(default)]
    pub ahead: u32,
    /// Uncommitted changes in the folder.
    #[serde(default)]
    pub dirty: bool,
}

/// A worktree of a repository, on a branch, that a thread may work in
/// (`ListThreadWorktrees`).
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct GitWorktree {
    /// The worktree's folder.
    pub path: String,
    /// The branch checked out in it.
    pub branch: String,
    /// The commit it is at.
    pub head: String,
}

/// Where a thread made with its project's commit pinned works, chosen before its first
/// message (`ChooseThreadWorkspace`).
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum WorkIn {
    /// The project's checkout.
    Local,
    /// A worktree of its own, made from the pinned commit on a new branch of its own,
    /// or on `branch`, a branch of the repository checked out nowhere.
    NewWorktree {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        branch: Option<String>,
    },
    /// The worktree of the project's repository made before at `path`, on the branch
    /// it has (`ListThreadWorktrees`).
    Existing { path: String },
}

/// A branch of a repository, for a thread to work on (`ListThreadBranches`).
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct ThreadBranch {
    pub name: String,
    /// The folder of the checkout it is checked out in, if any: one at a time.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub checked_out_in: Option<String>,
}

/// A repository's branches (`ListBranches`).
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
pub struct BranchList {
    /// Local branches, most recently committed first.
    pub local: Vec<String>,
    /// Remote-tracking branches, most recent first.
    pub remote: Vec<RemoteBranch>,
    /// The main branch (`origin/HEAD`, else `main`/`master`).
    #[serde(default)]
    pub default_branch: Option<String>,
    #[serde(default)]
    pub current: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct RemoteBranch {
    pub remote: String,
    pub branch: String,
}

impl ThreadWorkspace {
    pub fn is_new_worktree(&self) -> bool {
        matches!(self, ThreadWorkspace::NewWorktree { .. })
    }

    pub fn branch(&self) -> Option<&str> {
        match self {
            ThreadWorkspace::Worktree { branch, .. } => Some(branch),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum ThreadStatus {
    Idle,
    Running,
    WaitingApproval,
    Error,
    Archived,
}

/// Agentloft's canonical permission modes (PLAN §2.7).
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "kebab-case")]
pub enum PermissionMode {
    ReadOnly,
    AskAll,
    AcceptEdits,
    Auto,
    FullAccess,
}

/// A present null means the agent's default. Older hosts omit the field
/// entirely, so only a missing field should deserialize to outer None.
fn turn_permissions<'de, D: serde::Deserializer<'de>>(deserializer: D) -> Result<Option<Option<PermissionMode>>, D::Error> {
    Option::<PermissionMode>::deserialize(deserializer).map(Some)
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct Turn {
    pub id: TurnId,
    pub thread_id: ThreadId,
    pub ordinal: u32,
    pub status: TurnStatus,
    pub started_at_ms: i64,
    pub ended_at_ms: Option<i64>,
    pub usage: Option<Usage>,
    pub error: Option<String>,
    /// Git checkpoint commits captured before/after the turn (ADR-0008).
    #[serde(default)]
    pub checkpoint_before: Option<String>,
    #[serde(default)]
    pub checkpoint_after: Option<String>,
    /// The agent's own marker for the end of this turn (Claude's last
    /// assistant message uuid, Codex's turn id), to fork from it natively.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub native_turn: Option<String>,
    /// The files the turn changed (between its checkpoints), worked out
    /// once when it ends; older turns get it the first time it's asked for.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub changes: Option<Vec<crate::DiffFileStat>>,
    /// How full the agent's context was at its latest step in this turn.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub context: Option<ContextUse>,
    /// Permissions at turn start. None means unknown, Some(None) means default.
    #[serde(default, deserialize_with = "turn_permissions", skip_serializing_if = "Option::is_none")]
    pub permission_mode: Option<Option<PermissionMode>>,
    /// The model that ran the turn, as the agent named it (older turns
    /// don't have it).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub model: Option<String>,
    /// The reasoning effort the turn ran with, as the agent said it, also when the thread
    /// leaves it to the agent (`None` when it didn't say, and for older turns).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub effort: Option<String>,
    /// The harness that ran the turn (older turns don't have it; fall back
    /// to the thread's harness).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub harness: Option<HarnessId>,
    /// What the agent reported of its task (`Request::ReportResult`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub result: Option<crate::TaskResult>,
}

/// Tokens in the agent's context, and the most it holds when it says.
#[derive(Debug, Clone, Copy, Default, Serialize, Deserialize, PartialEq, Eq)]
pub struct ContextUse {
    pub tokens: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub window: Option<u64>,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum TurnStatus {
    Running,
    Completed,
    Interrupted,
    Failed,
}

impl TurnStatus {
    pub fn is_terminal(self) -> bool {
        !matches!(self, TurnStatus::Running)
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct Usage {
    pub input_tokens: u64,
    pub output_tokens: u64,
    pub cache_read_tokens: u64,
    pub cache_write_tokens: u64,
    pub cost_usd: Option<f64>,
    pub duration_ms: Option<u64>,
}

/// An earlier turn a thread's snapshot left out, as its outline shows it.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct TurnOutline {
    /// The message that started it, whole.
    pub message: Item,
    /// The start of the agent's last reply in it, if it replied.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub reply: String,
    /// What it did besides talking ([`crate::is_work`]), oldest first: the subagents it
    /// started, the artifacts it published and the replies that show images. Those a subagent published come with its
    /// steps.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub work: Vec<Item>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct Item {
    pub id: ItemId,
    pub thread_id: ThreadId,
    pub turn_id: Option<TurnId>,
    /// Position within the thread timeline.
    pub ordinal: u64,
    pub status: ItemStatus,
    pub body: ItemBody,
    pub updated_at_ms: i64,
    /// The subagent (Task/Agent tool call) this item belongs to, if any.
    #[serde(default)]
    pub parent_id: Option<ItemId>,
    /// When the item began (older items don't have it).
    /// A user's message: when it was written, before `updated_at_ms` if it waited in the queue.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub started_at_ms: Option<i64>,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum ItemStatus {
    InProgress,
    Completed,
    Failed,
    Declined,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum ItemBody {
    /// Inherited fork context, saved before the first turn and included
    /// with the user's first message to the agent.
    ContextSummary {
        text: String,
    },
    /// Cross-harness context handoff recorded when a thread switches
    /// harnesses mid-conversation.
    Handoff {
        from_harness: HarnessId,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        from_model: Option<String>,
        to_harness: HarnessId,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        to_model: Option<String>,
        strategy: HandoffStrategy,
        #[serde(default)]
        selected_items: u32,
        #[serde(default)]
        omitted_items: u32,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        delivery: Option<HandoffDelivery>,
        text: String,
    },
    /// Its item is in progress until the agent has it, and failed when its turn ended before.
    UserMessage {
        text: String,
        /// Images sent with the message.
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        attachments: Vec<AttachmentRef>,
        /// What the client that sent it named it (`Request::DeliverMessage`).
        #[serde(default, skip_serializing_if = "Option::is_none")]
        message_id: Option<MessageId>,
    },
    AssistantMessage {
        text: String,
    },
    Reasoning {
        text: String,
    },
    ToolCall {
        tool: String,
        tool_kind: ToolKind,
        title: String,
        input: serde_json::Value,
        output: Option<String>,
        is_error: bool,
        /// Pictures the tool answered with (an image file it read, a
        /// screenshot), stored by the daemon with the thread's attachments.
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        images: Vec<AttachmentRef>,
    },
    Notice {
        level: NoticeLevel,
        text: String,
    },
    Error {
        text: String,
    },
    /// A test run code-code made of the thread's project, in no turn.
    TestRun {
        run: TestRun,
    },
}

impl ItemBody {
    /// Mutable access to the streamed text of this item, if it has one.
    pub fn stream_text_mut(&mut self, channel: crate::DeltaChannel) -> Option<&mut String> {
        use crate::DeltaChannel::*;
        match (self, channel) {
            (ItemBody::AssistantMessage { text }, Text) => Some(text),
            (ItemBody::Reasoning { text }, Reasoning) => Some(text),
            (ItemBody::ToolCall { output, .. }, Output) => Some(output.get_or_insert_default()),
            _ => None,
        }
    }

    /// Cut a tool's output down to what clients are sent ([`OUTPUT_SENT`]).
    /// Timelines show its first lines only, while a command that prints a
    /// file as base64 makes a megabyte each time: a thread of those took
    /// minutes to open on a phone, or never did. A subagent's output is its
    /// report, shown whole in its tab, so it stays.
    pub fn clip_output(&mut self) {
        let ItemBody::ToolCall {
            tool_kind,
            output: Some(output),
            ..
        } = self
        else {
            return;
        };
        if *tool_kind == ToolKind::Subagent || output.len() <= OUTPUT_SENT {
            return;
        }
        // The note counts towards the limit: what is left is shorter than
        // what there was, so a delta that follows never seems to fit on.
        let keep = output.floor_char_boundary(OUTPUT_SENT - CUT_ROOM);
        let cut = output[keep..].lines().count().saturating_sub(1);
        output.truncate(keep);
        output.push_str(&format!("{CUT_NOTE}{cut}"));
        output.shrink_to_fit();
    }
}

/// The longest tool output a client is sent, in bytes. The daemon keeps all
/// of it (handoffs and agents reading the thread get it from there).
pub const OUTPUT_SENT: usize = 16 * 1024;
/// Ends an output that was cut, before the number of lines left out.
const CUT_NOTE: &str = "\n[output cut by code-code] lines left out: ";
/// Room for [`CUT_NOTE`] and its number.
const CUT_ROOM: usize = 80;

/// An output as a client got it: its text, and when [`ItemBody::clip_output`]
/// cut it, how many further lines there were.
pub fn split_cut_output(output: &str) -> (&str, Option<usize>) {
    output
        .rsplit_once(CUT_NOTE)
        .and_then(|(text, cut)| Some((text, Some(cut.parse().ok()?))))
        .unwrap_or((output, None))
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum HandoffStrategy {
    Full,
    Delta,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum HandoffDelivery {
    Injected,
    Inline,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum ToolKind {
    Command,
    FileChange,
    FileRead,
    Search,
    WebFetch,
    Mcp,
    Subagent,
    Todo,
    Other,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum NoticeLevel {
    Info,
    Warning,
}

/// An approval or question the harness is waiting on.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct RuntimeRequest {
    pub id: RequestId,
    pub thread_id: ThreadId,
    pub turn_id: Option<TurnId>,
    pub item_id: Option<ItemId>,
    pub kind: RequestKind,
    pub title: String,
    pub detail: serde_json::Value,
    pub options: Vec<DecisionKind>,
    pub status: RequestStatus,
    pub decision: Option<DecisionKind>,
    pub opened_at_ms: i64,
    /// What the user answered (questions) or said (a plan sent back).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reply: Option<RequestReply>,
}

impl RuntimeRequest {
    /// A question request's questions (`detail.questions`).
    pub fn questions(&self) -> Vec<Question> {
        self.detail
            .get("questions")
            .and_then(|q| serde_json::from_value(q.clone()).ok())
            .unwrap_or_default()
    }

    /// A plan request's plan, as Markdown (`detail.plan`).
    pub fn plan(&self) -> Option<&str> {
        self.detail.get("plan").and_then(|p| p.as_str())
    }

    /// A question the agent asked without stopping for the answer (Codex's
    /// `request_user_input_async`): it may stay open once its turn completed.
    pub fn is_async_question(&self) -> bool {
        self.kind == RequestKind::Question
            && self
                .detail
                .get("async")
                .and_then(serde_json::Value::as_bool)
                == Some(true)
    }
}

/// One question an agent asks (`RequestKind::Question`; the request's
/// `detail` is `{"questions": [Question…]}`).
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct Question {
    /// What the answer is keyed by when it goes back to the agent.
    pub id: String,
    /// A short label for it (a tab, a chip).
    #[serde(default)]
    pub header: String,
    pub question: String,
    #[serde(default)]
    pub options: Vec<QuestionOption>,
    /// More than one option may be picked.
    #[serde(default)]
    pub multi_select: bool,
    /// The user may type an answer of their own.
    #[serde(default)]
    pub allow_other: bool,
    /// The typed answer is a secret (hide it as it is typed).
    #[serde(default)]
    pub secret: bool,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct QuestionOption {
    pub label: String,
    #[serde(default)]
    pub description: String,
}

/// What goes back with a decision beyond allow/deny.
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct RequestReply {
    /// Answers to a question request, one per question answered.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub answers: Vec<QuestionAnswer>,
    /// Words for the agent (a plan sent back: what to change).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub message: Option<String>,
}

impl RequestReply {
    /// Format question answers as plain text for an agent that accepts replies
    /// as a user message / steer (e.g. Codex `request_user_input_async`).
    pub fn format_answers(&self, questions: &[Question]) -> String {
        let mut lines = Vec::new();
        for answer in &self.answers {
            let joined = answer
                .answers
                .iter()
                .map(|s| s.trim())
                .filter(|s| !s.is_empty())
                .collect::<Vec<_>>()
                .join(", ");
            if joined.is_empty() {
                continue;
            }
            let prompt = questions
                .iter()
                .find(|q| q.id == answer.id)
                .map(|q| q.question.trim())
                .filter(|q| !q.is_empty())
                .unwrap_or(answer.id.as_str());
            lines.push((prompt, joined));
        }
        match lines.as_slice() {
            [] => String::new(),
            [(prompt, ans)] => format!("{prompt}: {ans}"),
            many => many
                .iter()
                .map(|(prompt, ans)| format!("- {prompt}: {ans}"))
                .collect::<Vec<_>>()
                .join("\n"),
        }
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct QuestionAnswer {
    /// The question's `id`.
    pub id: String,
    /// Labels picked and/or text typed.
    pub answers: Vec<String>,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum RequestKind {
    ToolApproval,
    FileChangeApproval,
    /// The agent asks the user something (`detail.questions`).
    Question,
    /// The agent has a plan and asks to go ahead with it (`detail.plan`).
    /// Allow = approve, AllowSession = approve and accept edits, Deny =
    /// keep planning (with `RequestReply::message` as feedback).
    Plan,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum RequestStatus {
    Open,
    Resolved,
    Expired,
}

/// Canonical approval decisions (PLAN §2.7 mapping table).
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum DecisionKind {
    AllowOnce,
    AllowSession,
    Deny,
    DenyAndStop,
}

impl DecisionKind {
    pub fn label(self) -> &'static str {
        match self {
            DecisionKind::AllowOnce => "Allow",
            DecisionKind::AllowSession => "Allow for session",
            DecisionKind::Deny => "Deny",
            DecisionKind::DenyAndStop => "Deny & stop",
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ran(tool_kind: ToolKind, output: &str) -> ItemBody {
        ItemBody::ToolCall {
            tool: "Bash".into(),
            tool_kind,
            title: "run".into(),
            input: serde_json::json!({}),
            output: Some(output.into()),
            is_error: false,
            images: Vec::new(),
        }
    }

    fn clipped(tool_kind: ToolKind, output: &str) -> String {
        let mut body = ran(tool_kind, output);
        body.clip_output();
        match body {
            ItemBody::ToolCall { output, .. } => output.unwrap(),
            _ => unreachable!(),
        }
    }

    #[test]
    fn a_huge_output_is_cut_and_says_how_much_is_missing() {
        // Many lines, of characters longer than a byte.
        let long: String = (0..5000).map(|n| format!("línea ✓ {n}\n")).collect();
        let sent = clipped(ToolKind::Command, &long);
        assert!(sent.len() <= OUTPUT_SENT);
        let (text, cut) = split_cut_output(&sent);
        assert!(long.starts_with(text));
        assert_eq!(text.lines().count() + cut.unwrap(), 5000);
        // Cutting again changes nothing.
        assert_eq!(clipped(ToolKind::Command, &sent), sent);

        // One line, as base64 is.
        let sent = clipped(ToolKind::Mcp, &"A".repeat(1 << 20));
        assert!(sent.len() <= OUTPUT_SENT);
        assert_eq!(split_cut_output(&sent).1, Some(0));

        // Short ones, and a subagent's report, stay whole.
        let whole = "x".repeat(OUTPUT_SENT);
        assert_eq!(clipped(ToolKind::Command, &whole), whole);
        assert_eq!(split_cut_output(&whole), (whole.as_str(), None));
        assert_eq!(clipped(ToolKind::Subagent, &long), long);
    }
}
