//! Closing a thread with everything it started: its agent and, where the program showing
//! the chat has one of its own for it, its workspace ([`ThreadCloser`]), and the threads its
//! agent or the user's side questions started. What still runs, of it or of those, keeps them open until the user, asked in a dialog, agrees to end it.

use std::rc::Rc;

pub use agent_chat_model::closing::Question;
use agent_chat_model::closing::close_at_host;
pub use agent_chat_model::threads::closing_as_idle;
use agent_chat_model::threads::row_title;
use gpui_kit::component::WindowExt as _;
use gpui_kit::component::button::ButtonVariant;
use gpui_kit::component::v_flex;
use gpui_kit::{App, AsyncApp, Context, Entity, InteractiveElement as _, ParentElement as _, SharedString, StatefulInteractiveElement as _, Styled as _, Task, TestSupportExt as _, Window, div, px};
use loft_client::Client;
use loft_protocol::{ThreadActivity, ThreadId};

use crate::store::AppStore;

/// The tallest the list of what still runs is, in pixels; it scrolls past it.
const RUNNING_HEIGHT: f32 = 200.;

/// How the program showing a chat closes its threads, when more than the agent ends with
/// one (code-code, on the machine of the thread's project, which has its workspace);
/// without it the chat closes them at its host.
pub trait ThreadCloser {
    /// Close `thread` with everything it started. While something of it still runs, or is
    /// unsaved, or of a thread started from it, it stays open unless `stop` says to end that; the task answers what.
    fn close(&self, thread: ThreadId, stop: bool, cx: &mut App) -> Task<anyhow::Result<Vec<String>>>;
}

/// Closes a thread at the chat's host, ending its agent.
struct AtHost(Option<Client>);

impl ThreadCloser for AtHost {
    fn close(&self, thread: ThreadId, stop: bool, cx: &mut App) -> Task<anyhow::Result<Vec<String>>> {
        let client = self.0.clone();
        cx.spawn(async move |_| {
            let client = client.ok_or_else(|| anyhow::anyhow!("The machine is not connected"))?;
            close_at_host(&client, thread, stop).await
        })
    }
}

/// A thread the user closes.
#[derive(Clone)]
pub struct ThreadClose {
    /// A client of the thread's host.
    store: Entity<AppStore>,
    closer: Rc<dyn ThreadCloser>,
    thread: ThreadId,
    /// The chat of `store` shows it: its next active thread shows in its place.
    shows_next: bool,
}

impl ThreadClose {
    /// Closing `thread`, of the host `store` is a client of, through `closer`.
    pub fn new(store: Entity<AppStore>, closer: Rc<dyn ThreadCloser>, thread: ThreadId) -> Self {
        Self { store, closer, thread, shows_next: false }
    }

    /// Closing `thread` of the chat of `store`.
    pub fn of_chat(store: Entity<AppStore>, thread: ThreadId, cx: &App) -> Self {
        let closer = store.read(cx).closer();
        Self::new(store, closer, thread)
    }

    /// Have the chat show its next active thread once this one closed.
    pub(crate) fn showing_next(mut self) -> Self {
        self.shows_next = true;
        self
    }

    /// Close it, asking in `window` first when something of it still runs.
    pub fn ask(self, window: &mut Window, cx: &mut App) {
        let closing = self.close(false, cx);
        window
            .spawn(cx, async move |cx| {
                let running = closing.await;
                if running.is_empty() {
                    return;
                }
                let _ = cx.update(|window, cx| self.confirm(running, window, cx));
            })
            .detach();
    }

    /// Ask whether `running` may end with it, then close it.
    fn confirm(self, running: Vec<String>, window: &mut Window, cx: &mut App) {
        let title = {
            let threads = &self.store.read(cx).workspace.threads;
            threads.iter().find(|thread| thread.id == self.thread).map(|thread| row_title(thread).to_owned()).unwrap_or_default()
        };
        let question = Question::new(&title, running);
        let (title, detail) = (SharedString::from(question.title), SharedString::from(question.detail));
        let running: Vec<SharedString> = question.running.into_iter().map(SharedString::from).collect();
        window.open_alert_dialog(cx, move |alert, _, _| {
            let close = self.clone();
            let lines = running.iter().map(|line| div().child(SharedString::from(format!("• {line}"))));
            let description = v_flex()
                .gap_2()
                .child(detail.clone())
                .child(div().id("still-running").test_support().max_h(px(RUNNING_HEIGHT)).overflow_y_scroll().children(lines));
            alert.title(title.clone()).description(description).show_cancel(true).ok_text("Close Thread").ok_variant(ButtonVariant::Danger).on_ok(move |_, _, cx| {
                close.close(true, cx).detach();
                true
            })
        });
    }

    /// Close it, ending what still runs when `stop`; the task says what does, for which it
    /// stays open.
    fn close(&self, stop: bool, cx: &mut App) -> Task<Vec<String>> {
        let Self { store, closer, thread, shows_next } = self;
        store.update(cx, |store, cx| store.close_through(closer.as_ref(), thread, stop, *shows_next, cx))
    }
}

/// Close each of `threads`, one after the other: two may share a workspace, which ends with
/// the last. One of which something still runs stays open, and so does the one it was
/// started from: they come as [`closing_as_idle`] gives them.
pub fn close_idle(threads: Vec<ThreadClose>, cx: &mut App) {
    cx.spawn(async move |cx: &mut AsyncApp| {
        for thread in threads {
            cx.update(|cx| thread.close(false, cx)).await;
        }
    })
    .detach();
}

impl AppStore {
    /// Have `closer` close this chat's threads.
    pub fn set_thread_closer(&mut self, closer: Rc<dyn ThreadCloser>) {
        self.thread_closer = Some(closer);
    }

    /// What closes this chat's threads.
    pub(crate) fn closer(&self) -> Rc<dyn ThreadCloser> {
        self.thread_closer.clone().unwrap_or_else(|| Rc::new(AtHost(self.client())))
    }

    /// Close `id` through `closer`, ending what still runs of it when `stop`; its next
    /// active thread shows after it when `shows_next`. The task says what still runs, for
    /// which it stays open: nothing once it closed, or could not, which the user is told.
    fn close_through(&mut self, closer: &dyn ThreadCloser, id: &ThreadId, stop: bool, shows_next: bool, cx: &mut Context<Self>) -> Task<Vec<String>> {
        self.closes.start(id.clone(), shows_next);
        let answer = closer.close(id.clone(), stop, cx);
        let id = id.clone();
        cx.spawn(async move |store, cx| {
            let answer = answer.await;
            store.update(cx, |store, cx| store.answered_close(&id, answer, cx)).unwrap_or_default()
        })
    }

    /// `answer` came for the close asked of thread `id`: what still runs, for which it
    /// stays open.
    fn answered_close(&mut self, id: &ThreadId, answer: anyhow::Result<Vec<String>>, cx: &mut Context<Self>) -> Vec<String> {
        let closed = matches!(&answer, Ok(running) if running.is_empty());
        if self.closes.answered(id, closed) {
            self.publish_active(id, ThreadActivity::Open, cx);
            // The workspace that showed with it ended with the close.
            if closed && self.requested_thread() == Some(id) {
                self.refresh_selection(cx);
            }
        }
        answer.unwrap_or_else(|error| {
            self.toast_error(format!("Could not close the thread: {error:#}"), cx);
            Vec::new()
        })
    }

    /// Close the active thread `id`, which nothing was done in: it goes at once.
    pub(crate) fn close_unused(&mut self, id: &ThreadId, cx: &mut Context<Self>) {
        self.close_through(self.closer().as_ref(), id, false, false, cx).detach();
    }
}
