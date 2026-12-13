// Taken from Agentloft (https://github.com/agentloft/agentloft, Apache-2.0) at 3a35dcf:
// crates/loft-core/src/pull_requests.rs, and changed: only what `thread.rs` calls is kept.

//! A thread's pull request. Agentloft follows it with `gh pr view` while it
//! is open; the chat makes no branches of its own, so it follows none.
//! `thread.rs` calls this as it does there.

use crate::{Core, CoreResult};
use loft_protocol::{Event, PullRequest, Response, Thread, ThreadStatus};
use std::sync::Arc;

/// A turn ended: in Agentloft, look for a pull request on the thread's
/// branch. The chat's threads work on no branch of their own.
pub(crate) fn turn_ended(_core: &Arc<Core>, _thread: &Thread) {}

/// The thread's actor takes what GitHub said (`ThreadCmd::SetPullRequest`).
/// Saved only when something changed, and without touching `updated_at_ms`:
/// a check that finished mustn't re-sort the sidebar.
pub(crate) fn apply(core: &Core, thread: &mut Thread, pr: PullRequest) -> CoreResult<Response> {
    let same = thread
        .pull_request
        .as_ref()
        .is_some_and(|known| known.same_as(&pr));
    if same || thread.status == ThreadStatus::Archived {
        return Ok(Response::Ok);
    }
    thread.pull_request = Some(pr);
    core.commit(vec![Event::ThreadUpdated {
        thread: thread.clone(),
    }])
    .map(|_| Response::Ok)
}
