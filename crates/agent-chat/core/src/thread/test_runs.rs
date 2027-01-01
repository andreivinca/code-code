//! The test runs kept in a thread that is for them.

use loft_protocol::{
    ErrorBody, ErrorCode, Event, Item, ItemBody, ItemStatus, Response, TestRun, TestRunState,
};
use loft_store::now_ms;

use super::ThreadActor;
use crate::CoreResult;

impl ThreadActor {
    /// Keep `run` as an item of its own, and how far it is with the thread.
    pub(super) fn note_test_run(&mut self, run: TestRun) -> CoreResult<Response> {
        let mut thread = self.thread.clone();
        let Some(tests) = thread.tests.as_mut() else {
            return Err(ErrorBody::new(ErrorCode::BadRequest, "this thread is not for test runs"));
        };
        tests.note(run.progress.clone());
        let status = item_status(run.progress.state);
        let item = match self.item_of_run(&run.progress.run_id)? {
            Some((item, _)) => Item {
                status,
                body: ItemBody::TestRun { run },
                updated_at_ms: now_ms(),
                ..item
            },
            None => self.new_item(None, ItemBody::TestRun { run }, status)?,
        };
        thread.updated_at_ms = now_ms();
        self.core.commit(vec![
            Event::ItemUpserted { item },
            Event::ThreadUpdated {
                thread: thread.clone(),
            },
        ])?;
        self.thread = thread;
        Ok(Response::Ok)
    }

    /// The run `id` ended with the code-code that ran it, unless it ended before.
    pub(super) fn interrupt_test_run(&mut self, id: &str) -> CoreResult<Response> {
        match self.item_of_run(id)? {
            Some((_, mut run)) if !run.progress.state.has_ended() => {
                run.progress.state = TestRunState::Interrupted;
                self.note_test_run(run)
            }
            _ => Ok(Response::Ok),
        }
    }

    /// The item that shows the run `id`, and the run as it was kept last.
    fn item_of_run(&self, id: &str) -> CoreResult<Option<(Item, TestRun)>> {
        let items = self.core.with_store(|s| s.items(&self.thread.id))?;
        Ok(items.into_iter().rev().find_map(|item| match &item.body {
            ItemBody::TestRun { run } if run.progress.run_id == id => {
                let run = run.clone();
                Some((item, run))
            }
            _ => None,
        }))
    }
}

fn item_status(state: TestRunState) -> ItemStatus {
    match state {
        TestRunState::Queued | TestRunState::Running => ItemStatus::InProgress,
        TestRunState::Passed => ItemStatus::Completed,
        TestRunState::Failed | TestRunState::Stopped | TestRunState::Interrupted | TestRunState::NotStarted => ItemStatus::Failed,
    }
}
