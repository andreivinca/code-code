//! Closing a thread: what still runs of it, which its user is asked about first,
//! closing it at its host, which ends its agent, and the closes a chat has under way
//! ([`Closes`]).

use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::rc::Rc;

use agent_chat_connect::thread_workspace;
use loft_client::Client;
use loft_protocol::{Request, Response, Thread, ThreadActivity, ThreadId, ThreadStatus};
use serde_json::Value;

use crate::active::now_ms;
use crate::test_runs::place;
use crate::threads::{row_title, started_by};

/// What of `thread` ends when it closes, for people, one line each: what its agent does,
/// waits for or is to do, and the test runs kept in it.
pub fn still_running(thread: &Thread) -> Vec<String> {
    let at_work = match thread.status {
        ThreadStatus::Running => Some("Its agent, which is working".to_owned()),
        ThreadStatus::WaitingApproval => Some("Its agent, which waits for your answer".to_owned()),
        _ => None,
    };
    let resuming = thread.limit.as_ref().is_some_and(|limit| limit.resume);
    let resumes = resuming.then(|| "Its agent, which carries on when its usage limit resets".to_owned());
    let background = thread.in_background().into_iter().map(|what| format!("In the background: {what}"));
    let tests = thread.tests.iter().flat_map(|tests| &tests.under_way).map(|run| format!("Tests on {}", place(run)));
    at_work.into_iter().chain(resumes).chain(background).chain(tests).collect()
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

/// The threads a program's chats have closing, the ones that close with them too: none of
/// its lists shows them among the active ones, from when the user closes them. Its chats
/// and what watches their hosts share it, each hearing from the host over a connection of
/// its own.
#[derive(Clone, Default)]
pub struct ClosingThreads(Rc<RefCell<HashMap<ThreadId, Step>>>);

/// How far the close of a thread is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Step {
    Asked,
    /// It closed. The host's word of it may still be on its way to some of the chats.
    Closed,
}

impl ClosingThreads {
    /// Whether `thread` is among them.
    pub fn has(&self, thread: &ThreadId) -> bool {
        self.0.borrow().contains_key(thread)
    }

    fn step(&self, thread: &ThreadId) -> Option<Step> {
        self.0.borrow().get(thread).copied()
    }

    fn set(&self, thread: &ThreadId, step: Step) {
        self.0.borrow_mut().insert(thread.clone(), step);
    }

    /// `thread` is open: the lists show it again.
    fn remove(&self, thread: &ThreadId) {
        self.0.borrow_mut().remove(thread);
    }
}

/// The open ones of `threads` started from `thread`, and from those, which close with it.
pub fn open_under(threads: &[Thread], thread: &ThreadId) -> Vec<ThreadId> {
    let now = now_ms();
    let mut family = vec![thread];
    let mut next = 0;
    while let Some(parent) = family.get(next).copied() {
        let under: Vec<_> = threads.iter().filter(|thread| started_by(thread) == Some(parent) && !family.contains(&&thread.id)).map(|thread| &thread.id).collect();
        family.extend(under);
        next += 1;
    }
    let is_open = |id: &ThreadId| threads.iter().any(|thread| thread.id == *id && thread.shared_activity(now) == Some(true));
    family.into_iter().skip(1).filter(|under| is_open(under)).cloned().collect()
}

/// The close of a thread, asked for by a chat for it or for one it is under.
struct Close {
    thread: ThreadId,
    /// The thread the close was asked for, with which this one closes.
    asked: ThreadId,
    /// Which of the closes asked for it is part of.
    number: u64,
    /// The chat's next active thread shows in its place.
    shows_next: bool,
    /// The chat opened the thread again since: this close is over by the time it comes.
    reopened: bool,
    /// Whoever was asked for it answered.
    answered: bool,
    /// The host told it as a change of the thread.
    told: bool,
    /// Another client opened the thread after the host told that it closed.
    opened_elsewhere: bool,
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
    closing: ClosingThreads,
    /// How many closes were asked for.
    asked: u64,
}

/// The chat goes away, as when its machine does: the answers it waits for reach nobody, so the
/// other chats list the threads until their hosts tell that they closed.
impl Drop for Closes {
    fn drop(&mut self) {
        for close in self.under_way.iter().filter(|close| !close.answered && !close.reopened) {
            if self.closing.step(&close.thread) == Some(Step::Asked) {
                self.closing.remove(&close.thread);
            }
        }
    }
}

impl Closes {
    /// Those of one of the chats that share `closing`.
    pub fn sharing(closing: ClosingThreads) -> Self {
        Self { under_way: Vec::new(), reopening: HashSet::new(), closing, asked: 0 }
    }

    /// The threads the chats sharing them have closing.
    pub fn closing(&self) -> &ClosingThreads {
        &self.closing
    }

    /// A close of `thread` is asked for, with which the threads `under` it close, but those
    /// closing already; the chat shows its next active thread after it when `shows_next`.
    pub fn start(&mut self, thread: ThreadId, under: Vec<ThreadId>, shows_next: bool) {
        self.asked += 1;
        let with: Vec<_> = under.into_iter().filter(|under| self.closing.step(under) != Some(Step::Asked)).map(|under| (under, false)).collect();
        for (closing, shows_next) in std::iter::once((thread.clone(), shows_next)).chain(with) {
            self.reopening.remove(&closing);
            self.closing.set(&closing, Step::Asked);
            self.under_way.push(Close { thread: closing, asked: thread.clone(), number: self.asked, shows_next, reopened: false, answered: false, told: false, opened_elsewhere: false });
        }
    }

    /// Whether the close of `thread`, not asked of the host yet, still is to be: neither it
    /// nor one that would close with it was opened again.
    pub fn is_wanted(&self, thread: &ThreadId) -> bool {
        let mut closes = self.under_way.iter().filter(|close| close.asked == *thread && !close.answered).peekable();
        closes.peek().is_some() && closes.all(|close| !close.reopened)
    }

    /// The chat opens `thread`; whether the host is to hear it now, rather than once
    /// [`Self::answered`] says so.
    pub fn opens(&mut self, thread: &ThreadId) -> bool {
        self.closing.remove(thread);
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

    /// The host says that `thread`, which was closed, is open.
    pub fn told_open(&mut self, thread: &ThreadId) {
        for close in self.under_way.iter_mut().filter(|close| close.thread == *thread && close.told) {
            close.opened_elsewhere = true;
        }
        if self.closing.step(thread) == Some(Step::Closed) {
            self.closing.remove(thread);
        }
    }

    /// The close asked for `thread` was answered: it `closed` with those under it, or they
    /// all stay open. Returns those of them to open at the host now, having been opened
    /// again here meanwhile.
    pub fn answered(&mut self, thread: &ThreadId, closed: bool) -> Vec<ThreadId> {
        let Some(number) = self.under_way.iter().find(|close| close.asked == *thread && !close.answered).map(|close| close.number) else {
            return Vec::new();
        };
        let mut over = Vec::new();
        for close in self.under_way.iter_mut().filter(|close| close.number == number) {
            over.push(close.thread.clone());
            close.answered = true;
            if self.closing.has(&close.thread) && !close.reopened {
                match closed && !close.opened_elsewhere {
                    true => self.closing.set(&close.thread, Step::Closed),
                    false => self.closing.remove(&close.thread),
                }
            }
        }
        self.under_way.retain(|close| !close.answered || (closed && !close.told));
        over.retain(|thread| !self.is_unanswered(thread) && self.reopening.remove(thread));
        over
    }

    /// Whether a close of `thread`, or of one it is under, was asked for and has no answer yet.
    pub fn is_unanswered(&self, thread: &ThreadId) -> bool {
        self.under_way.iter().any(|close| close.thread == *thread && !close.answered)
    }

    /// `thread` is gone.
    pub fn forget(&mut self, thread: &ThreadId) {
        self.under_way.retain(|close| close.thread != *thread);
        self.reopening.remove(thread);
        self.closing.remove(thread);
    }

    /// The host is gone, and with it what it had to tell. The answers still come.
    pub fn clear(&mut self) {
        self.reopening.clear();
        self.under_way.retain(|close| !close.answered);
        for close in &mut self.under_way {
            close.told = true;
        }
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
    use loft_protocol::{LimitStop, TestProgress, TestRunState, ThreadTests};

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
            closes.start(id.clone(), Vec::new(), true);
            if told_first {
                assert_eq!(closes.told(&id), Closed::ShowsNext);
            }
            assert!(!closes.opens(&id), "the open would overtake the close");
            assert_eq!(closes.answered(&id, true), std::slice::from_ref(&id));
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
        closes.start(id.clone(), Vec::new(), false);
        assert!(!closes.opens(&id));
        closes.start(id.clone(), Vec::new(), false);
        assert!(closes.answered(&id, true).is_empty());
        assert!(closes.closing().has(&id), "the first close showed it again");
        assert!(closes.answered(&id, true).is_empty());
        assert_eq!((closes.told(&id), closes.told(&id)), (Closed::Reopened, Closed::Plain));
    }

    #[test]
    fn a_thread_that_stays_open_is_not_taken_for_one_closed_here() {
        let id = ThreadId("one".into());
        let mut closes = Closes::default();
        closes.start(id.clone(), Vec::new(), true);
        assert!(closes.closing().has(&id));
        assert!(closes.answered(&id, false).is_empty());
        assert!(!closes.closing().has(&id));
        assert_eq!(closes.told(&id), Closed::Plain, "another client closed it");
    }

    #[test]
    fn a_thread_is_among_the_closing_of_every_chat_until_it_opens() {
        let [parent, child] = ["parent", "child"].map(|id| ThreadId(id.into()));
        let closing = ClosingThreads::default();
        let mut asks = Closes::sharing(closing.clone());
        let mut hears = Closes::sharing(closing.clone());
        asks.start(parent.clone(), vec![child.clone()], true);
        assert!(closing.has(&parent) && closing.has(&child));
        hears.told_open(&parent);
        assert!(closing.has(&parent), "an opening from before the close showed it again");
        assert!(asks.answered(&parent, true).is_empty());
        assert!(closing.has(&parent) && closing.has(&child), "the host's word of the close is still to come");
        assert_eq!((asks.told(&parent), asks.told(&child)), (Closed::ShowsNext, Closed::Plain));
        hears.told_open(&child);
        assert!(closing.has(&parent) && !closing.has(&child), "another client opened it");
    }

    #[test]
    fn a_thread_another_client_opened_before_the_answer_shows() {
        let id = ThreadId("one".into());
        let mut closes = Closes::default();
        closes.start(id.clone(), Vec::new(), false);
        closes.told(&id);
        closes.told_open(&id);
        closes.answered(&id, true);
        assert!(!closes.closing().has(&id));
    }

    #[test]
    fn a_thread_opened_again_waits_for_the_close_of_the_one_it_is_under() {
        let [parent, child] = ["parent", "child"].map(|id| ThreadId(id.into()));
        let mut closes = Closes::default();
        closes.start(parent.clone(), vec![child.clone()], false);
        assert!(closes.is_wanted(&parent));
        assert!(!closes.opens(&child), "the open would overtake the close");
        assert!(!closes.is_wanted(&parent), "it would close the one opened again");
        assert!(closes.closing().has(&parent) && !closes.closing().has(&child));
        assert_eq!(closes.answered(&parent, true), std::slice::from_ref(&child));
        assert_eq!((closes.told(&parent), closes.told(&child)), (Closed::Plain, Closed::Reopened));
    }

    #[test]
    fn the_threads_a_chat_was_closing_are_listed_once_it_is_gone() {
        let [unanswered, closed] = ["unanswered", "closed"].map(|id| ThreadId(id.into()));
        let closing = ClosingThreads::default();
        let mut closes = Closes::sharing(closing.clone());
        for id in [&unanswered, &closed] {
            closes.start(id.clone(), Vec::new(), false);
        }
        closes.answered(&closed, true);
        drop(closes);
        assert!(!closing.has(&unanswered) && closing.has(&closed));
    }

    #[test]
    fn a_close_whose_host_is_gone_ends_with_its_answer() {
        let id = ThreadId("one".into());
        let mut closes = Closes::default();
        closes.start(id.clone(), Vec::new(), true);
        closes.clear();
        assert!(closes.closing().has(&id));
        closes.answered(&id, false);
        assert!(!closes.closing().has(&id));
        assert_eq!(closes.told(&id), Closed::Plain);
    }

    #[test]
    fn the_open_threads_under_one_close_with_it() {
        let under = |id: &str, parent: &str, active_at_ms: i64| {
            let mut under = thread(ThreadStatus::Idle);
            under.id = ThreadId(id.into());
            under.active_at_ms = Some(active_at_ms);
            under.parent = serde_json::from_value(serde_json::json!({ "thread_id": parent, "kind": "spawned" })).unwrap();
            under
        };
        let now = now_ms();
        let threads = [thread(ThreadStatus::Idle), under("closed", "one", 0), under("grandchild", "closed", now), under("child", "one", now), under("other", "two", now)];
        assert_eq!(open_under(&threads, &ThreadId("one".into())), ["child", "grandchild"].map(|id| ThreadId(id.into())));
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
    fn a_thread_says_which_test_runs_end_with_it() {
        let mut tests = thread(ThreadStatus::Idle);
        let run = TestProgress { run_id: "1".into(), place: None, state: TestRunState::Queued, passed: 0, failed: 0, ignored: 0, expected: 0 };
        tests.tests = Some(ThreadTests { under_way: vec![run], last: None });
        assert_eq!(still_running(&tests), ["Tests on this machine"]);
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
