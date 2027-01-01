//! Which agents wait for the threads they sent work to, as the client that wakes them says
//! (`Request::SetWaitedThreads`). Nobody wakes them once that client is gone, so what it said
//! goes with it.

use std::collections::BTreeMap;
use std::sync::Arc;

use loft_protocol::{Response, ThreadId};

use crate::thread::ThreadCmd;
use crate::{Core, CoreResult};

/// What one client says of it, until this is dropped.
pub struct Waits {
    core: Arc<Core>,
    /// Which of the clients that said something it is, counted from 1; 0 until it does.
    client: u64,
}

impl Waits {
    pub fn new(core: Arc<Core>) -> Self {
        Self { core, client: 0 }
    }

    /// Have the agents of `waits`, and no others, wait for the threads titled so.
    pub async fn set(&mut self, waits: BTreeMap<ThreadId, Vec<String>>) -> CoreResult<Response> {
        let mut last = self.core.waits_of.lock().await;
        if self.client == 0 || self.client != *last {
            *last += 1;
            self.client = *last;
        }
        self.core.note_waits(waits).await
    }
}

impl Drop for Waits {
    fn drop(&mut self) {
        if self.client == 0 {
            return;
        }
        let (core, client) = (self.core.clone(), self.client);
        tokio::spawn(async move {
            let last = core.waits_of.lock().await;
            // The client is back on another connection, and said how it is now.
            if *last != client {
                return;
            }
            if let Err(err) = core.note_waits(BTreeMap::new()).await {
                tracing::warn!(?err, "forget which agents wait for threads");
            }
        });
    }
}

impl Core {
    /// Note in the threads which of them `waits` names, and for what.
    async fn note_waits(self: &Arc<Self>, mut waits: BTreeMap<ThreadId, Vec<String>>) -> CoreResult<Response> {
        for thread in self.with_store(|s| s.threads())? {
            let titles = waits.remove(&thread.id).unwrap_or_default();
            if thread.waits_for_threads == titles {
                continue;
            }
            // One deleted meanwhile keeps nothing from the others.
            if let Err(err) = self.thread_call(&thread.id, |reply| ThreadCmd::SetWaits { titles, reply }).await {
                tracing::warn!(thread = %thread.id, ?err, "note what a thread waits for");
            }
        }
        Ok(Response::Ok)
    }
}

#[cfg(test)]
mod tests {
    use loft_protocol::{HarnessId, Request, Thread};

    use super::*;
    use crate::CoreOptions;

    async fn thread(core: &Arc<Core>) -> ThreadId {
        let Response::Thread { thread } = core.handle(Request::CreateChat { harness: HarnessId(HarnessId::FAKE.into()) }).await.unwrap() else {
            panic!("no chat");
        };
        thread.id
    }

    fn kept(core: &Core, id: &ThreadId) -> Thread {
        core.with_store(|s| s.thread(id)).unwrap().unwrap()
    }

    fn waits_for(core: &Core, id: &ThreadId) -> Vec<String> {
        kept(core, id).waits_for_threads
    }

    fn said(waits: &[(&ThreadId, &str)]) -> BTreeMap<ThreadId, Vec<String>> {
        waits.iter().map(|(id, title)| ((*id).clone(), vec![(*title).to_owned()])).collect()
    }

    #[tokio::test]
    async fn agents_wait_for_threads_as_the_client_that_wakes_them_says() {
        let dir = tempfile::tempdir().unwrap();
        let opts = CoreOptions { chats_dir: dir.path().into(), ..Default::default() };
        let core = Core::new(loft_store::Store::open_in_memory().unwrap(), vec![Arc::new(loft_harness::fake::FakeHarness)], opts);
        let (lead, other) = (thread(&core).await, thread(&core).await);
        let before = kept(&core, &lead).updated_at_ms;

        let mut client = Waits::new(core.clone());
        client.set(said(&[(&lead, "Fix the login"), (&ThreadId::new(), "gone")])).await.unwrap();
        assert_eq!(waits_for(&core, &lead), ["Fix the login"]);
        assert!(kept(&core, &lead).goes_on() && !kept(&core, &lead).is_waiting());
        assert_eq!(kept(&core, &lead).updated_at_ms, before, "it is not activity");
        client.set(said(&[(&other, "Write the docs")])).await.unwrap();
        assert!(waits_for(&core, &lead).is_empty() && !waits_for(&core, &other).is_empty());

        // It connects again before the host sees that the first connection ended.
        let mut back = Waits::new(core.clone());
        back.set(said(&[(&lead, "Fix the login")])).await.unwrap();
        drop(client);
        tokio::task::yield_now().await;
        drop(core.waits_of.lock().await);
        assert_eq!(waits_for(&core, &lead), ["Fix the login"]);

        drop(back);
        let forgotten = async {
            while !waits_for(&core, &lead).is_empty() {
                tokio::time::sleep(std::time::Duration::from_millis(5)).await;
            }
        };
        tokio::time::timeout(std::time::Duration::from_secs(5), forgotten).await.expect("nobody wakes it any more");

        Waits::new(core.clone()).set(said(&[(&lead, "Fix the login")])).await.unwrap();
        core.recover().unwrap();
        assert!(waits_for(&core, &lead).is_empty(), "the host started again");
    }
}
