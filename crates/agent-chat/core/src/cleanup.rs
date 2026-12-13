//! Cleaning up worktrees whose work is already in their base branch. In
//! Agentloft (`crates/loft-core/src/cleanup.rs`) a turn's end checks whether
//! a worktree thread's work landed. The chat makes no worktrees, so there is
//! nothing to check; `thread.rs` calls this as it does there.

use crate::Core;
use loft_protocol::Thread;
use std::sync::Arc;

/// A turn ended: in Agentloft, did the agent's work land? The chat's threads
/// work in their project's folder, never in a worktree of their own.
pub(crate) fn turn_ended(_core: &Arc<Core>, _thread: &Thread) {}
