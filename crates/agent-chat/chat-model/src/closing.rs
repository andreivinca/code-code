//! Closing a thread: what still runs of it, which its user is asked about first,
//! closing it at its host, which ends its agent, and the closes a chat has under way
//! ([`Closes`]).

use std::collections::HashSet;

use agent_chat_connect::thread_workspace;
use loft_client::Client;
use loft_protocol::{Request, Response, Thread, ThreadActivity, ThreadId, ThreadStatus};
use serde_json::Value;

use crate::active::now_ms;
use crate::threads::row_title;

/// What of `thread` ends when it closes, for people, one line each: what its agent does,
/// waits for or is to do.
pub fn still_running(thread: &Thread) -> Vec<String> {
    let at_work = match thread.status {
        ThreadStatus::Running => Some("Its agent, which is working".to_owned()),
        ThreadStatus::WaitingApproval => Some("Its agent, which waits for your answer".to_owned()),
        _ => None,
    };
    let resuming = thread.limit.as_ref().is_some_and(|limit| limit.resume);
    let resumes = resuming.then(|| "Its agent, which carries on when its usage limit resets".to_owned());
    let background = thread.in_background().into_iter().map(|what| format!("In the background: {what}"));
    at_work.into_iter().chain(resumes).chain(background).collect()
}

/// What is `running` of `child`, which closes with the thread it was started from, for
/// people: each line names it.
pub fn running_of_child(child: &Thread, running: Vec<String>) -> Vec<String> {
    let title = row_title(child);
    running.into_iter().map(|line| format!("The thread “{title}”: {line}")).collect()
}

/// The open threads started from `thread`, by its agent or for the user's side questions,
/// with those started from them: each comes before the one it was started from. None from a
/// host too old to keep that.
pub async fn open_started_by(client: &Client, thread: &ThreadId) -> anyhow::Result<Vec<Thread>> {
    let Ok(Response::Json { value }) = client.request(Request::ListSpawnedThreads { thread_id: thread.clone() }).await else {
        return Ok(Vec::new());
    };
    let now = now_ms();
    let mut open = Vec::new();
    for id in started_first(&value) {
        let started = thread_workspace(client, id).await?;
        if started.shared_activity(now) == Some(true) {
            open.push(started);
        }
    }
    Ok(open)
}

/// The threads of `spawned`, a host's answer to [`Request::ListSpawnedThreads`], each after
/// those started from it.
fn started_first(spawned: &Value) -> Vec<ThreadId> {
    let threads = spawned.as_array().into_iter().flatten();
    threads
        .flat_map(|thread| {
            let id = thread["thread_id"].as_str().map(|id| ThreadId(id.to_owned()));
            started_first(&thread["spawned"]).into_iter().chain(id)
        })
        .collect()
}

/// Have the host `client` is connected to close `thread` with every open one under it.
pub async fn ask_to_close(client: &Client, thread: ThreadId, stop: bool) -> anyhow::Result<()> {
    client.request(Request::SetThreadActive { thread_id: thread, activity: ThreadActivity::Close, stop }).await?;
    Ok(())
}

/// Take the threads the host closed in one change with `closed`, which it just told, as
/// closed in `threads` at once, before their own events come. Returns those that were open.
pub fn close_together(threads: &mut [Thread], closed: &Thread) -> Vec<ThreadId> {
    let open = threads.iter_mut().filter(|thread| thread.active_at_ms != Some(0) && closed.closed_with.contains(&thread.id));
    open.map(|thread| {
        thread.active_at_ms = Some(0);
        thread.id.clone()
    })
    .collect()
}

/// Close `thread` at its host, which `client` is connected to, ending its agent, with the
/// threads started from it. While it or one of those still runs something, all stay open
/// unless `stop` says to end that; answers what.
pub async fn close_at_host(client: &Client, thread: ThreadId, stop: bool) -> anyhow::Result<Vec<String>> {
    let started = open_started_by(client, &thread).await?;
    if !stop {
        let mut running = still_running(&thread_workspace(client, thread.clone()).await?);
        running.extend(started.iter().rev().flat_map(|child| running_of_child(child, still_running(child))));
        if !running.is_empty() {
            return Ok(running);
        }
    }
    ask_to_close(client, thread, stop).await?;
    Ok(Vec::new())
}

/// How a chat follows the host's word that a thread closed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Closed {
    /// The chat opened it again since it asked for the close.
    Reopened,
    /// The user closed the thread shown here: the next active one shows.
    ShowsNext,
    /// It closed: no other thread shows because of it.
    Plain,
}

/// A close a chat asked for.
struct Close {
    thread: ThreadId,
    /// The chat's next active thread shows in its place.
    shows_next: bool,
    /// The chat opened the thread again since: this close is over by the time it comes.
    reopened: bool,
    /// Whoever was asked for it answered.
    answered: bool,
    /// The host told it as a change of the thread.
    told: bool,
}

/// The closes a chat asked for, each until it is answered and the host told it, which come
/// in any order. A close reaches the host by way of the machine the thread is on, and an
/// open directly, so that it could overtake the close asked before it: a thread opened
/// again meanwhile is opened at the host once its closes are over.
#[derive(Default)]
pub struct Closes {
    under_way: Vec<Close>,
    /// The threads to open at the host once their closes are over.
    reopening: HashSet<ThreadId>,
}

impl Closes {
    /// A close of `thread` is asked for, after which the chat shows its next active thread
    /// when `shows_next`.
    pub fn start(&mut self, thread: ThreadId, shows_next: bool) {
        self.reopening.remove(&thread);
        self.under_way.push(Close { thread, shows_next, reopened: false, answered: false, told: false });
    }

    /// The chat opens `thread`; whether the host is to hear it now, rather than once
    /// [`Self::answered`] says so.
    pub fn opens(&mut self, thread: &ThreadId) -> bool {
        for close in self.under_way.iter_mut().filter(|close| close.thread == *thread) {
            close.reopened = true;
        }
        let waits = self.is_unanswered(thread);
        if waits {
            self.reopening.insert(thread.clone());
        }
        !waits
    }

    /// The host says that `thread` is closed.
    pub fn told(&mut self, thread: &ThreadId) -> Closed {
        let Some(ix) = self.under_way.iter().position(|close| close.thread == *thread && !close.told) else {
            return Closed::Plain;
        };
        let close = &mut self.under_way[ix];
        close.told = true;
        let closed = match (close.reopened, close.shows_next) {
            (true, _) => Closed::Reopened,
            (false, true) => Closed::ShowsNext,
            (false, false) => Closed::Plain,
        };
        if close.answered {
            self.under_way.remove(ix);
        }
        closed
    }

    /// The close asked for `thread` was answered: it `closed`, or stays open. Returns
    /// whether to open it at the host now, having been opened again here meanwhile.
    pub fn answered(&mut self, thread: &ThreadId, closed: bool) -> bool {
        if let Some(ix) = self.under_way.iter().position(|close| close.thread == *thread && !close.answered) {
            let close = &mut self.under_way[ix];
            close.answered = true;
            if close.told || !closed {
                self.under_way.remove(ix);
            }
        }
        !self.is_unanswered(thread) && self.reopening.remove(thread)
    }

    fn is_unanswered(&self, thread: &ThreadId) -> bool {
        self.under_way.iter().any(|close| close.thread == *thread && !close.answered)
    }

    /// `thread` is gone.
    pub fn forget(&mut self, thread: &ThreadId) {
        self.under_way.retain(|close| close.thread != *thread);
        self.reopening.remove(thread);
    }

    /// The host is gone, and with it what it had to tell.
    pub fn clear(&mut self) {
        *self = Self::default();
    }
}

/// What the user is asked before a thread that still runs something closes.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Question {
    pub title: String,
    /// What the list of [`Self::running`] is.
    pub detail: &'static str,
    /// What ends with the thread, one line each.
    pub running: Vec<String>,
}

impl Question {
    /// The question about the thread titled `title`, with which `running` ends.
    pub fn new(title: &str, running: Vec<String>) -> Self {
        Self { title: format!("Close “{title}”?"), detail: "Closing it also ends:", running }
    }
}

#[cfg(test)]
mod tests {
    use loft_protocol::LimitStop;

    use super::*;

    fn thread(status: ThreadStatus) -> Thread {
        let mut thread: Thread = serde_json::from_value(serde_json::json!({
            "id": "one", "project_id": "p", "title": "one", "harness": "claude", "cwd": "/src",
            "model": null, "permission_mode": null, "native_session_id": null,
            "status": "idle", "created_at_ms": 0, "updated_at_ms": 0,
        }))
        .unwrap();
        thread.status = status;
        thread
    }

    #[test]
    fn a_thread_opened_while_it_closes_opens_at_the_host_after_it() {
        let id = ThreadId("one".into());
        for told_first in [false, true] {
            let mut closes = Closes::default();
            assert!(closes.opens(&id), "nothing closes it");
            closes.start(id.clone(), true);
            if told_first {
                assert_eq!(closes.told(&id), Closed::ShowsNext);
            }
            assert!(!closes.opens(&id), "the open would overtake the close");
            assert!(closes.answered(&id, true));
            if !told_first {
                assert_eq!(closes.told(&id), Closed::Reopened);
            }
            assert!(closes.opens(&id));
            assert_eq!(closes.told(&id), Closed::Plain, "another client closed it");
        }
    }

    #[test]
    fn a_thread_closed_again_stays_closed_whichever_close_ends_first() {
        let id = ThreadId("one".into());
        let mut closes = Closes::default();
        closes.start(id.clone(), false);
        assert!(!closes.opens(&id));
        closes.start(id.clone(), false);
        assert!(!closes.answered(&id, true));
        assert!(!closes.answered(&id, true));
        assert_eq!((closes.told(&id), closes.told(&id)), (Closed::Reopened, Closed::Plain));
    }

    #[test]
    fn a_thread_that_stays_open_is_not_taken_for_one_closed_here() {
        let id = ThreadId("one".into());
        let mut closes = Closes::default();
        closes.start(id.clone(), true);
        assert!(!closes.answered(&id, false));
        assert_eq!(closes.told(&id), Closed::Plain, "another client closed it");
    }

    #[test]
    fn a_thread_says_what_ends_with_it() {
        let mut idle = thread(ThreadStatus::Idle);
        assert!(still_running(&idle).is_empty());
        idle.waiting_on = vec!["npm run dev".into()];
        assert_eq!(still_running(&idle), ["In the background: npm run dev"]);
        idle.status = ThreadStatus::Running;
        assert_eq!(still_running(&idle), ["Its agent, which is working", "In the background: npm run dev"]);
        assert_eq!(still_running(&thread(ThreadStatus::WaitingApproval)).len(), 1);
    }

    #[test]
    fn a_thread_that_closes_with_another_says_what_of_it_runs() {
        assert!(running_of_child(&thread(ThreadStatus::Idle), Vec::new()).is_empty());
        let running = thread(ThreadStatus::Running);
        assert_eq!(running_of_child(&running, still_running(&running)), ["The thread “one”: Its agent, which is working"]);
    }

    #[test]
    fn a_started_thread_closes_before_the_one_that_started_it() {
        let spawned = serde_json::json!([
            { "thread_id": "child", "spawned": [{ "thread_id": "grandchild", "spawned": [] }] },
            { "thread_id": "other", "spawned": [] },
        ]);
        assert_eq!(started_first(&spawned), ["grandchild", "child", "other"].map(|id| ThreadId(id.into())));
    }

    #[test]
    fn a_thread_stopped_by_a_limit_runs_only_when_it_is_to_carry_on() {
        let mut limited = thread(ThreadStatus::Error);
        limited.limit = Some(LimitStop { resets_at_ms: None, resume: false });
        assert!(still_running(&limited).is_empty());
        limited.limit = Some(LimitStop { resets_at_ms: None, resume: true });
        assert_eq!(still_running(&limited).len(), 1);
    }
}
