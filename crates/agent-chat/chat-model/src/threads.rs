//! What a list of threads says of each.

use loft_protocol::{Thread, ThreadStatus};

/// The title a thread's row shows: an unsent draft names a new thread until it has a
/// real title.
pub fn row_title(thread: &Thread) -> &str {
    match thread.draft_text() {
        Some(draft) if !thread.is_started() && thread.title == "New thread" => {
            draft.lines().next().unwrap_or(draft).trim()
        }
        _ => &thread.title,
    }
}

/// Whether a list of a chat's threads shows `thread`: one worked in, or with a draft, that no
/// other thread started.
pub fn in_history(thread: &Thread) -> bool {
    thread.status != ThreadStatus::Archived && thread.parent.is_none() && (thread.is_started() || thread.draft_text().is_some())
}
