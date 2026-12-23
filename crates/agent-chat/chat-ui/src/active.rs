//! The chat's active threads: the ones the user works with, represented by dots
//! in the thread switch, until closed. A thread becomes active when it shows or starts
//! working; it is unread when it finishes working while another thread shows; it
//! closes when the user closes it, or by itself after it sits idle for a day. The
//! program that shows the chat may keep them between sessions ([`ActiveThreads`]).

use std::collections::HashSet;
use std::rc::Rc;

pub use agent_chat_model::active::{ActiveDot, ActiveThread, ActiveThreads, DotState, KeptInMemory, ThreadSet, is_working, shown_dots};
use agent_chat_model::active::{dots_of, history_of, now_ms, opened, shared_threads, still_active, touched, with_records, without_idle};
use gpui_kit::assets::IconName;
use gpui_kit::component::{Icon, Sizable as _};
use gpui_kit::{AnyElement, Context, Hsla, IntoElement as _, ParentElement as _, Pixels, Styled as _, div, px};
use loft_protocol::{Project, Thread, ThreadActivity, ThreadId, ThreadStatus};

use crate::assets::CROWN_FILLING;
use crate::project_threads::ChatScope;
use crate::store::AppStore;
use crate::theme::Palette;

/// The width of a dot, and of the border of one that has it, in pixels.
const DOT_SIZE: f32 = 8.;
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
        dots_of(&self.workspace, scope, in_folder, active, elsewhere, shown)
    }
}

/// The dot shows status, within a golden border for a Lead's thread. The switch puts the
/// selected thread first.
pub fn dot(state: DotState, p: &Palette) -> AnyElement {
    let bordered = |color| div().flex_none().size(px(DOT_SIZE)).rounded_full().border(px(DOT_BORDER)).border_color(color);
    if state.lead {
        return bordered(p.lead).children(filled_dot(state, DOT_SIZE - 2. * DOT_BORDER, p)).into_any_element();
    }
    filled_dot(state, DOT_SIZE, p).unwrap_or_else(|| bordered(p.muted_foreground).into_any_element())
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

/// A close asked of the host, until it comes back as a change of the thread. The host
/// takes a chat's opens and closes in the order asked.
pub(crate) struct Closing {
    pub(crate) thread: ThreadId,
    /// The chat opened the thread again since: this close is over by the time it comes.
    reopened: bool,
}

impl AppStore {
    /// Have `threads` keep the chat's active threads, in place of keeping them only
    /// while the chat is open.
    pub fn set_active_threads(&mut self, threads: Rc<dyn ActiveThreads>) {
        self.active = threads;
    }

    /// The active threads the chat lists, the latest to become active first.
    pub fn active_threads(&self) -> Vec<(ActiveThread, &Thread)> {
        with_records(self.active.list(), &self.workspace.threads).filter(|(_, thread)| self.lists(thread)).collect()
    }

    pub(crate) fn publish_active(&mut self, id: &ThreadId, activity: ThreadActivity, cx: &mut Context<Self>) {
        self.note_closing(id, activity);
        self.request(loft_protocol::Request::SetThreadActive { thread_id: id.clone(), activity }, cx, |_, _, _| {});
    }

    /// Remember a close sent to the host, and that an open sent after it undoes it.
    fn note_closing(&mut self, id: &ThreadId, activity: ThreadActivity) {
        if self.client().is_none() {
            return;
        }
        match activity {
            ThreadActivity::Close => self.closing.push(Closing { thread: id.clone(), reopened: false }),
            ThreadActivity::Open => {
                for closing in self.closing.iter_mut().filter(|closing| closing.thread == *id) {
                    closing.reopened = true;
                }
            }
            ThreadActivity::Import => {}
        }
    }

    /// The host says that thread `id` is closed. Returns whether this chat asked for it
    /// and opened the thread again since.
    pub(crate) fn closed_before_reopening(&mut self, id: &ThreadId) -> bool {
        let asked = self.closing.iter().position(|closing| closing.thread == *id);
        asked.is_some_and(|ix| self.closing.remove(ix).reopened)
    }

    /// Close the active thread `id`: it stays in the list of threads.
    pub fn close_active(&mut self, id: &ThreadId, cx: &mut Context<Self>) {
        let mut active = self.active.list();
        active.retain(|thread| &thread.id != id);
        self.active.set(active);
        self.publish_active(id, ThreadActivity::Close, cx);
        cx.notify();
    }

    /// Close every active thread that neither shows, works nor waits for the user.
    pub fn close_idle(&mut self, cx: &mut Context<Self>) {
        let closed: HashSet<_> = self.active_threads()
            .into_iter()
            .filter(|(entry, thread)| self.selected.as_ref() != Some(&entry.id) && !is_working(thread.status))
            .map(|(entry, _)| entry.id)
            .collect();
        let mut kept = self.active.list();
        kept.retain(|entry| !closed.contains(&entry.id));
        self.active.set(kept);
        for id in closed {
            self.publish_active(&id, ThreadActivity::Close, cx);
        }
        cx.notify();
    }

    /// The selection moved from `left` to the thread selected now: the one left was
    /// seen till now, unless it was a new thread left with nothing in it, which closes;
    /// the one selected becomes active and read.
    pub(crate) fn follow_selection(&mut self, left: Option<ThreadId>, cx: &mut Context<Self>) {
        let now = now_ms();
        let mut active = self.active.list();
        if let Some(left) = left.filter(|left| Some(left) != self.selected.as_ref()) {
            let empty = self.workspace.threads.iter().find(|thread| thread.id == left).is_some_and(|thread| !thread.is_started() && thread.draft_text().is_none());
            match empty {
                true => {
                    if active.iter().any(|a| a.id == left) {
                        active.retain(|thread| thread.id != left);
                        self.publish_active(&left, ThreadActivity::Close, cx);
                    }
                }
                false => {
                    if let Some(thread) = active.iter_mut().find(|thread| thread.id == left) {
                        thread.touched_at_ms = now;
                    }
                }
            }
        }
        if let Some(selected) = &self.selected {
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
