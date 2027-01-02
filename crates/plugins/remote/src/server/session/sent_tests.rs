//! Tests the client sends here to run: the files it offers, then the run on them, for as long as
//! the client wants it and is connected.

use std::cell::RefCell;
use std::rc::Rc;
use std::sync::Arc;

use code_code_core::Ide;
use code_code_core::plugin::remote::{SentTests, TestsHeard};
use code_code_core::runtime::{self, LocalFuture, Task};
use code_code_core::sent_files::{FileList, Offer};
use code_code_core::workspace::{Reply, TestRunEnd};
use code_code_remote_protocol::test_files::SentPiece;
use code_code_remote_protocol::{Response, ServerMessage};

use super::Session;

/// Tests of the client, until they end.
pub(super) enum ClientTests {
    /// What this machine lacks of their files is looked up.
    Listed,
    /// Their files come.
    Offered(Arc<Offer>),
    /// They wait or run; dropping it stops them.
    Running { _task: Task<()> },
}

impl Session {
    /// The client offers the files `list` lists for `tests`: answers the hashes of those this
    /// machine lacks.
    pub(super) fn offer_tests(this: &Rc<RefCell<Self>>, id: u64, tests: u64, list: FileList) {
        this.borrow_mut().tests.insert(tests, ClientTests::Listed);
        let ide = this.borrow().ide();
        let taking = Box::pin(async move { Ide::take_test_files(&ide?, list).await });
        Self::answer_with(this, id, taking, move |session, taken| {
            let Some(listed) = session.tests.get_mut(&tests) else {
                anyhow::bail!("The tests were ended");
            };
            let (offer, missing) = taken?;
            *listed = ClientTests::Offered(Arc::new(offer));
            Ok(Response::MissingFiles(missing))
        });
    }

    fn offer(&self, tests: u64) -> anyhow::Result<Arc<Offer>> {
        match self.tests.get(&tests) {
            Some(ClientTests::Offered(offer)) => Ok(offer.clone()),
            _ => anyhow::bail!("No files were offered for those tests"),
        }
    }

    /// Keep `pieces` of the files of `tests`.
    pub(super) fn keep_test_files(&self, tests: u64, pieces: Vec<SentPiece>) -> LocalFuture<anyhow::Result<Response>> {
        let offer = self.offer(tests);
        Box::pin(async move {
            let offer = offer?;
            runtime::background(move || pieces.into_iter().try_for_each(|piece| offer.keep(&piece.read()?))).await?;
            Ok(Response::Reply(Reply::Done))
        })
    }

    /// Run `sent` on the files of `tests`, all here: the client hears how they go, and why they
    /// do not when they cannot.
    pub(super) fn run_tests(this: &Rc<RefCell<Self>>, tests: u64, sent: SentTests) -> anyhow::Result<Response> {
        let mut session = this.borrow_mut();
        let (offer, ide, caller) = (session.offer(tests)?, session.ide()?, session.caller.clone());
        let weak = Rc::downgrade(this);
        let task = runtime::spawn(async move {
            let say = |heard: Vec<TestsHeard>| {
                if let Some(session) = weak.upgrade() {
                    session.borrow().send(ServerMessage::TestsHeard { tests, heard });
                }
            };
            match Ide::run_sent_tests(&ide, offer, &caller, sent).await {
                Ok(hears) => {
                    while let Ok(first) = hears.recv().await {
                        say(std::iter::once(first).chain(std::iter::from_fn(|| hears.try_recv().ok())).collect());
                    }
                }
                Err(error) => say(vec![TestsHeard::Ended(TestRunEnd::NotStarted(format!("{error:#}")))]),
            }
        });
        session.tests.insert(tests, ClientTests::Running { _task: task });
        Ok(Response::Reply(Reply::Done))
    }
}
