//! A message shows as soon as it is written, with how far it is on its way to the agent, and
//! waits on the phone while the machine is gone.

use agent_chat_ui::outbox::Checks;
use agent_chat_ui::store::{AppStore, Row};

use super::*;

/// What stands in place of the checks while a message waits for the machine.
const WAITS: &str = "Not sent yet: it goes by itself as soon as the machine answers";

impl Fixture {
    /// The scripted conversation, shown, its agent waiting for an approval: what is written
    /// waits in its queue.
    fn at_work(cx: &mut TestAppContext) -> (Self, Watcher) {
        let fixture = Self::start(cx, Layout::Phone, Some(FINGERPRINT), None, |_| None);
        let mut watcher = fixture.runtime.block_on(Watcher::of(fixture.machine.host()));
        let project = fixture.the_project_named(PROJECT);
        fixture.ask(Ask::Project { machine: fixture.profile.id.clone(), project }, cx);
        fixture.tap(fixture.conversation(), cx);
        fixture.runtime.block_on(watcher.until(|model| open_request(model).is_some()));
        fixture.wait("stop", false, cx);
        (fixture, watcher)
    }

    fn write(&self, text: &str, cx: &mut TestAppContext) {
        self.tap("input-state", cx);
        self.type_text(text, cx);
        self.tap("send", cx);
    }

    fn chat_store(&self, cx: &App) -> Entity<AppStore> {
        let (_, project) = self.phone.read(cx).shown_project().unwrap();
        project.read(cx).chat_store().unwrap().clone()
    }

    /// The names of the messages of the conversation shown which the host has not confirmed.
    fn unsent(&self, cx: &mut TestAppContext) -> Vec<String> {
        cx.update(|cx| {
            let state = self.chat_store(cx).read(cx).selected_thread().unwrap();
            let rows = &state.read(cx).rows;
            rows.iter()
                .filter_map(|row| match row {
                    Row::Unsent { id, .. } => Some(id.to_string()),
                    _ => None,
                })
                .collect()
        })
    }

    /// The name of the only message not confirmed, once there is one.
    pub(super) fn only_unsent(&self, cx: &mut TestAppContext) -> String {
        cx.run_until_parked();
        let unsent = self.unsent(cx);
        assert_eq!(unsent.len(), 1);
        unsent.into_iter().next().unwrap()
    }

    /// Wait until the machine confirmed all that was written.
    pub(super) fn until_confirmed(&self, cx: &mut TestAppContext) {
        let deadline = Instant::now() + PATIENCE;
        while !self.unsent(cx).is_empty() {
            assert!(Instant::now() < deadline, "the machine confirmed nothing");
            cx.run_until_parked();
            std::thread::sleep(Duration::from_millis(10));
        }
    }

    /// The machine went away, and the phone noticed.
    fn lose(&self, cx: &mut TestAppContext) {
        self.machine.set_off(true);
        self.wait_connection("unreachable", |connection| matches!(connection, Connection::Unreachable { .. }), cx);
    }

    /// Wait until the phone and its chat reach the machine again.
    pub(super) fn reach_again(&self, cx: &mut TestAppContext) {
        self.machine.set_off(false);
        let deadline = Instant::now() + PATIENCE;
        while !self.connection(cx).is_online() || cx.update(|cx| self.chat_store(cx).read(cx).client().is_none()) {
            assert!(Instant::now() < deadline, "the machine was not reached again");
            cx.executor().advance_clock(Duration::from_secs(1));
            cx.run_until_parked();
            std::thread::sleep(Duration::from_millis(10));
        }
    }

    /// Wait until the element `id` says `label`.
    fn wait_label(&self, id: String, label: &str, cx: &mut TestAppContext) {
        let id = SharedString::from(id);
        self.wait(id.clone(), false, cx);
        cx.update_window(self.window, |_, window, _| assert_eq!(window.find(id).label(), Some(label))).unwrap();
    }
}

#[gpui_kit::test]
fn a_message_shows_before_the_machine_answers(cx: &mut TestAppContext) {
    let (fixture, mut watcher) = Fixture::at_work(cx);
    fixture.machine.hold_chats(true);
    fixture.write("Then push it", cx);
    let unsent = fixture.only_unsent(cx);
    fixture.wait_label(format!("checks-{unsent}"), Checks::One.label(), cx);

    fixture.machine.hold_chats(false);
    fixture.until_confirmed(cx);
    let queued = fixture.runtime.block_on(watcher.until(|model| !model.queue.is_empty())).queue[0].id;
    fixture.wait_label(format!("checks-queued-{queued}"), Checks::Two.label(), cx);
}

#[gpui_kit::test]
fn an_answer_lost_with_the_machine_does_not_double_the_message(cx: &mut TestAppContext) {
    let (fixture, mut watcher) = Fixture::at_work(cx);
    fixture.machine.hold_chats(true);
    fixture.write("Then push it", cx);
    fixture.runtime.block_on(watcher.until(|model| !model.queue.is_empty()));
    let unsent = fixture.only_unsent(cx);
    fixture.lose(cx);
    fixture.wait_label(format!("unsent-state-{unsent}"), WAITS, cx);

    fixture.machine.hold_chats(false);
    fixture.reach_again(cx);
    fixture.until_confirmed(cx);
    fixture.settle(cx);
    assert_eq!(fixture.runtime.block_on(watcher.until(|_| true)).queue.len(), 1);
}

#[gpui_kit::test]
fn what_waits_for_the_machine_can_be_changed_and_outlives_the_app(cx: &mut TestAppContext) {
    let (fixture, mut watcher) = Fixture::at_work(cx);
    fixture.lose(cx);
    fixture.write("Then push", cx);
    let unsent = fixture.only_unsent(cx);
    fixture.wait_label(format!("unsent-state-{unsent}"), WAITS, cx);
    fixture.tap(SharedString::from(format!("unsent-edit-{unsent}")), cx);
    fixture.until_confirmed(cx);
    fixture.write(" it", cx);
    fixture.write("Never mind", cx);
    cx.run_until_parked();
    let last = fixture.unsent(cx).pop().unwrap();
    fixture.tap(SharedString::from(format!("unsent-drop-{last}")), cx);
    fixture.only_unsent(cx);

    fixture.machine.set_off(false);
    let fixture = fixture.restart(cx);
    fixture.wait("model-picker", false, cx);
    let queue = &fixture.runtime.block_on(watcher.until(|model| !model.queue.is_empty())).queue;
    assert_eq!(queue.iter().map(|message| message.text.as_str()).collect::<Vec<_>>(), ["Then push it"]);
    fixture.until_confirmed(cx);
}
