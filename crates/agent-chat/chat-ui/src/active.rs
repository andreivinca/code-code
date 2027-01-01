//! The chat's active threads: the ones the user works with, represented by dots
//! in the thread switch, until closed. A thread becomes active when it shows or starts
//! working; it is unread when it finishes working while another thread shows; it
//! closes when the user closes it, or by itself after it sits idle for a day. The
//! program that shows the chat may keep them between sessions ([`ActiveThreads`]).

use std::rc::Rc;

pub use agent_chat_model::active::{ActiveDot, ActiveThread, ActiveThreads, DotState, KeptInMemory, ThreadSet, is_working, shown_dots};
use agent_chat_model::active::{dots_of, history_of, is_closed, is_worked_in, now_ms, opened, shared_threads, still_active, touched, with_records, without_idle};
use agent_chat_model::test_runs::{other_machine, short_progress};
use agent_chat_model::threads::{closing_as_idle, started_by};
use gpui_kit::assets::IconName;
use gpui_kit::component::{Icon, Sizable as _};
use gpui_kit::{AnyElement, Context, Hsla, InteractiveElement as _, IntoElement as _, ParentElement as _, Pixels, SharedString, StatefulInteractiveElement as _, Styled as _, TestSupportExt as _, div, px};
use loft_protocol::{Project, TestRunState, Thread, ThreadActivity, ThreadId, ThreadStatus};

use crate::assets::{CROWN_FILLING, FLASK_BESIDE_COMPUTER};
use crate::project_threads::ChatScope;
use crate::spinner::WaitingRing;
use crate::store::AppStore;
use crate::theme::Palette;

/// The width of a dot, and of the border of one that has it, in pixels.
pub const DOT_SIZE: f32 = 8.;
/// The size of the flask of a thread of test runs.
const FLASK_SIZE: f32 = 14.;
/// The size of the computer at the flask's corner.
const COMPUTER_SIZE: f32 = 8.;
const DOT_BORDER: f32 = 1.;

impl AppStore {
    /// Apply the chat's idle timeout to a saved list on a host watcher,
    /// even when the chat itself has not been opened this session.
    pub fn live_active_threads(&self, active: Vec<ActiveThread>, shown: Option<&ThreadId>) -> Vec<ActiveThread> {
        without_idle(active, &self.workspace.threads, shown, now_ms())
    }

    /// Whether the host has said which threads it has, since it was last connected to.
    pub fn knows_threads(&self) -> bool {
        self.ws_ready
    }

    /// Includes active threads so the switch can exclude them across all projects on the same host.
    pub fn history_of(&self, scope: &ChatScope, in_folder: impl Fn(&Project) -> bool, elsewhere: &[String]) -> Vec<ActiveDot> {
        history_of(&self.workspace, scope, in_folder, elsewhere)
    }

    /// The dots of the chat `scope` of the folder whose host project `in_folder` tells
    /// apart, which shows `shown`: one for each of its `active` threads, in their order,
    /// then one for each other thread at work, of those it lists: of the folder, which
    /// it holds, or started `elsewhere` (the ids of its threads in other folders). For
    /// a client watching the host for every chat of the machine.
    pub fn dots_of(
        &self,
        scope: &ChatScope,
        in_folder: impl Fn(&Project) -> bool,
        active: &[ActiveThread],
        elsewhere: &[String],
        shown: Option<&ThreadId>,
    ) -> Vec<ActiveDot> {
        let mut dots = dots_of(&self.workspace, scope, in_folder, active, elsewhere, shown);
        dots.retain(|dot| !self.closing().has(&dot.id));
        dots
    }
}

/// The dot shows status, within a golden border for a Lead's thread; a ring of dots, turning,
/// while the thread waits. The switch puts the selected thread first.
pub fn dot(state: DotState, p: &Palette) -> AnyElement {
    let bordered = |color| div().flex_none().size(px(DOT_SIZE)).rounded_full().border(px(DOT_BORDER)).border_color(color);
    if state.waits {
        let color = match (state.lead, state.unread()) {
            (true, _) => p.lead,
            (false, true) => p.info,
            (false, false) => p.muted_foreground,
        };
        return div().flex_none().size(px(DOT_SIZE)).child(WaitingRing::new(DOT_SIZE, color)).into_any_element();
    }
    if state.lead {
        return bordered(p.lead).children(filled_dot(state, DOT_SIZE - 2. * DOT_BORDER, p)).into_any_element();
    }
    filled_dot(state, DOT_SIZE, p).unwrap_or_else(|| bordered(p.muted_foreground).into_any_element())
}

/// What a thread's row starts with: its dot, or, for a thread of test runs, a flask in the
/// color of the run that goes on, or of how the last one ended, with a small computer at its
/// corner when that run is on another machine than the project.
pub fn mark(thread: &ActiveDot, p: &Palette) -> AnyElement {
    let Some(tests) = &thread.tests else {
        return dot(thread.state, p);
    };
    let color = match &tests.last {
        _ if !tests.under_way.is_empty() => p.accent,
        Some(last) if matches!(last.state, TestRunState::Failed | TestRunState::NotStarted) => p.danger,
        _ => p.muted_foreground,
    };
    let computer = other_machine(tests).map(|_| Icon::new(IconName::Monitor).absolute().bottom(px(-2.)).right(px(-4.)).with_size(px(COMPUTER_SIZE)).text_color(p.foreground));
    let flask = match computer {
        Some(_) => Icon::empty().path(FLASK_BESIDE_COMPUTER),
        None => Icon::new(IconName::FlaskConical),
    };
    let flask = flask.with_size(px(FLASK_SIZE)).text_color(color);
    // Wider than the room of a dot, which the rows of other threads keep.
    div().flex_none().size(px(DOT_SIZE)).flex().items_center().justify_center()
        .child(div().relative().flex_none().size(px(FLASK_SIZE)).child(flask).children(computer))
        .into_any_element()
}

/// How far the test run of `thread` that goes on is; `None` when it has none.
pub fn tests_progress(thread: &ActiveDot, p: &Palette) -> Option<AnyElement> {
    let progress = short_progress(thread.tests.as_ref()?)?;
    let row = div().id(SharedString::from(format!("tests-progress-{}", thread.id.0))).aria_label(progress.clone()).test_support();
    Some(row.flex_none().text_xs().text_color(p.accent).child(progress).into_any_element())
}

/// The status of `state` as a filled dot of `size`; `None` when there is none to tell.
fn filled_dot(state: DotState, size: f32, p: &Palette) -> Option<AnyElement> {
    in_status_color(state, p, move |color| div().flex_none().size(px(size)).rounded_full().bg(color).into_any_element())
}

/// What `draw` makes in the color that tells the status of `state`, pulsing while its agent
/// works; `None` when there is nothing to tell.
fn in_status_color(state: DotState, p: &Palette, draw: impl FnOnce(Hsla) -> AnyElement + 'static) -> Option<AnyElement> {
    let color = match state.status {
        ThreadStatus::WaitingApproval => p.warning,
        ThreadStatus::Running => p.accent,
        ThreadStatus::Error => p.danger,
        _ if state.unread() => p.info,
        _ => return None,
    };
    Some(match state.status {
        ThreadStatus::Running => crate::items::pulsing(move |opacity| draw(color.opacity(opacity))),
        _ => draw(color),
    })
}

/// The crown of a Lead, of `size`: golden, and filled as the dot of `state`, the one of its
/// threads that tells the most.
pub fn lead_crown(state: Option<DotState>, size: Pixels, p: &Palette) -> AnyElement {
    let layer = move |icon: Icon, color| icon.absolute().top_0().left_0().with_size(size).text_color(color);
    let filling = state.and_then(|state| in_status_color(state, p, move |color| layer(Icon::empty().path(CROWN_FILLING), color).into_any_element()));
    div().relative().flex_none().size(size).children(filling).child(layer(Icon::new(IconName::Crown), p.lead)).into_any_element()
}

impl AppStore {
    /// Have `threads` keep the chat's active threads, in place of keeping them only
    /// while the chat is open.
    pub fn set_active_threads(&mut self, threads: Rc<dyn ActiveThreads>) {
        self.active = threads;
    }

    /// The active threads kept for the chat, but those closing.
    pub(crate) fn open_threads(&self) -> Vec<ActiveThread> {
        let mut active = self.active.list();
        active.retain(|entry| !self.closing().has(&entry.id));
        active
    }

    /// The active threads the chat lists, the latest to become active first.
    pub fn active_threads(&self) -> Vec<(ActiveThread, &Thread)> {
        with_records(self.open_threads(), &self.workspace.threads).filter(|(_, thread)| self.lists(thread)).collect()
    }

    /// Whether the thread `id` is closed, or closing: the chat shows its conversation,
    /// without a composer, till [`Self::reopen`].
    pub fn is_closed(&self, id: &ThreadId) -> bool {
        let Some(thread) = self.workspace.threads.iter().find(|thread| thread.id == *id) else {
            return false;
        };
        match self.closing().has(id) {
            true => is_worked_in(thread),
            false => is_closed(thread, now_ms()) && !self.is_active(id),
        }
    }

    /// Whether `id` is one of the chat's active threads.
    pub(crate) fn is_active(&self, id: &ThreadId) -> bool {
        self.active.list().iter().any(|entry| entry.id == *id)
    }

    /// Make the closed thread shown active again, in the workspace it works in.
    pub fn reopen(&mut self, cx: &mut Context<Self>) {
        let Some(id) = self.selected.clone() else {
            return;
        };
        self.active.set(opened(self.active.list(), &id, now_ms()));
        self.publish_active(&id, ThreadActivity::Open, cx);
        self.refresh_selection(cx);
        cx.notify();
    }

    pub(crate) fn publish_active(&mut self, id: &ThreadId, activity: ThreadActivity, cx: &mut Context<Self>) {
        if activity == ThreadActivity::Open && !self.opens(id, cx) {
            return;
        }
        self.request(loft_protocol::Request::SetThreadActive { thread_id: id.clone(), activity, stop: false }, cx, |_, _, _| {});
    }

    /// Close the active thread `id`, which nothing was done in: it stays in the list of
    /// threads.
    pub fn close_active(&mut self, id: &ThreadId, cx: &mut Context<Self>) {
        let mut active = self.active.list();
        active.retain(|thread| &thread.id != id);
        self.active.set(active);
        self.close_unused(id, cx);
        cx.notify();
    }

    /// The active threads that neither show, work nor wait for the user, in the order to
    /// close them in.
    pub(crate) fn idle_threads(&self) -> Vec<ThreadId> {
        let is_idle = |(entry, thread): &(ActiveThread, &Thread)| self.selected.as_ref() != Some(&entry.id) && !is_working(thread.status);
        closing_as_idle(self.active_threads(), |(entry, thread)| (&entry.id, started_by(thread)), is_idle).into_iter().map(|(entry, _)| entry.id).collect()
    }

    /// The selection moved from `left` to the thread selected now: the one left was
    /// seen till now, unless it was a new thread left with nothing in it, which closes;
    /// the one selected becomes active and read, unless it is closed.
    pub(crate) fn follow_selection(&mut self, left: Option<ThreadId>, cx: &mut Context<Self>) {
        let now = now_ms();
        let mut active = self.active.list();
        if let Some(left) = left.filter(|left| Some(left) != self.selected.as_ref()) {
            self.shown_before.left(&left);
            let empty = self.workspace.threads.iter().find(|thread| thread.id == left).is_some_and(|thread| !thread.is_started() && thread.draft_text().is_none());
            match empty {
                true => {
                    if active.iter().any(|a| a.id == left) && !self.closing().has(&left) {
                        active.retain(|thread| thread.id != left);
                        self.close_unused(&left, cx);
                    }
                }
                false => {
                    if let Some(thread) = active.iter_mut().find(|thread| thread.id == left) {
                        thread.touched_at_ms = now;
                    }
                }
            }
        }
        // Until the host's threads come, one that was not active can be a closed one.
        if let Some(selected) = self.selected.as_ref().filter(|id| self.is_active(id) || (self.ws_ready && !self.is_closed(id))) {
            active = opened(active, selected, now);
        }
        // Until the host's threads come, none can be told gone or idle.
        if self.ws_ready {
            active = without_idle(active, &self.workspace.threads, self.selected.as_ref(), now);
        }
        self.active.set(active);
    }

    /// `thread` went from `before` to its status now: one the chat lists that starts
    /// working becomes active, and one that finishes while it doesn't show is unread.
    pub(crate) fn follow_status(&mut self, thread: &Thread, before: Option<ThreadStatus>) {
        if !self.lists(thread) {
            return;
        }
        let (id, status) = (&thread.id, thread.status);
        let was_busy = before.is_some_and(is_working);
        let shown = self.selected.as_ref() == Some(id);
        let active = self.active.list();
        let changed = match (was_busy, is_working(status)) {
            (false, true) => touched(active, id, false, now_ms()),
            (true, false) if status != ThreadStatus::Archived => touched(active, id, !shown, now_ms()),
            _ => return,
        };
        self.active.set(changed);
    }

    /// The host's threads came: the ones the chat lists that work or wait for the user
    /// become active, and the active threads gone from them, or idle for too long, close.
    pub(crate) fn follow_host_threads(&mut self, cx: &mut Context<Self>) {
        let now = now_ms();
        let shown = self.selected.as_ref();
        let current = self.active.list();
        let merged = shared_threads(current.clone(), self.listed_threads(), shown, now);
        let mut active = Vec::new();
        let mut imports = Vec::new();
        for (entry, thread) in with_records(merged, &self.workspace.threads) {
            if !still_active(&entry, thread, shown, now) {
                continue;
            }
            if self.scope != ChatScope::Standalone && thread.active_at_ms.is_none() && self.lists(thread) {
                imports.push(entry.id.clone());
            }
            active.push(entry);
        }
        for id in imports {
            self.publish_active(&id, ThreadActivity::Import, cx);
        }
        if current != active {
            self.active.set(active);
        }
    }
}
