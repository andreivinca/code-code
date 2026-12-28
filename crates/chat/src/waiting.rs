//! Which threads wait for the user, and since when, to tell their phone of those that go
//! on waiting: a wait that ends soon was answered at the computer, or by the agent that
//! started the thread.

use std::collections::HashMap;
use std::time::{Duration, Instant};

use loft_protocol::{Thread, ThreadStatus};

/// How long a thread waits before the phone is told.
const PATIENCE: Duration = Duration::from_secs(30);

/// The threads of a machine that wait for an answer.
#[derive(Default)]
pub(crate) struct Waiting {
    /// When the phone is told of each thread; `None` once it was, or when it is not to be.
    waits: HashMap<String, Option<Instant>>,
}

impl Waiting {
    /// Note what `thread` waits for `now`. The phone is told of a wait that started before
    /// the host was listened to (`old`) no more: it may be days old.
    pub fn note(&mut self, thread: &Thread, old: bool, now: Instant) {
        if thread.status != ThreadStatus::WaitingApproval {
            return self.forget(&thread.id.to_string());
        }
        self.waits.entry(thread.id.to_string()).or_insert_with(|| (!old).then(|| now + PATIENCE));
    }

    /// `thread` is there no more.
    pub fn forget(&mut self, thread: &str) {
        self.waits.remove(thread);
    }

    /// When the phone is told next.
    pub fn next(&self) -> Option<Instant> {
        self.waits.values().flatten().min().copied()
    }

    /// The threads the phone is told of `now`, each once.
    pub fn due(&mut self, now: Instant) -> Vec<String> {
        let due = self.waits.iter_mut().filter(|(_, due)| due.is_some_and(|due| due <= now));
        due.map(|(thread, due)| {
            *due = None;
            thread.clone()
        })
        .collect()
    }
}

#[cfg(test)]
mod tests {
    use loft_protocol::{Thread, ThreadStatus};
    use serde_json::json;

    use super::*;

    /// A thread standing as `status`.
    fn thread(status: ThreadStatus) -> Thread {
        serde_json::from_value(json!({
            "id": "t1", "project_id": "p1", "title": "Fix it", "harness": "claude", "cwd": "/src", "status": status,
            "created_at_ms": 0, "updated_at_ms": 0,
        }))
        .unwrap()
    }

    #[test]
    fn the_phone_is_told_once_of_a_thread_that_goes_on_waiting() {
        let (mut waiting, start) = (Waiting::default(), Instant::now());
        waiting.note(&thread(ThreadStatus::WaitingApproval), false, start);
        assert_eq!(waiting.next(), Some(start + PATIENCE));
        assert!(waiting.due(start).is_empty());
        waiting.note(&thread(ThreadStatus::WaitingApproval), false, start + PATIENCE / 2);
        assert_eq!(waiting.due(start + PATIENCE), ["t1"]);
        assert!(waiting.due(start + PATIENCE * 2).is_empty() && waiting.next().is_none());
        waiting.note(&thread(ThreadStatus::Running), false, start + PATIENCE * 2);
        waiting.note(&thread(ThreadStatus::WaitingApproval), false, start + PATIENCE * 2);
        assert_eq!(waiting.due(start + PATIENCE * 3), ["t1"]);
    }

    #[test]
    fn a_wait_answered_soon_or_that_is_old_tells_nothing() {
        let (mut waiting, start) = (Waiting::default(), Instant::now());
        waiting.note(&thread(ThreadStatus::WaitingApproval), false, start);
        waiting.note(&thread(ThreadStatus::Running), false, start);
        assert!(waiting.next().is_none());
        waiting.note(&thread(ThreadStatus::WaitingApproval), true, start);
        waiting.note(&thread(ThreadStatus::WaitingApproval), false, start);
        assert!(waiting.next().is_none());
        waiting.note(&thread(ThreadStatus::Idle), false, start);
        waiting.note(&thread(ThreadStatus::WaitingApproval), false, start);
        waiting.forget("t1");
        assert!(waiting.next().is_none());
    }
}
