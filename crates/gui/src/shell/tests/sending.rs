//! A message shows as soon as it is written, with how far it is on its way to the agent, and
//! reaches the agent once whatever becomes of the connection.

use agent_chat_ui::outbox::{Checks, LOOK_EVERY, keep_unsent_in};
use agent_chat_ui::store::Row;
use gpui_kit::SharedString;
use loft_protocol::Request;

use super::*;

/// The message the agent works on until it is interrupted.
const LONG_WORK: &str = "Wait for interrupt";

/// Longer than the chat waits before it connects again.
const A_WHILE: Duration = Duration::from_secs(3);

impl Fixture {
    /// The window with a new thread, which shows.
    fn with_thread(cx: &mut TestAppContext) -> (Self, ThreadId) {
        let fixture = Self::start(cx);
        let id = fixture.new_thread(cx);
        fixture.until_both_show(&id, &fixture.app, cx);
        (fixture, id)
    }

    /// Type `text` in the composer of the thread `id`, and press Enter.
    fn write(&self, id: &ThreadId, text: &str, cx: &mut TestAppContext) {
        self.click(SharedString::from(format!("thread-composer-{id}")), cx);
        cx.update_window(self.window, |_, window, cx| {
            window.input(text, cx);
            window.press("enter", cx);
        })
        .unwrap();
    }

    /// The names of the messages of the thread shown which the host has not confirmed.
    fn unsent(&self, cx: &App) -> Vec<String> {
        let state = self.store(&self.app, cx).and_then(|store| store.read(cx).selected_thread());
        let rows = state.iter().flat_map(|state| &state.read(cx).rows);
        rows.filter_map(|row| match row {
            Row::Unsent { id, .. } => Some(id.to_string()),
            _ => None,
        })
        .collect()
    }

    /// What is drawn of each message not confirmed: the words of its checks, or, without
    /// any, `Checks::None`'s.
    fn checks_of_unsent(&self, cx: &mut TestAppContext) -> Vec<String> {
        let unsent = cx.update(|cx| self.unsent(cx));
        cx.update_window(self.window, |_, window, cx| {
            window.render_frame(cx);
            unsent
                .iter()
                .map(|id| {
                    assert!(window.try_find(SharedString::from(format!("unsent-{id}"))).is_some(), "the message is not drawn");
                    let checks = window.try_find(SharedString::from(format!("checks-{id}")));
                    checks.map_or(Checks::None.label().to_owned(), |checks| checks.label().unwrap().to_owned())
                })
                .collect()
        })
        .unwrap()
    }

    /// Wait until the messages not confirmed show with `checks`, in the order written.
    fn until_unsent_show(&self, checks: &[Checks], cx: &mut TestAppContext) {
        let expected: Vec<&str> = checks.iter().map(|checks| checks.label()).collect();
        let deadline = Instant::now() + PATIENCE;
        loop {
            cx.run_until_parked();
            let shown = self.checks_of_unsent(cx);
            if shown == expected {
                return;
            }
            assert!(Instant::now() < deadline, "{shown:?} shows, not {expected:?}");
            std::thread::sleep(Duration::from_millis(10));
        }
    }

    fn cut_line(&self, cx: &mut TestAppContext) {
        self.way.line.send_replace(Line::Cut);
        self.until("the chat notices that the line is cut", cx, |this, cx| this.store(&this.app, cx).is_some_and(|store| store.read(cx).client().is_none()));
    }

    /// The line works again: the chat connects by itself.
    fn mend_line(&self, cx: &mut TestAppContext) {
        self.way.line.send_replace(Line::Open);
        let store = cx.update(|cx| self.store(&self.app, cx).unwrap());
        let deadline = Instant::now() + PATIENCE;
        while cx.update(|cx| store.read(cx).client().is_none()) {
            assert!(Instant::now() < deadline, "the chat did not connect again");
            cx.executor().advance_clock(A_WHILE);
            cx.run_until_parked();
            std::thread::sleep(Duration::from_millis(10));
        }
    }

    /// What the agent was told, without what the host adds to a message that waited for a turn.
    fn told(&self) -> Vec<String> {
        self.heard.lock().unwrap().iter().filter_map(|text| text.lines().next()).map(str::to_owned).collect()
    }

    /// Wait until the agent was told `messages`.
    fn until_told(&self, messages: &[&str], cx: &mut TestAppContext) {
        let deadline = Instant::now() + PATIENCE;
        while self.told() != messages {
            assert!(Instant::now() < deadline, "the agent was told {:?}, not {messages:?}", self.told());
            cx.run_until_parked();
            std::thread::sleep(Duration::from_millis(10));
        }
    }

    /// Wait until the thread shown has `messages`, all taken by the agent, and nothing
    /// unsent; the agent was told each once, in that order.
    fn until_agent_has(&self, messages: &[&str], cx: &mut TestAppContext) {
        self.until(&format!("the agent has {messages:?}"), cx, |this, cx| said(this, cx) == messages && this.unsent(cx).is_empty());
        self.until("the agent is done", cx, |this, cx| {
            let state = this.store(&this.app, cx).and_then(|store| store.read(cx).selected_thread());
            state.is_some_and(|state| state.read(cx).model.as_ref().is_some_and(|model| model.queue.is_empty() && model.thread.status == loft_protocol::ThreadStatus::Idle))
        });
        assert_eq!(self.told(), messages);
        let last = cx.update(|cx| {
            let state = self.store(&self.app, cx).unwrap().read(cx).selected_thread().unwrap();
            let items = &state.read(cx).model.as_ref().unwrap().items;
            items.iter().rfind(|item| matches!(item.body, ItemBody::UserMessage { .. })).unwrap().id.clone()
        });
        self.until_labelled(&format!("checks-{last}"), Checks::Blue.label(), cx);
    }

    /// Wait until the checks `id` are drawn, which say `meaning`.
    fn until_labelled(&self, id: &str, meaning: &str, cx: &mut TestAppContext) {
        let id = SharedString::from(id.to_owned());
        self.wait(id.clone(), false, cx);
        cx.update_window(self.window, |_, window, _| assert_eq!(window.find(id).label(), Some(meaning))).unwrap();
    }

    /// The name of the only message not confirmed.
    fn only_unsent(&self, cx: &mut TestAppContext) -> String {
        let unsent = cx.update(|cx| self.unsent(cx));
        assert_eq!(unsent.len(), 1);
        unsent.into_iter().next().unwrap()
    }

    /// What is said of the message `id`, not confirmed.
    fn state_of(&self, id: &str, cx: &mut TestAppContext) -> String {
        cx.update(|cx| {
            let state = self.store(&self.app, cx).unwrap().read(cx).selected_thread().unwrap();
            let rows = &state.read(cx).rows;
            rows.iter()
                .find_map(|row| match row {
                    Row::Unsent { id: name, standing } if name.as_str() == id => Some(standing.label()),
                    _ => None,
                })
                .unwrap()
        })
    }
}

/// What the user said in the thread shown, as the host has it.
fn said(fixture: &Fixture, cx: &App) -> Vec<String> {
    let state = fixture.store(&fixture.app, cx).and_then(|store| store.read(cx).selected_thread());
    let model = state.as_ref().and_then(|state| state.read(cx).model.as_ref());
    let items = model.iter().flat_map(|model| &model.items);
    items
        .filter_map(|item| match &item.body {
            ItemBody::UserMessage { text, .. } => Some(text.clone()),
            _ => None,
        })
        .collect()
}

#[gpui_kit::test]
fn a_message_shows_at_once_and_its_checks_follow_it(cx: &mut TestAppContext) {
    let (fixture, id) = Fixture::with_thread(cx);
    fixture.way.line.send_replace(Line::HoldsToHost);
    fixture.write(&id, "First", cx);
    assert_eq!(fixture.checks_of_unsent(cx), [Checks::One.label()]);
    assert!(fixture.heard.lock().unwrap().is_empty());

    fixture.way.line.send_replace(Line::Open);
    fixture.until_agent_has(&["First"], cx);

    fixture.write(&id, LONG_WORK, cx);
    fixture.until("the agent works", cx, |this, _| this.thread(&id).status == loft_protocol::ThreadStatus::Running);
    fixture.write(&id, "After it", cx);
    fixture.until("the message is in the queue", cx, |this, cx| this.unsent(cx).is_empty());
    let queued = cx.update(|cx| {
        let state = fixture.store(&fixture.app, cx).unwrap().read(cx).selected_thread().unwrap();
        let queue = &state.read(cx).model.as_ref().unwrap().queue;
        assert_eq!(queue.len(), 1);
        queue[0].id
    });
    fixture.until_labelled(&format!("checks-queued-{queued}"), "Queued", cx);
}

#[gpui_kit::test]
fn messages_the_host_never_got_go_in_order_when_it_is_back(cx: &mut TestAppContext) {
    let (fixture, id) = Fixture::with_thread(cx);
    fixture.way.line.send_replace(Line::HoldsToHost);
    fixture.write(&id, "First", cx);
    fixture.write(&id, "Second", cx);
    fixture.until_unsent_show(&[Checks::One, Checks::None], cx);
    fixture.cut_line(cx);
    fixture.write(&id, "Third", cx);
    fixture.until_unsent_show(&[Checks::None; 3], cx);
    assert!(fixture.heard.lock().unwrap().is_empty());

    fixture.mend_line(cx);
    fixture.until_agent_has(&["First", "Second", "Third"], cx);
}

#[gpui_kit::test]
fn a_message_the_host_got_is_not_doubled_when_its_answer_is_lost(cx: &mut TestAppContext) {
    let (fixture, id) = Fixture::with_thread(cx);
    fixture.way.line.send_replace(Line::HoldsFromHost);
    fixture.write(&id, "First", cx);
    fixture.until("the agent hears it", cx, |this, _| *this.heard.lock().unwrap() == ["First"]);
    fixture.until_unsent_show(&[Checks::One], cx);
    fixture.cut_line(cx);
    fixture.until_unsent_show(&[Checks::None], cx);

    fixture.mend_line(cx);
    fixture.until_agent_has(&["First"], cx);
}

#[gpui_kit::test]
fn unsent_messages_survive_a_restart(cx: &mut TestAppContext) {
    let kept = tempfile::tempdir().unwrap();
    cx.update(|cx| keep_unsent_in(kept.path(), cx));
    let (fixture, id) = Fixture::with_thread(cx);
    fixture.cut_line(cx);
    fixture.write(&id, "First", cx);
    fixture.write(&id, "Second", cx);
    fixture.until_unsent_show(&[Checks::None; 2], cx);

    fixture.click("toggle-chat", cx);
    let elsewhere = tempfile::tempdir().unwrap();
    fixture.way.line.send_replace(Line::Open);
    // A program the run that ended was starting has its lock a moment longer.
    let mut started = None;
    let another_run = |cx: &mut TestAppContext| {
        cx.update(|cx| keep_unsent_in(elsewhere.path(), cx));
        cx.run_until_parked();
        let lock = std::fs::File::open(kept.path().join("1").join("lock")).unwrap();
        lock.try_lock().unwrap();
        started = Some(lock);
        cx.update(|cx| keep_unsent_in(kept.path(), cx));
    };
    let fixture = fixture.restart_after(another_run, cx);
    fixture.until("the threads are known", cx, |this, cx| this.store(&this.app, cx).is_some_and(|store| store.read(cx).listed_threads().next().is_some()));
    assert!(fixture.told().is_empty());
    started.unwrap().unlock().unwrap();
    cx.executor().advance_clock(LOOK_EVERY);
    fixture.until_told(&["First", "Second"], cx);
    assert!(!fixture.shows("chat-panel", cx));
    fixture.click("toggle-chat", cx);
    fixture.until_agent_has(&["First", "Second"], cx);
}

#[gpui_kit::test]
fn a_message_the_host_refuses_stays_until_the_user_decides(cx: &mut TestAppContext) {
    let (fixture, id) = Fixture::with_thread(cx);
    fixture.cut_line(cx);
    fixture.write(&id, "First", cx);
    fixture.ask_host(Request::SetThreadWorkspace { thread_id: id.clone(), worktree: true, base: None, path: None });
    fixture.mend_line(cx);
    let name = fixture.only_unsent(cx);
    fixture.wait(SharedString::from(format!("unsent-again-{name}")), false, cx);
    assert!(fixture.state_of(&name, cx).starts_with("Not sent: "));
    cx.background_executor.advance_clock(A_WHILE);
    cx.run_until_parked();
    assert!(fixture.heard.lock().unwrap().is_empty());

    fixture.click(SharedString::from(format!("unsent-edit-{name}")), cx);
    fixture.until("nothing is left to send", cx, |this, cx| this.unsent(cx).is_empty());
    fixture.write(&id, " again", cx);
    fixture.until_agent_has(&["First again"], cx);
}

#[gpui_kit::test]
fn an_old_host_gets_a_message_of_unknown_fate_only_when_the_user_says_so(cx: &mut TestAppContext) {
    let (fixture, id) = Fixture::with_thread(cx);
    fixture.way.is_old.store(true, Ordering::Relaxed);
    fixture.write(&id, "First", cx);
    fixture.until_agent_has(&["First"], cx);

    fixture.way.line.send_replace(Line::HoldsToHost);
    fixture.write(&id, "Second", cx);
    fixture.until_unsent_show(&[Checks::One], cx);
    fixture.cut_line(cx);
    fixture.mend_line(cx);
    let name = fixture.only_unsent(cx);
    fixture.wait(SharedString::from(format!("unsent-again-{name}")), false, cx);
    cx.background_executor.advance_clock(A_WHILE);
    cx.run_until_parked();
    assert_eq!(*fixture.heard.lock().unwrap(), ["First"]);

    fixture.click(SharedString::from(format!("unsent-again-{name}")), cx);
    fixture.until_agent_has(&["First", "Second"], cx);
}
