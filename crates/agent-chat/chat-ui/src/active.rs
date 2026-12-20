//! The chat's active threads: the ones the user works with, represented by dots
//! in the thread switch, until closed. A thread becomes active when it shows or starts
//! working; it is unread when it finishes working while another thread shows; it
//! closes when the user closes it, or by itself after it sits idle for a day. The
//! program that shows the chat may keep them between sessions ([`ActiveThreads`]).

use std::cell::RefCell;
use std::rc::Rc;

use gpui_kit::{AnyElement, Context, IntoElement as _, ParentElement as _, Styled as _, div, px};
use loft_protocol::{IDLE_CLOSE_MS, Project, Thread, ThreadActivity, ThreadId, ThreadStatus};

use crate::chat::threads::row_title;
use crate::project_threads::ChatScope;
use crate::store::AppStore;
use crate::theme::Palette;

/// A thread the chat holds active.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ActiveThread {
    pub id: ThreadId,
    /// It finished working while another thread showed, and has not shown since.
    pub unread: bool,
    /// When it last showed or worked, in milliseconds since the Unix epoch.
    pub touched_at_ms: i64,
}

/// What keeps the chat's active threads, the latest to become active first.
pub trait ActiveThreads {
    /// The active threads.
    fn list(&self) -> Vec<ActiveThread>;

    /// Make `threads` the active threads.
    fn set(&self, threads: Vec<ActiveThread>);
}

/// The most dots shown for the active threads; the others are counted after them.
const MOST_DOTS: usize = 6;

/// Selection is independent of the agent's status. The title bar marks the
/// current thread after collecting dots from all projects.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DotState {
    pub shown: bool,
    pub status: ThreadStatus,
    unread: bool,
}

impl DotState {
    pub fn can_close_as_idle(self) -> bool {
        !self.shown && !is_busy(self.status)
    }

    pub fn unread(self) -> bool {
        !self.shown && self.status == ThreadStatus::Idle && self.unread
    }

    /// What is said of it after its title.
    pub fn word(self) -> Option<&'static str> {
        match self.status {
            ThreadStatus::WaitingApproval => Some("Approve"),
            ThreadStatus::Running => Some("working"),
            ThreadStatus::Error => Some("error"),
            _ if self.unread() => Some("unread"),
            _ => None,
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum ThreadSet {
    Active,
    History,
}

/// An active thread as its dot shows it.
pub struct ActiveDot {
    pub touched_at_ms: i64,
    pub id: ThreadId,
    pub workspace_revision: u64,
    pub harness: String,
    pub title: String,
    pub state: DotState,
}

impl ActiveDot {
    /// The dot of `thread`, held `active`, when the chat shows `shown`.
    pub fn of(active: &ActiveThread, thread: &Thread, shown: Option<&ThreadId>) -> Self {
        Self {
            touched_at_ms: active.touched_at_ms,
            state: DotState { shown: shown == Some(&thread.id), status: thread.status, unread: active.unread },
            ..Self::from_thread(thread)
        }
    }

    pub fn history(thread: &Thread) -> Option<Self> {
        crate::chat::threads::in_history(thread).then(|| Self::from_thread(thread))
    }

    fn from_thread(thread: &Thread) -> Self {
        Self {
            id: thread.id.clone(),
            touched_at_ms: thread.updated_at_ms,
            workspace_revision: thread.workspace_revision,
            harness: thread.harness.as_str().to_string(),
            title: row_title(thread),
            state: DotState { shown: false, status: ThreadStatus::Idle, unread: false },
        }
    }
}

impl AppStore {
    /// Apply the chat's idle timeout to a saved list on a host watcher,
    /// even when the chat itself has not been opened this session.
    pub fn live_active_threads(&self, active: Vec<ActiveThread>, shown: Option<&ThreadId>) -> Vec<ActiveThread> {
        without_idle(active, &self.workspace.threads, shown, now_ms())
    }

    /// Includes active threads so the switch can exclude them across all projects on the same host.
    pub fn history_of(&self, scope: &ChatScope, in_folder: impl Fn(&Project) -> bool, elsewhere: &[String]) -> Vec<ActiveDot> {
        let folders: std::collections::HashSet<_> = self.workspace.projects.iter().filter(|project| in_folder(project)).map(|project| &project.id).collect();
        self.workspace.threads.iter()
            .filter(|thread| (folders.contains(&thread.project_id) && scope.holds(thread)) || elsewhere.contains(&thread.id.0))
            .filter_map(ActiveDot::history)
            .collect()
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
        let workspace = &self.workspace;
        let listed = |thread: &Thread| {
            let of_folder = workspace
                .projects
                .iter()
                .any(|project| project.id == thread.project_id && in_folder(project));
            thread.status != ThreadStatus::Archived
                && ((of_folder && scope.holds(thread)) || elsewhere.contains(&thread.id.0))
        };
        let candidates = workspace.threads.iter().filter(|t| t.active_at_ms.is_some() || is_busy(t.status)).filter(|t| listed(t));
        let active = shared_threads(active.to_vec(), candidates, shown, now_ms());
        active.iter().filter_map(|active| {
            let thread = workspace.threads.iter().find(|t| t.id == active.id && listed(t))?;
            Some(ActiveDot::of(active, thread, shown))
        }).collect()
    }
}

/// Whether a thread in `status` has its agent at work: in a turn, or waiting on an
/// approval.
pub fn is_working(status: &ThreadStatus) -> bool {
    matches!(status, ThreadStatus::Running | ThreadStatus::WaitingApproval)
}

/// Which of `states` show a dot, in their order: at most `MOST_DOTS`, the idle ones
/// left out first.
pub fn shown_dots(states: &[DotState]) -> Vec<usize> {
    let idle = |state: &DotState| !state.shown && state.status == ThreadStatus::Idle && !state.unread;
    let busy = states.iter().filter(|state| !idle(state)).count();
    let mut idle_room = MOST_DOTS.saturating_sub(busy);
    let mut shown = Vec::new();
    for (ix, state) in states.iter().enumerate() {
        if !idle(state) {
            shown.push(ix);
        } else if idle_room > 0 {
            idle_room -= 1;
            shown.push(ix);
        }
    }
    shown.truncate(MOST_DOTS);
    shown
}

/// The dot of a thread in `state`.
pub fn dot(state: DotState, p: &Palette) -> AnyElement {
    let dot = div().flex_none().size(px(8.)).rounded_full();
    let center = match state.status {
        ThreadStatus::WaitingApproval => dot.bg(p.warning).into_any_element(),
        ThreadStatus::Running => crate::items::pulsing_dot(8., p),
        ThreadStatus::Error => dot.bg(p.danger).into_any_element(),
        _ if state.shown => return dot.bg(p.foreground).into_any_element(),
        _ if state.unread() => return dot.bg(p.info).into_any_element(),
        _ => return dot.border_1().border_color(p.muted_foreground).into_any_element(),
    };
    if !state.shown {
        return center;
    }
    // Draw the selection ring outside the dot without shifting its neighbours.
    div().relative().flex_none().size(px(8.))
        .child(center)
        .child(div().absolute().top(px(-2.)).left(px(-2.)).size(px(12.)).rounded_full().border_1().border_color(p.foreground))
        .into_any_element()
}

/// Active threads kept for as long as the chat is open: for a program that keeps none.
#[derive(Default)]
pub struct KeptInMemory(RefCell<Vec<ActiveThread>>);

impl ActiveThreads for KeptInMemory {
    fn list(&self) -> Vec<ActiveThread> {
        self.0.borrow().clone()
    }

    fn set(&self, threads: Vec<ActiveThread>) {
        *self.0.borrow_mut() = threads;
    }
}

/// Whether a thread in `status` works or waits for the user: it never closes by itself.
fn is_busy(status: ThreadStatus) -> bool {
    matches!(status, ThreadStatus::Running | ThreadStatus::WaitingApproval)
}

/// `active` with `id` at its start, unless it is there already, touched at `now_ms`
/// and read.
fn opened(mut active: Vec<ActiveThread>, id: &ThreadId, now_ms: i64) -> Vec<ActiveThread> {
    match active.iter_mut().find(|thread| &thread.id == id) {
        Some(thread) => {
            thread.unread = false;
            thread.touched_at_ms = now_ms;
        }
        None => active.insert(0, ActiveThread { id: id.clone(), unread: false, touched_at_ms: now_ms }),
    }
    active
}

/// `active` with `id` touched at `now_ms`, unread when `unread`; `id` is added at the
/// start when it is not there.
fn touched(active: Vec<ActiveThread>, id: &ThreadId, unread: bool, now_ms: i64) -> Vec<ActiveThread> {
    let mut active = opened(active, id, now_ms);
    if let Some(thread) = active.iter_mut().find(|thread| &thread.id == id) {
        thread.unread = unread;
    }
    active
}

/// Merge host membership with local read markers. A recorded close wins
/// over cached membership even if the agent is still running.
fn shared_threads<'a>(mut active: Vec<ActiveThread>, threads: impl Iterator<Item = &'a Thread>, shown: Option<&ThreadId>, now: i64) -> Vec<ActiveThread> {
    let mut added = Vec::new();
    for thread in threads {
        let visible = shown == Some(&thread.id) && thread.active_at_ms != Some(0) && thread.status != ThreadStatus::Archived;
        let shared = thread.shared_activity(now);
        if shared == Some(false) && !visible {
            active.retain(|a| a.id != thread.id);
            continue;
        }
        let touched = thread.active_at_ms.unwrap_or_default().max(thread.updated_at_ms);
        if let Some(local) = active.iter_mut().find(|a| a.id == thread.id) {
            local.touched_at_ms = local.touched_at_ms.max(touched);
        } else if shared == Some(true) || visible {
            added.push(ActiveThread { id: thread.id.clone(), unread: false, touched_at_ms: touched });
        }
    }
    added.sort_by_key(|a| std::cmp::Reverse(a.touched_at_ms));
    added.extend(active);
    added
}

/// `active` without the threads that are gone from `threads`, and without those that
/// sat idle longer than [`IDLE_CLOSE_MS`] at `now_ms` and don't show (`shown`).
fn without_idle(active: Vec<ActiveThread>, threads: &[Thread], shown: Option<&ThreadId>, now_ms: i64) -> Vec<ActiveThread> {
    active
        .into_iter()
        .filter(|active| {
            let Some(thread) = threads.iter().find(|thread| thread.id == active.id) else {
                return false;
            };
            if thread.status == ThreadStatus::Archived {
                return false;
            }
            let last = active.touched_at_ms.max(thread.updated_at_ms);
            shown == Some(&active.id) || is_busy(thread.status) || now_ms - last < IDLE_CLOSE_MS
        })
        .collect()
}

fn now_ms() -> i64 {
    web_time::SystemTime::now().duration_since(web_time::UNIX_EPOCH).map(|since| since.as_millis() as i64).unwrap_or(0)
}

impl AppStore {
    /// Have `threads` keep the chat's active threads, in place of keeping them only
    /// while the chat is open.
    pub fn set_active_threads(&mut self, threads: Rc<dyn ActiveThreads>) {
        self.active = threads;
    }

    /// The active threads the chat lists, the latest to become active first.
    pub fn active_threads(&self) -> Vec<(ActiveThread, &Thread)> {
        self.active
            .list()
            .into_iter()
            .filter_map(|active| {
                let thread = self.workspace.threads.iter().find(|thread| thread.id == active.id)?;
                self.lists(thread).then_some((active, thread))
            })
            .collect()
    }

    pub(crate) fn publish_active(&mut self, id: &ThreadId, activity: ThreadActivity, cx: &mut Context<Self>) {
        self.request(loft_protocol::Request::SetThreadActive { thread_id: id.clone(), activity }, cx, |_, _, _| {});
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
        let active = self.active_threads();
        let busy: Vec<ThreadId> = active
            .iter()
            .filter(|(active, thread)| self.selected.as_ref() == Some(&active.id) || is_busy(thread.status))
            .map(|(active, _)| active.id.clone())
            .collect();
        let mut kept = self.active.list();
        kept.retain(|thread| busy.contains(&thread.id) || !active.iter().any(|(listed, _)| listed.id == thread.id));
        let closed: Vec<_> = active.into_iter().map(|(a, _)| a.id).filter(|id| !busy.contains(id)).collect();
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
        let was_busy = before.is_some_and(is_busy);
        let shown = self.selected.as_ref() == Some(id);
        let active = self.active.list();
        let changed = match (was_busy, is_busy(status)) {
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
        let active = without_idle(merged, &self.workspace.threads, shown, now);
        if self.scope != ChatScope::Standalone {
            for entry in &active {
                if self.listed_threads().any(|t| t.id == entry.id && t.active_at_ms.is_none()) {
                    self.publish_active(&entry.id, ThreadActivity::Import, cx);
                }
            }
        }
        if current != active {
            self.active.set(active);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn active(id: &str, unread: bool, touched_at_ms: i64) -> ActiveThread {
        ActiveThread { id: ThreadId(id.into()), unread, touched_at_ms }
    }

    fn thread(id: &str, status: ThreadStatus, updated_at_ms: i64) -> Thread {
        let mut thread: Thread = serde_json::from_value(serde_json::json!({
            "id": id, "project_id": "p", "title": id, "harness": "claude", "cwd": "/src",
            "model": null, "permission_mode": null, "native_session_id": null,
            "status": "idle", "created_at_ms": 0, "updated_at_ms": 0,
        }))
        .unwrap();
        thread.status = status;
        thread.updated_at_ms = updated_at_ms;
        thread
    }

    #[test]
    fn opening_adds_a_thread_at_the_start_and_reads_it() {
        let list = vec![active("b", true, 1), active("a", false, 1)];
        let list = opened(list, &ThreadId("b".into()), 5);
        let list = opened(list, &ThreadId("c".into()), 6);
        assert_eq!(list, vec![active("c", false, 6), active("b", false, 5), active("a", false, 1)]);
    }

    #[test]
    fn a_thread_found_working_becomes_active_and_the_others_stay_as_they_were() {
        let list = vec![active("a", true, 1)];
        let busy = [thread("a", ThreadStatus::Running, 1), thread("b", ThreadStatus::Running, 5)];
        assert_eq!(shared_threads(list, busy.iter(), None, 5), vec![active("b", false, 5), active("a", true, 1)]);
    }

    #[test]
    fn selection_preserves_the_agent_status_in_chat_and_in_the_title_bar() {
        let active = active("a", true, 1);
        for (status, word) in [
            (ThreadStatus::Running, Some("working")),
            (ThreadStatus::WaitingApproval, Some("Approve")),
            (ThreadStatus::Error, Some("error")),
            (ThreadStatus::Idle, None),
        ] {
            let thread = thread("a", status, 1);
            let chat = ActiveDot::of(&active, &thread, Some(&thread.id));
            let mut title = ActiveDot::of(&active, &thread, None);
            title.state.shown = true;
            assert_eq!(title.state, chat.state);
            assert_eq!(chat.state.status, status);
            assert_eq!(chat.state.word(), word);
            assert!(!chat.state.unread());
            assert!(!chat.state.can_close_as_idle());
        }
    }

    #[test]
    fn the_idle_dots_are_left_out_first() {
        let idle = DotState { shown: false, status: ThreadStatus::Idle, unread: false };
        let shown = DotState { shown: true, ..idle };
        let working = DotState { status: ThreadStatus::Running, ..idle };
        let waiting = DotState { status: ThreadStatus::WaitingApproval, ..idle };
        let unread = DotState { unread: true, ..idle };
        let states = [idle, shown, idle, working, idle, waiting, idle, unread, idle];
        assert_eq!(shown_dots(&states), vec![0, 1, 2, 3, 5, 7]);
    }

    #[test]
    fn a_thread_idle_for_a_day_closes_unless_it_shows_or_works() {
        let day = IDLE_CLOSE_MS;
        let list = vec![active("old", false, 0), active("shown", false, 0), active("working", false, 0), active("recent", false, day), active("gone", false, day)];
        let threads = [
            thread("old", ThreadStatus::Idle, 0),
            thread("shown", ThreadStatus::Idle, 0),
            thread("working", ThreadStatus::Running, 0),
            thread("recent", ThreadStatus::Idle, 0),
        ];
        let kept = without_idle(list, &threads, Some(&ThreadId("shown".into())), day + 1);
        let ids: Vec<&str> = kept.iter().map(|thread| thread.id.0.as_str()).collect();
        assert_eq!(ids, ["shown", "working", "recent"]);
    }
}
