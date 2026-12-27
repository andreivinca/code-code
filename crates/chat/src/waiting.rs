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
    /// By thread.
    waits: HashMap<String, Wait>,
}

/// What a thread waits for, and when the phone is told.
struct Wait {
    on: On,
    /// `None` once the phone was told, or when it is not to be.
    due: Option<Instant>,
}

/// What a thread waits for.
#[derive(PartialEq, Eq)]
enum On {
    /// Approvals and answers its turn needs to go on.
    Turn,
    /// The question of this id, which its agent asked without stopping for it.
    Question(String),
}

impl On {
    fn of(thread: &Thread) -> Option<Self> {
        match (thread.status, &thread.async_question) {
            (ThreadStatus::Archived, _) => None,
            (ThreadStatus::WaitingApproval, _) => Some(On::Turn),
            (_, question) => question.as_ref().map(|question| On::Question(question.id.to_string())),
        }
    }
}

impl Waiting {
    /// Note what `thread` waits for `now`. The phone is told of a wait that started before
    /// the host was listened to (`old`) no more: it may be days old.
    pub fn note(&mut self, thread: &Thread, old: bool, now: Instant) {
        let id = thread.id.to_string();
        match On::of(thread) {
            Some(on) if self.waits.get(&id).is_some_and(|wait| wait.on == on) => {}
            Some(on) => drop(self.waits.insert(id, Wait { on, due: (!old).then(|| now + PATIENCE) })),
            None => self.forget(&id),
        }
    }

    /// `thread` is there no more.
    pub fn forget(&mut self, thread: &str) {
        self.waits.remove(thread);
    }

    /// When the phone is told next.
    pub fn next(&self) -> Option<Instant> {
        self.waits.values().filter_map(|wait| wait.due).min()
    }

    /// The threads the phone is told of `now`, each once.
    pub fn due(&mut self, now: Instant) -> Vec<String> {
        let due = self.waits.iter_mut().filter(|(_, wait)| wait.due.is_some_and(|due| due <= now));
        due.map(|(thread, wait)| {
            wait.due = None;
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

    /// A thread standing as `status`, its agent having asked `question` in passing.
    fn thread(status: ThreadStatus, question: Option<&str>) -> Thread {
        let question = question.map(|id| json!({
            "id": id, "thread_id": "t1", "turn_id": null, "item_id": null, "kind": "question", "title": "Which?",
            "detail": {}, "options": [], "status": "open", "decision": null, "opened_at_ms": 0,
        }));
        serde_json::from_value(json!({
            "id": "t1", "project_id": "p1", "title": "Fix it", "harness": "claude", "cwd": "/src", "status": status,
            "created_at_ms": 0, "updated_at_ms": 0, "async_question": question,
        }))
        .unwrap()
    }

    #[test]
    fn the_phone_is_told_once_of_a_thread_that_goes_on_waiting() {
        let (mut waiting, start) = (Waiting::default(), Instant::now());
        waiting.note(&thread(ThreadStatus::WaitingApproval, None), false, start);
        assert_eq!(waiting.next(), Some(start + PATIENCE));
        assert!(waiting.due(start).is_empty());
        waiting.note(&thread(ThreadStatus::WaitingApproval, None), false, start + PATIENCE / 2);
        assert_eq!(waiting.due(start + PATIENCE), ["t1"]);
        assert!(waiting.due(start + PATIENCE * 2).is_empty() && waiting.next().is_none());
        waiting.note(&thread(ThreadStatus::Running, None), false, start + PATIENCE * 2);
        waiting.note(&thread(ThreadStatus::WaitingApproval, None), false, start + PATIENCE * 2);
        assert_eq!(waiting.due(start + PATIENCE * 3), ["t1"]);
    }

    #[test]
    fn a_wait_answered_soon_or_that_is_old_tells_nothing() {
        let (mut waiting, start) = (Waiting::default(), Instant::now());
        waiting.note(&thread(ThreadStatus::WaitingApproval, None), false, start);
        waiting.note(&thread(ThreadStatus::Running, None), false, start);
        assert!(waiting.next().is_none());
        waiting.note(&thread(ThreadStatus::WaitingApproval, None), true, start);
        waiting.note(&thread(ThreadStatus::WaitingApproval, None), false, start);
        assert!(waiting.next().is_none());
        waiting.note(&thread(ThreadStatus::Idle, None), false, start);
        waiting.note(&thread(ThreadStatus::WaitingApproval, None), false, start);
        waiting.forget("t1");
        assert!(waiting.next().is_none());
    }

    #[test]
    fn each_question_asked_in_passing_counts_until_the_thread_is_archived() {
        let (mut waiting, start) = (Waiting::default(), Instant::now());
        waiting.note(&thread(ThreadStatus::Idle, Some("q1")), false, start);
        assert_eq!(waiting.due(start + PATIENCE), ["t1"]);
        waiting.note(&thread(ThreadStatus::Running, Some("q1")), false, start + PATIENCE);
        assert!(waiting.next().is_none());
        waiting.note(&thread(ThreadStatus::Idle, Some("q2")), false, start + PATIENCE);
        assert!(waiting.next().is_some());
        waiting.note(&thread(ThreadStatus::Archived, Some("q2")), false, start + PATIENCE);
        assert!(waiting.next().is_none());
    }
}
