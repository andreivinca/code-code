//! Closing a thread with every open thread under it, as one change: none of them is ever
//! seen closed while another is still open.

use std::sync::Arc;

use loft_protocol::{Event, Response, Thread, ThreadId};
use loft_store::now_ms;
use tokio::sync::oneshot;

use crate::thread::ThreadCmd;
use crate::workbench::started_from;
use crate::{Core, CoreResult, internal};

/// What a thread's actor does its part of a close with. It holds still between the two, so
/// nothing else changes the thread meanwhile.
pub(crate) struct Closing {
    /// Takes the thread as it is.
    pub record: oneshot::Sender<Thread>,
    /// Gives it as it was kept closed; dropped when it was not.
    pub closed: oneshot::Receiver<Closed>,
    /// Stop what still runs of the thread too.
    pub stop: bool,
}

/// A thread kept closed, whose agent is to end.
pub(crate) struct Closed {
    pub thread: Thread,
    pub done: oneshot::Sender<()>,
}

impl Core {
    /// Close the thread `id` with the open ones under it, and end their agents: at once when
    /// `stop`, else each once nothing of it runs.
    pub(crate) async fn close_thread(self: &Arc<Self>, id: &ThreadId, stop: bool) -> CoreResult<Response> {
        // Two closes that share threads would each hold some the other waits for.
        let _closing = self.closing.lock().await;
        let mut held = Vec::new();
        for id in self.closing_with(id)? {
            let (record, thread) = oneshot::channel();
            let (closed, kept) = oneshot::channel();
            let close = ThreadCmd::Close(Closing { record, closed: kept, stop });
            self.thread_handle(&id)?.send(close).map_err(|_| internal("thread actor is gone"))?;
            let thread = thread.await.map_err(|_| internal("thread actor dropped request"))?;
            held.push((thread, closed));
        }
        let ids: Vec<ThreadId> = held.iter().map(|(thread, _)| thread.id.clone()).collect();
        for (thread, _) in &mut held {
            thread.active_at_ms = Some(0);
            thread.closed_with = ids.iter().filter(|id| **id != thread.id).cloned().collect();
            if let Some(limit) = &mut thread.limit {
                limit.resume = false;
            }
        }
        self.commit(held.iter().map(|(thread, _)| Event::ThreadUpdated { thread: thread.clone() }).collect())?;
        let mut ending = Vec::new();
        for (thread, closed) in held {
            let (done, ended) = oneshot::channel();
            let _ = closed.send(Closed { thread, done });
            ending.push(ended);
        }
        for ended in ending {
            let _ = ended.await;
        }
        Ok(Response::Ok)
    }

    /// The thread `id`, then the open ones under it, however far down.
    fn closing_with(&self, id: &ThreadId) -> CoreResult<Vec<ThreadId>> {
        let threads = self.with_store(|s| s.threads())?;
        let now = now_ms();
        let mut family = vec![id.clone()];
        let mut next = 0;
        while let Some(parent) = family.get(next).cloned() {
            let under = threads.iter().filter(|thread| started_from(thread) == Some(&parent));
            let new: Vec<_> = under.filter(|thread| !family.contains(&thread.id)).map(|thread| thread.id.clone()).collect();
            family.extend(new);
            next += 1;
        }
        let is_open = |id: &ThreadId| threads.iter().any(|thread| thread.id == *id && thread.shared_activity(now) == Some(true));
        family.retain(|under| under == id || is_open(under));
        Ok(family)
    }
}
