//! What a click or a key does in the chat.

use agent_chat_model::choice::Pick;
use agent_chat_model::limits::EarlyReset;
use loft_protocol::{DecisionKind, HarnessId, ItemId, MessageId, ThreadId, TurnId, WorkIn};
use ratatui::layout::Position;

/// What a list open over the conversation chooses.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PopupOf {
    Threads,
    Model,
    Effort,
    Mode,
    /// Where a thread works.
    Place,
    /// The worktrees it may work in.
    Worktrees,
    /// The branches it may work on.
    Branches,
    /// What the thread published and changed, its subagents and the threads it started.
    Artifacts,
    /// The agent of a thread that goes on from this one, as of the end of a turn.
    Fork(Option<TurnId>),
    /// What the thread has used, and the limits of its agent's plan.
    Usage,
    /// Whether this early reset of the plan's limits is used now.
    ResetLimits(EarlyReset),
    /// Whether the files go back to what they were before the turn.
    Revert(TurnId),
}

#[derive(Clone, Debug, PartialEq)]
pub enum Action {
    /// What is there only keeps the click from what is under it.
    Nothing,
    /// Fold or unfold the part of the conversation with this key; `true` for one that is
    /// unfolded until the user folds it.
    Toggle(String, bool),
    /// Unfold the subagent, asking for what it did.
    ToggleAgent(ItemId),
    /// Show the subagent where the conversation has it, unfolded.
    ShowAgent(ItemId),
    /// Show the row of the conversation.
    ScrollTo(usize),
    ToEnd,
    OpenFile(String),
    OpenArtifact(String),
    ShowChanges,
    Copy(String),
    Open(PopupOf),
    /// Close the list open over the conversation.
    Dismiss,
    /// List more of the closed threads.
    LoadMore,
    SelectThread(ThreadId),
    /// Show the thread in the chat of its project.
    OpenThread(ThreadId),
    /// Make the closed thread shown active again.
    Reopen,
    CloseThread(ThreadId),
    CloseIdle,
    /// Open the menu of the thread at this place of the screen.
    ShowThreadMenu(ThreadId, Position),
    NewThread,
    Pick(Pick),
    /// Have the thread run with this model of another agent.
    PickModelOf(HarnessId, String),
    WorkIn(WorkIn),
    /// Have the thread work on this branch; `None` for a new one of its worktree's own.
    SetBranch(Option<String>),
    /// Have the thread go on where it works, at this revision, after another choice failed.
    ConfirmWorkspace(u64),
    Fork(HarnessId, Option<TurnId>),
    Retry(TurnId),
    Revert(TurnId),
    StopAgent(ItemId),
    /// Stop what the agent left running in the background, by its id.
    StopTask(String),
    SendQueued(u64),
    EditQueued(u64),
    Dequeue(u64),
    /// Send a message the host refused, or may not have, again.
    SendAgain(MessageId),
    /// Take a message that was not sent back into the composer.
    EditUnsent(MessageId),
    DropUnsent(MessageId),
    /// Whether the thread goes on by itself when its usage limit resets.
    ResumeAtReset(bool),
    Send,
    Stop,
    /// Take the file out of the message.
    Detach(usize),
    /// Complete what is typed with this row of what was found.
    Complete(usize),
    /// Answer what the agent asks.
    Decide(DecisionKind),
    /// Pick this option of the question shown.
    PickOption(usize),
    /// Type an answer to the question shown, or what to change in the plan.
    TypeAnswer,
    ShowQuestion(usize),
    Compose,
    ReconnectAgent,
    /// Use this early reset of the plan's limits.
    ResetLimits(EarlyReset),
    /// Connect to the host now.
    Reconnect,
}
