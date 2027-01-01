//! The thread another thread's test runs go to, under it: code-code runs them and says
//! how they go, and no agent works meanwhile. Every run of a thread goes to the same one.
//! Its agent, the same as the other thread's, answers what the user asks there.

use std::sync::Arc;

use loft_protocol::{
    ErrorBody, ErrorCode, Event, ForkKind, Response, TestRun, Thread, ThreadId, ThreadParent,
    ThreadStatus, ThreadTests,
};
use loft_store::now_ms;

use crate::asides::child_of;
use crate::thread::ThreadCmd;
use crate::{Core, CoreResult};

/// What a thread for test runs is called.
const TITLE: &str = "Tests";

impl Core {
    /// The thread the test runs of `id` go to, open: `id` itself when it is one, else the
    /// one made before, else a new one.
    pub(crate) async fn open_tests(self: &Arc<Self>, id: &ThreadId) -> CoreResult<Response> {
        let _creating = self.creating.lock().await;
        let (about, threads) = self.with_store(|s| Ok((s.thread(id)?, s.threads()?)))?;
        let about = about.ok_or_else(|| ErrorBody::new(ErrorCode::NotFound, "thread not found"))?;
        if about.tests.is_some() {
            return Ok(Response::Thread { thread: about });
        }
        let made = threads
            .into_iter()
            .find(|thread| thread.tests_of() == Some(id) && thread.status != ThreadStatus::Archived);
        let Some(tests) = made else {
            let thread = tests_of(&about);
            self.commit(vec![Event::ThreadCreated {
                thread: thread.clone(),
            }])?;
            return Ok(Response::Thread { thread });
        };
        self.reopen(&tests).await?;
        Ok(Response::Thread { thread: tests })
    }

    /// Keep `run` in `thread`, in place of what was kept of it before.
    pub(crate) async fn note_test_run(self: &Arc<Self>, thread: &ThreadId, run: TestRun) -> CoreResult<Response> {
        self.thread_call(thread, |reply| ThreadCmd::NoteTestRun { run: Box::new(run), reply })
            .await
    }

    /// Keep that the run `run_id` of `thread` was interrupted.
    pub(crate) async fn interrupt_test_run(self: &Arc<Self>, thread: &ThreadId, run_id: String) -> CoreResult<Response> {
        self.thread_call(thread, |reply| ThreadCmd::InterruptTestRun { run_id, reply })
            .await
    }
}

/// A new thread for the test runs of `about`, whose agent works where that one's does.
fn tests_of(about: &Thread) -> Thread {
    let parent = ThreadParent {
        thread_id: about.id.clone(),
        turn_id: None,
        kind: ForkKind::Handoff,
        detached: false,
        aside: false,
    };
    Thread {
        title: TITLE.into(),
        // Its runs are in it from the start, before anyone writes there.
        started_at_ms: Some(now_ms()),
        tests: Some(ThreadTests::default()),
        ..child_of(about, parent)
    }
}

/// What the agent of `thread` is told with its first message, when `thread` is for test runs.
pub(crate) fn opening_note(thread: &Thread) -> Option<String> {
    let about = thread.tests_of().filter(|_| thread.native_session_id.is_none())?;
    Some(format!(
        "[code-code: this thread keeps the test runs the agent of the thread {about} asked for, which code-code runs. That agent is told how each went and goes on with its work, in the same folder. Do not continue that work here: answer what the user asks below, and change files only if they ask you to. list_test_runs has the runs and get_test_run what one printed (one from before code-code last started is only here: get_chat_thread of this thread); get_chat_thread (thread \"{about}\", transcript \"summary\") has what is being worked on.]"
    ))
}

#[cfg(test)]
mod tests {
    use loft_protocol::{
        ErrorCode, Item, ItemBody, ItemStatus, Request, Response, TestProgress, TestRun, TestRunState, Thread, ThreadId, Turn,
    };

    use crate::asides::tests::Host;

    fn run(id: &str, state: TestRunState, passed: u32) -> TestRun {
        TestRun {
            progress: TestProgress { run_id: id.into(), place: None, state, passed, failed: 0, ignored: 0, expected: 2 },
            command: "cargo test".into(),
            exit_code: None,
            took_ms: None,
            failures: Vec::new(),
            reason: None,
        }
    }

    async fn tests_of(host: &Host, about: &ThreadId) -> Thread {
        match host.ask(Request::OpenTests { thread_id: about.clone() }).await.unwrap() {
            Response::Thread { thread } => thread,
            other => panic!("{other:?}"),
        }
    }

    fn kept(host: &Host, id: &ThreadId) -> (Thread, Vec<Turn>, Vec<Item>) {
        let core = &host.core;
        core.with_store(|s| Ok((s.thread(id)?.unwrap(), s.turns(id)?, s.items(id)?))).unwrap()
    }

    #[tokio::test]
    async fn the_runs_of_a_thread_go_to_one_thread_under_it() {
        let host = Host::new(true);
        let about = host.thread().await;
        let tests = tests_of(&host, &about.id).await;
        assert_eq!((tests.tests_of(), tests.title.as_str()), (Some(&about.id), "Tests"));
        assert_eq!((&tests.cwd, &tests.harness), (&about.cwd, &about.harness));
        assert_eq!(tests_of(&host, &about.id).await.id, tests.id);
        assert_eq!(tests_of(&host, &tests.id).await.id, tests.id, "those asked for in it stay in it");

        let Response::Json { value } = host.ask(Request::ListSpawnedThreads { thread_id: about.id.clone() }).await.unwrap() else {
            panic!("no list");
        };
        assert_eq!((&value[0]["thread_id"], &value[0]["tests"]), (&tests.id.as_str().into(), &true.into()), "it closes with that one");
        assert!(super::opening_note(&tests).unwrap().contains(about.id.as_str()) && super::opening_note(&about).is_none());

        let refused = host.ask(Request::NoteTestRun { thread_id: about.id, run: run("1", TestRunState::Running, 0) }).await.unwrap_err();
        assert_eq!(refused.code, ErrorCode::BadRequest);
    }

    #[tokio::test]
    async fn a_run_is_one_item_that_follows_it_with_no_turn() {
        let host = Host::new(true);
        let tests = tests_of(&host, &host.thread().await.id).await;
        for noted in [run("1", TestRunState::Queued, 0), run("2", TestRunState::Queued, 0), run("1", TestRunState::Running, 1)] {
            host.ask(Request::NoteTestRun { thread_id: tests.id.clone(), run: noted }).await.unwrap();
        }
        host.ask(Request::NoteTestRun { thread_id: tests.id.clone(), run: run("1", TestRunState::Passed, 2) }).await.unwrap();

        let (thread, turns, items) = kept(&host, &tests.id);
        let states = |thread: &Thread| thread.tests.as_ref().unwrap().under_way.iter().map(|run| run.run_id.clone()).collect::<Vec<_>>();
        assert!(turns.is_empty());
        assert_eq!(states(&thread), ["2"]);
        assert_eq!(thread.tests.as_ref().unwrap().last.as_ref().unwrap().passed, 2);
        let runs: Vec<_> = items.iter().map(|item| match &item.body {
            ItemBody::TestRun { run } => (run.progress.run_id.as_str(), run.progress.state, item.status),
            other => panic!("{other:?}"),
        }).collect();
        assert_eq!(runs, [("1", TestRunState::Passed, ItemStatus::Completed), ("2", TestRunState::Queued, ItemStatus::InProgress)]);

        for id in ["1", "2"] {
            host.ask(Request::InterruptTestRun { thread_id: tests.id.clone(), run_id: id.into() }).await.unwrap();
        }
        let (thread, _, items) = kept(&host, &tests.id);
        assert!(states(&thread).is_empty());
        assert!(matches!(&items[0].body, ItemBody::TestRun { run } if run.progress.state == TestRunState::Passed));
        assert!(matches!(&items[1].body, ItemBody::TestRun { run } if run.progress.state == TestRunState::Interrupted));
    }
}
