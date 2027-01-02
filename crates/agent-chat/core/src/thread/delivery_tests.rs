//! Messages their client named, sent more than once ([`Request::DeliverMessage`]).

use std::path::{Path, PathBuf};
use std::time::Duration;

use loft_harness::{Capabilities, Harness, SessionEnds};
use loft_protocol::Request;
use loft_store::Store;

use super::permission_tests::next;
use super::*;

/// An agent the tests play, which takes messages into its turn when `steer`.
struct Agent {
    steer: bool,
    opened: mpsc::UnboundedSender<SessionEnds>,
}

impl Harness for Agent {
    fn id(&self) -> HarnessId {
        HarnessId("played".into())
    }

    fn capabilities(&self) -> Capabilities {
        Capabilities { steer: self.steer, compact: true, ..Capabilities::default() }
    }

    fn open_session(&self, _: SessionConfig) -> anyhow::Result<SessionHandle> {
        let (handle, ends) = SessionHandle::pair();
        self.opened.send(ends).unwrap();
        Ok(handle)
    }
}

/// A thread kept on disk, whose host can start again.
struct Kept {
    dir: tempfile::TempDir,
    core: Arc<Core>,
    id: ThreadId,
    steer: bool,
    opened: mpsc::UnboundedReceiver<SessionEnds>,
}

fn host(dir: &Path, steer: bool) -> (Arc<Core>, mpsc::UnboundedReceiver<SessionEnds>) {
    let mut opts = crate::CoreOptions { chats_dir: PathBuf::from(dir), attachments_dir: dir.join("attachments"), ..Default::default() };
    opts.config.titles.generate = false;
    opts.config.threads.compact_when_idle = true;
    opts.config.threads.compact_idle_minutes = 0;
    let (tx, opened) = mpsc::unbounded_channel();
    let store = Store::open(&dir.join("host.db")).unwrap();
    (Core::new(store, vec![Arc::new(Agent { steer, opened: tx })], opts), opened)
}

impl Kept {
    async fn new(steer: bool) -> Self {
        let dir = tempfile::tempdir().unwrap();
        let (core, opened) = host(dir.path(), steer);
        let harness = HarnessId("played".into());
        let Response::Thread { thread } = core.handle(Request::CreateChat { harness }).await.unwrap() else {
            panic!("no chat");
        };
        Self { dir, core, id: thread.id, steer, opened }
    }

    /// The host after it ended and started again.
    async fn restarted(self) -> Self {
        self.core.shutdown().await;
        let (core, opened) = host(self.dir.path(), self.steer);
        Self { core, opened, ..self }
    }

    fn message(&self, name: &str, delivery: Delivery) -> Request {
        Request::DeliverMessage {
            thread_id: self.id.clone(),
            message_id: MessageId(name.into()),
            delivery,
            workspace_revision: None,
            text: name.into(),
            attachments: Vec::new(),
        }
    }

    async fn deliver(&self, name: &str, delivery: Delivery) {
        assert_eq!(self.core.handle(self.message(name, delivery)).await.unwrap(), Response::Ok, "{name}");
    }

    async fn deliver_again(&self, name: &str, delivery: Delivery) {
        assert_eq!(self.core.handle(self.message(name, delivery)).await.unwrap(), Response::TakenBefore, "{name}");
    }

    /// The agent of the message sent just now, its turn started.
    async fn agent(&mut self) -> SessionEnds {
        let mut session = tokio::time::timeout(Duration::from_secs(5), self.opened.recv()).await.unwrap().unwrap();
        turn_starts(&mut session).await;
        session
    }

    /// The agent at rest after a first turn that left enough in its context for the next
    /// message to compact it.
    async fn worth_compacting(&mut self) -> SessionEnds {
        self.deliver("first", Delivery::NextTurn).await;
        let agent = self.agent().await;
        agent.emit(HarnessEvent::SessionReady { native_session_id: "session".into(), model: None, slash_commands: Vec::new(), models: Vec::new() });
        agent.emit(HarnessEvent::ContextUsed(loft_protocol::ContextUse { tokens: 1_000_000, window: None }));
        agent.emit(completed());
        self.until_stands("first", ThreadStatus::Idle, ItemStatus::Completed).await;
        agent
    }

    async fn stop(&self, send_held: bool) {
        self.core.handle(Request::Interrupt { thread_id: self.id.clone(), send_held }).await.unwrap();
    }

    /// Wait until the thread is `thread` and its message `name` is `message`.
    async fn until_stands(&self, name: &str, thread: ThreadStatus, message: ItemStatus) {
        let mut stands = None;
        for _ in 0..500 {
            let (now, items) = self.core.with_store(|store| Ok((store.thread(&self.id)?.unwrap().status, store.items(&self.id)?))).unwrap();
            let item = items.into_iter().find(|item| message_id(item.clone()) == Some(MessageId(name.into())));
            stands = Some((now, item.map(|item| item.status)));
            if stands == Some((thread, Some(message))) {
                return;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        panic!("{name} stands {stands:?}, not {thread:?} and {message:?}");
    }

    /// The names of the messages in the conversation, then of those in the queue.
    fn holds(&self) -> (Vec<String>, Vec<String>) {
        let (items, queue) = self.core.with_store(|store| Ok((store.items(&self.id)?, store.queue(&self.id)?))).unwrap();
        let named = |id: MessageId| id.0;
        (items.into_iter().filter_map(message_id).map(named).collect(), queue.into_iter().filter_map(|message| message.message_id).map(named).collect())
    }

    fn holds_once(&self, said: &[&str], queued: &[&str]) {
        let names = |names: &[&str]| names.iter().map(|name| name.to_string()).collect::<Vec<_>>();
        assert_eq!(self.holds(), (names(said), names(queued)));
    }
}

async fn turn_starts(session: &mut SessionEnds) -> String {
    loop {
        if let SessionCommand::StartTurn(input) = next(&mut session.commands).await {
            session.emit(HarnessEvent::TurnStarted);
            return input.text;
        }
    }
}

fn completed() -> HarnessEvent {
    HarnessEvent::TurnCompleted { status: TurnStatus::Completed, usage: None, error: None }
}

fn stopped() -> HarnessEvent {
    HarnessEvent::TurnCompleted { status: TurnStatus::Interrupted, usage: None, error: None }
}

async fn is_stopped(session: &mut SessionEnds) {
    while !matches!(next(&mut session.commands).await, SessionCommand::Interrupt) {}
}

#[tokio::test]
async fn a_message_sent_again_is_taken_once_wherever_it_is_by_then() {
    let mut kept = Kept::new(true).await;
    kept.deliver("first", Delivery::NextTurn).await;
    let mut agent = kept.agent().await;
    kept.deliver_again("first", Delivery::NextTurn).await;
    kept.deliver("second", Delivery::Queue).await;
    kept.deliver("steered", Delivery::Steer).await;
    kept.deliver_again("second", Delivery::Queue).await;
    kept.deliver_again("steered", Delivery::Steer).await;
    kept.holds_once(&["first", "steered"], &["second"]);

    agent.emit(completed());
    assert_eq!(turn_starts(&mut agent).await.lines().next(), Some("second"));
    for name in ["first", "second", "steered"] {
        kept.deliver_again(name, Delivery::Queue).await;
    }
    kept.holds_once(&["first", "steered", "second"], &[]);
}

#[tokio::test]
async fn a_message_sent_again_at_the_same_time_is_taken_once() {
    let mut kept = Kept::new(false).await;
    let sent: Vec<_> = (0..20)
        .map(|_| {
            let (core, message) = (kept.core.clone(), kept.message("only", Delivery::NextTurn));
            tokio::spawn(async move { core.handle(message).await })
        })
        .collect();
    let mut taken = 0;
    for sent in sent {
        taken += usize::from(sent.await.unwrap().unwrap() == Response::Ok);
    }
    assert_eq!(taken, 1);
    kept.agent().await;
    kept.holds_once(&["only"], &[]);
}

#[tokio::test]
async fn a_message_sent_again_is_known_after_the_host_restarts() {
    let mut kept = Kept::new(false).await;
    kept.deliver("said", Delivery::NextTurn).await;
    let agent = kept.agent().await;
    kept.deliver("queued", Delivery::Queue).await;
    kept.deliver("dropped", Delivery::Queue).await;
    let dropped = kept.core.with_store(|store| store.queue(&kept.id)).unwrap()[1].id;
    kept.core.handle(Request::Dequeue { thread_id: kept.id.clone(), id: dropped }).await.unwrap();
    drop(agent);

    let kept = kept.restarted().await;
    for name in ["said", "queued", "dropped"] {
        kept.deliver_again(name, Delivery::NextTurn).await;
    }
    kept.holds_once(&["said"], &["queued"]);
}

#[tokio::test]
async fn a_message_is_queued_when_the_agent_cannot_take_it_now() {
    let mut kept = Kept::new(false).await;
    kept.deliver("first", Delivery::Steer).await;
    let agent = kept.agent().await;
    kept.deliver("next", Delivery::NextTurn).await;
    kept.deliver("steered", Delivery::Steer).await;
    kept.holds_once(&["first"], &["next", "steered"]);
    drop(agent);
}

#[tokio::test]
async fn a_message_leaves_the_queue_as_it_joins_the_conversation() {
    let mut kept = Kept::new(false).await;
    kept.deliver("first", Delivery::NextTurn).await;
    let agent = kept.agent().await;
    kept.deliver("second", Delivery::Queue).await;
    let mut bus = kept.core.subscribe();
    agent.emit(completed());
    loop {
        let heard = tokio::time::timeout(Duration::from_secs(5), bus.recv()).await.unwrap().unwrap();
        if let crate::BusMsg::Event(event) = heard
            && let Event::ItemUpserted { item } = &event.event
            && message_id(item.clone()).is_some()
        {
            break;
        }
    }
    kept.holds_once(&["first", "second"], &[]);
}

#[tokio::test]
async fn a_refused_message_is_taken_when_it_is_sent_again() {
    let mut kept = Kept::new(false).await;
    let Request::DeliverMessage { thread_id, message_id, delivery, text, attachments, .. } = kept.message("moved", Delivery::NextTurn) else {
        unreachable!();
    };
    let elsewhere = Request::DeliverMessage { thread_id, message_id, delivery, text, attachments, workspace_revision: Some(99) };
    assert_eq!(kept.core.handle(elsewhere).await.unwrap_err().code, ErrorCode::Conflict);
    kept.holds_once(&[], &[]);
    kept.deliver("moved", Delivery::NextTurn).await;
    kept.agent().await;
    kept.holds_once(&["moved"], &[]);
}

#[tokio::test]
async fn a_message_leaves_no_draft_of_it_in_the_thread() {
    let mut kept = Kept::new(true).await;
    kept.deliver("first", Delivery::NextTurn).await;
    let agent = kept.agent().await;
    let drafts = [("queued", Delivery::Queue, None), ("steered", Delivery::Steer, None), ("other", Delivery::Queue, Some("typed since"))];
    for (name, delivery, left) in drafts {
        let text = left.unwrap_or(name).to_owned();
        kept.core.handle(Request::SetDraft { thread_id: kept.id.clone(), text }).await.unwrap();
        kept.deliver(name, delivery).await;
        let thread = kept.core.with_store(|store| store.thread(&kept.id)).unwrap().unwrap();
        assert_eq!(thread.draft.as_deref(), left, "{name}");
    }
    drop(agent);
}

#[tokio::test]
async fn stopping_the_compaction_sends_the_message_it_held() {
    let mut kept = Kept::new(true).await;
    let mut agent = kept.worth_compacting().await;
    kept.deliver("held", Delivery::NextTurn).await;
    assert_eq!(turn_starts(&mut agent).await, "/compact");
    kept.deliver("joined", Delivery::Steer).await;
    for name in ["held", "joined"] {
        kept.until_stands(name, ThreadStatus::Running, ItemStatus::InProgress).await;
    }

    kept.stop(true).await;
    is_stopped(&mut agent).await;
    agent.emit(stopped());
    assert_eq!(turn_starts(&mut agent).await, "held\n\njoined");
    for name in ["held", "joined"] {
        kept.until_stands(name, ThreadStatus::Running, ItemStatus::Completed).await;
    }

    kept.stop(true).await;
    is_stopped(&mut agent).await;
    agent.emit(stopped());
    kept.until_stands("held", ThreadStatus::Idle, ItemStatus::Completed).await;
}

#[tokio::test]
async fn a_stop_before_the_agent_compacts_sends_the_message() {
    let mut kept = Kept::new(true).await;
    let mut agent = kept.worth_compacting().await;
    kept.deliver("held", Delivery::NextTurn).await;
    kept.stop(true).await;
    if turn_starts(&mut agent).await == "/compact" {
        is_stopped(&mut agent).await;
        agent.emit(stopped());
        assert_eq!(turn_starts(&mut agent).await, "held");
    }
    kept.until_stands("held", ThreadStatus::Running, ItemStatus::Completed).await;
}

#[tokio::test]
async fn stopping_the_turn_while_it_compacts_keeps_the_message_from_the_agent() {
    for stops in [&[false][..], &[true, true]] {
        let mut kept = Kept::new(true).await;
        let mut agent = kept.worth_compacting().await;
        kept.deliver("held", Delivery::NextTurn).await;
        assert_eq!(turn_starts(&mut agent).await, "/compact");
        for send_held in stops {
            kept.stop(*send_held).await;
            is_stopped(&mut agent).await;
        }
        agent.emit(completed());
        kept.until_stands("held", ThreadStatus::Idle, ItemStatus::Failed).await;
    }
}

#[tokio::test]
async fn a_message_held_when_the_host_ends_never_reached_the_agent() {
    let mut kept = Kept::new(true).await;
    let mut agent = kept.worth_compacting().await;
    kept.deliver("held", Delivery::NextTurn).await;
    assert_eq!(turn_starts(&mut agent).await, "/compact");
    drop(agent);
    let kept = kept.restarted().await;
    kept.core.recover().unwrap();
    kept.until_stands("held", ThreadStatus::Idle, ItemStatus::Failed).await;
}
