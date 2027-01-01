//! Closing a thread with everything it started: its agent and, where the program showing
//! the chat has one of its own for it, its workspace ([`ThreadCloser`]), and the threads its
//! agent or the user's side questions started. What still runs, of it or of those, keeps them open until the user, asked in a dialog, agrees to end it.
//! Every list of the program's chats is without them from the start, and has them again when
//! they stay open.

use std::rc::Rc;

pub use agent_chat_model::closing::Question;
use agent_chat_model::active::{is_closed, now_ms};
use agent_chat_model::closing::{Closes, ClosingThreads, close_at_host, open_under};
pub use agent_chat_model::threads::closing_as_idle;
use agent_chat_model::threads::row_title;
use gpui_kit::component::WindowExt as _;
use gpui_kit::component::button::ButtonVariant;
use gpui_kit::component::v_flex;
use gpui_kit::{App, AppContext as _, AsyncApp, Context, Entity, Global, InteractiveElement as _, ParentElement as _, SharedString, StatefulInteractiveElement as _, Styled as _, Task, TestSupportExt as _, Window, div, px};
use loft_client::Client;
use loft_protocol::{ThreadActivity, ThreadId};

use crate::store::{AppStore, StoreEvent};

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

/// The threads closing in all the chats of the program.
struct ClosingHere {
    threads: ClosingThreads,
    /// Notifies when they change.
    changed: Entity<()>,
}

impl Global for ClosingHere {}

/// The closes of one more chat, or client watching a host, which `cx` is of: it is notified
/// when the threads closing in any of them change.
pub(crate) fn closes_of_program(cx: &mut Context<AppStore>) -> Closes {
    if !cx.has_global::<ClosingHere>() {
        let changed = cx.new(|_| ());
        cx.set_global(ClosingHere { threads: ClosingThreads::default(), changed });
    }
    let here = cx.global::<ClosingHere>();
    let (threads, changed) = (here.threads.clone(), here.changed.clone());
    cx.observe(&changed, |_, _, cx| cx.notify()).detach();
    Closes::sharing(threads)
}

/// The threads closing changed.
fn closing_changed(cx: &mut App) {
    let changed = cx.global::<ClosingHere>().changed.clone();
    changed.update(cx, |_, cx| cx.notify());
}

/// What the chat shows in place of a thread it showed, while that one closes.
pub(crate) struct StandIn {
    closing: ThreadId,
    /// `None` while the chat shows no thread.
    shown: Option<ThreadId>,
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

    /// Have the chat show its next active thread in place of this one.
    pub(crate) fn showing_next(mut self) -> Self {
        self.shows_next = true;
        self
    }

    /// Close it, asking in `window` first when something of it still runs. The lists are
    /// without it until then.
    pub fn ask(self, window: &mut Window, cx: &mut App) {
        self.start(cx);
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
                close.start(cx);
                close.close(true, cx).detach();
                true
            })
        });
    }

    /// Take it off the lists, and off the chat that shows it, before anyone is asked.
    fn start(&self, cx: &mut App) {
        self.store.update(cx, |store, cx| store.start_close(&self.thread, self.shows_next, cx));
    }

    /// Close it once [`Self::start`]ed, ending what still runs when `stop`; the task says
    /// what does, for which it stays open.
    fn close(&self, stop: bool, cx: &mut App) -> Task<Vec<String>> {
        self.store.update(cx, |store, cx| store.close_through(self.closer.as_ref(), &self.thread, stop, cx))
    }
}

/// Close `threads`, which leave the lists together and close one after the other: two may
/// share a workspace, which ends with the last. One of which something still runs stays
/// open, and so does the one it was started from: they come as [`closing_as_idle`] gives
/// them.
pub fn close_idle(threads: Vec<ThreadClose>, cx: &mut App) {
    for thread in &threads {
        thread.start(cx);
    }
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

    /// The threads the program's chats have closing.
    pub(crate) fn closing(&self) -> &ClosingThreads {
        self.closes.closing()
    }

    /// The chat opens `id`; whether the host is to hear it now, rather than after its close.
    pub(crate) fn opens(&mut self, id: &ThreadId, cx: &mut Context<Self>) -> bool {
        let was_closing = self.closing().has(id);
        let now = self.closes.opens(id);
        if was_closing {
            closing_changed(cx);
        }
        now
    }

    /// The chat was asked for `id`, which has it stay open when it only closes yet: one the
    /// host said is closed is there to be read.
    pub(crate) fn keep_open(&mut self, id: &ThreadId, cx: &mut Context<Self>) {
        let is_closed = self.workspace.thread(id).is_some_and(|thread| is_closed(thread, now_ms()));
        if self.closing().has(id) && !is_closed && self.selected.as_ref() != Some(id) {
            self.opens(id, cx);
        }
    }

    /// The user closes `id`: from now on the lists are without it and the threads under it.
    /// When the chat shows one of them, it shows another, its active thread used last in
    /// place of `id` when `shows_next`.
    fn start_close(&mut self, id: &ThreadId, shows_next: bool, cx: &mut Context<Self>) {
        let under = open_under(&self.workspace.threads, id);
        let left = self.selected.clone().filter(|shown| shown == id || under.contains(shown));
        let shows_next = shows_next && left.as_ref() == Some(id);
        self.closes.start(id.clone(), under, shows_next);
        if let Some(closing) = left {
            self.follow_close(shows_next, cx);
            self.stand_in = Some(StandIn { closing, shown: self.selected.clone() });
        }
        closing_changed(cx);
    }

    /// Show `next` in place of the thread that closes, of which the program showing the chat
    /// was told ([`StoreEvent::ActiveThreadClosed`]).
    pub fn select_next(&mut self, next: ThreadId, cx: &mut Context<Self>) {
        if let Some(stand_in) = &mut self.stand_in {
            stand_in.shown = Some(next.clone());
        }
        self.select_thread(next, cx);
    }

    /// Close `id`, whose close started, through `closer`, ending what still runs of it when
    /// `stop`. The task says what still runs, for which it stays open: nothing once it
    /// closed, or could not, which the user is told, or when it was opened again meanwhile.
    fn close_through(&mut self, closer: &dyn ThreadCloser, id: &ThreadId, stop: bool, cx: &mut Context<Self>) -> Task<Vec<String>> {
        if !self.closes.is_wanted(id) {
            self.end_close(id, false, cx);
            return Task::ready(Vec::new());
        }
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
        self.end_close(id, matches!(&answer, Ok(running) if running.is_empty()), cx);
        answer.unwrap_or_else(|error| {
            self.toast_error(format!("Could not close the thread: {error:#}"), cx);
            Vec::new()
        })
    }

    /// The close of `id` is over: it `closed` with those under it, or they stay open.
    fn end_close(&mut self, id: &ThreadId, closed: bool, cx: &mut Context<Self>) {
        let shown_closing = self.requested_thread().is_some_and(|shown| self.closing().has(shown));
        let reopened = self.closes.answered(id, closed);
        for thread in &reopened {
            self.publish_active(thread, ThreadActivity::Open, cx);
        }
        let shown_opens = self.requested_thread().is_some_and(|shown| match closed {
            // The workspace that showed with it ended with the close.
            true => reopened.contains(shown),
            false => shown_closing && !self.closing().has(shown),
        });
        if shown_opens {
            self.refresh_selection(cx);
        }
        self.show_again(cx);
        closing_changed(cx);
    }

    /// When the thread the chat showed stays open after all, show it again, unless the user
    /// chose another one since.
    fn show_again(&mut self, cx: &mut Context<Self>) {
        let Some(StandIn { closing, shown }) = self.stand_in.take_if(|stand_in| !self.closes.is_unanswered(&stand_in.closing)) else {
            return;
        };
        if self.closing().has(&closing) || self.selected != shown {
            return;
        }
        match shown {
            Some(_) => self.select_thread(closing, cx),
            None => cx.emit(StoreEvent::ThreadStaysOpen { thread_id: closing }),
        }
    }

    /// Close the active thread `id`, which nothing was done in: it goes at once.
    pub(crate) fn close_unused(&mut self, id: &ThreadId, cx: &mut Context<Self>) {
        self.closes.start(id.clone(), Vec::new(), false);
        closing_changed(cx);
        self.close_through(self.closer().as_ref(), id, false, cx).detach();
    }
}
