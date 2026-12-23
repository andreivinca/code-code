//! The chat's active threads: the ones the user works with, represented by dots
//! in the thread switch, until closed. A thread becomes active when it shows or starts
//! working; it is unread when it finishes working while another thread shows; it
//! closes when the user closes it, or by itself after it sits idle for a day. The
//! program that shows the chat may keep them between sessions ([`ActiveThreads`]).

use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::rc::Rc;

use gpui_kit::assets::IconName;
use gpui_kit::component::{Icon, Sizable as _};
use gpui_kit::{AnyElement, Context, Hsla, IntoElement as _, ParentElement as _, Pixels, Styled as _, div, px};
use loft_protocol::{IDLE_CLOSE_MS, Project, Thread, ThreadActivity, ThreadId, ThreadStatus};

use crate::assets::CROWN_FILLING;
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

/// The width of a dot, and of the border of one that has it, in pixels.
const DOT_SIZE: f32 = 8.;
const DOT_BORDER: f32 = 1.;

/// Selection is independent of the agent's status. The title bar marks the
/// current thread after collecting dots from all projects.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DotState {
    pub shown: bool,
    pub status: ThreadStatus,
    /// Listed by a machine's Lead among the threads of other chats.
    pub lead: bool,
    unread: bool,
}

impl DotState {
    pub fn can_close_as_idle(self) -> bool {
        !self.shown && !is_working(self.status)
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

    /// The one of `states` that tells the most, for a place with room for one: a question
    /// for the user, then an agent at work, an error, and what is unread; `None` when none
    /// has anything to tell.
    pub fn most_telling(states: impl IntoIterator<Item = Self>) -> Option<Self> {
        let rank = |state: &Self| match state.status {
            ThreadStatus::WaitingApproval => 4,
            ThreadStatus::Running => 3,
            ThreadStatus::Error => 2,
            _ if state.unread() => 1,
            _ => 0,
        };
        states.into_iter().filter(|state| rank(state) > 0).max_by_key(rank)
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
            state: DotState { shown: shown == Some(&thread.id), status: thread.status, lead: false, unread: active.unread },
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
            title: row_title(thread).to_owned(),
            state: DotState { shown: false, status: ThreadStatus::Idle, lead: false, unread: false },
        }
    }

    /// It, as the chat `scope` lists it.
    fn listed_by(mut self, scope: &ChatScope) -> Self {
        self.state.lead = *scope == ChatScope::Lead;
        self
    }
}

/// A remembered thread in another folder still has to belong to this chat.
fn matching_threads<'a>(
    workspace: &'a loft_client::model::WorkspaceModel,
    scope: &'a ChatScope,
    in_folder: impl Fn(&Project) -> bool,
    elsewhere: &'a [String],
) -> impl Iterator<Item = &'a Thread> {
    let folders: HashSet<_> = workspace.projects.iter().filter(|project| in_folder(project)).map(|project| &project.id).collect();
    let elsewhere: HashSet<_> = elsewhere.iter().collect();
    workspace.threads.iter().filter(move |thread| {
        thread.status != ThreadStatus::Archived
            && (folders.contains(&thread.project_id) || elsewhere.contains(&thread.id.0))
            && scope.holds(thread)
    })
}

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
        matching_threads(&self.workspace, scope, in_folder, elsewhere).filter_map(ActiveDot::history).map(|dot| dot.listed_by(scope)).collect()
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
        let now = now_ms();
        let local: HashSet<_> = active.iter().map(|entry| &entry.id).collect();
        let mut listed = HashMap::new();
        let mut candidates = Vec::new();
        for thread in matching_threads(&self.workspace, scope, in_folder, elsewhere) {
            let shared = thread.shared_activity(now);
            if shared.is_some() {
                candidates.push(thread);
            }
            if shared == Some(true) || shown == Some(&thread.id) || local.contains(&thread.id) {
                listed.insert(&thread.id, thread);
            }
        }
        let active = shared_threads(active.to_vec(), candidates.into_iter(), shown, now);
        active.iter().filter_map(|active| {
            let thread = listed.get(&active.id)?;
            Some(ActiveDot::of(active, thread, shown).listed_by(scope))
        }).collect()
    }
}

/// Whether a thread in `status` has its agent at work: in a turn, or waiting on an
/// approval.
pub fn is_working(status: ThreadStatus) -> bool {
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

/// `active` with `id` at its start, unless it is there already, touched at `now_ms`
/// and read.
fn opened(active: Vec<ActiveThread>, id: &ThreadId, now_ms: i64) -> Vec<ActiveThread> {
    touched(active, id, false, now_ms)
}

/// `active` with `id` touched at `now_ms`, unread when `unread`; `id` is added at the
/// start when it is not there.
fn touched(mut active: Vec<ActiveThread>, id: &ThreadId, unread: bool, now_ms: i64) -> Vec<ActiveThread> {
    match active.iter_mut().find(|thread| &thread.id == id) {
        Some(thread) => {
            thread.unread = unread;
            thread.touched_at_ms = now_ms;
        }
        None => active.insert(0, ActiveThread { id: id.clone(), unread, touched_at_ms: now_ms }),
    }
    active
}

/// Merge host membership with local read markers. A recorded close wins
/// over cached membership even if the agent is still running.
fn shared_threads<'a>(mut active: Vec<ActiveThread>, threads: impl Iterator<Item = &'a Thread>, shown: Option<&ThreadId>, now: i64) -> Vec<ActiveThread> {
    let mut local: HashMap<_, _> = active.iter_mut().map(|entry| (&entry.id, &mut entry.touched_at_ms)).collect();
    let mut closed = HashSet::new();
    let mut added = Vec::new();
    for thread in threads {
        let visible = shown == Some(&thread.id) && thread.active_at_ms != Some(0) && thread.status != ThreadStatus::Archived;
        let shared = thread.shared_activity(now);
        let touched = thread.active_at_ms.unwrap_or_default().max(thread.updated_at_ms);
        if let Some(last) = local.remove(&thread.id) {
            if shared == Some(false) && !visible {
                closed.insert(&thread.id);
            } else {
                *last = (*last).max(touched);
            }
        } else if shared == Some(true) || visible {
            added.push(ActiveThread { id: thread.id.clone(), unread: false, touched_at_ms: touched });
        }
    }
    active.retain(|entry| !closed.contains(&entry.id));
    added.sort_by_key(|a| std::cmp::Reverse(a.touched_at_ms));
    added.extend(active);
    added
}

/// Join the saved list to the host's records in saved order. Index only the
/// active IDs, even when the host keeps years of history.
fn with_records(active: Vec<ActiveThread>, threads: &[Thread]) -> impl Iterator<Item = (ActiveThread, &Thread)> {
    let ids: HashSet<_> = active.iter().map(|entry| &entry.id).collect();
    let mut records = HashMap::with_capacity(ids.len());
    for thread in threads {
        if records.len() == ids.len() {
            break;
        }
        if ids.contains(&thread.id) {
            records.insert(&thread.id, thread);
        }
    }
    active.into_iter().filter_map(move |entry| {
        let thread = *records.get(&entry.id)?;
        Some((entry, thread))
    })
}

fn still_active(entry: &ActiveThread, thread: &Thread, shown: Option<&ThreadId>, now: i64) -> bool {
    let last = entry.touched_at_ms.max(thread.updated_at_ms);
    thread.status != ThreadStatus::Archived
        && (shown == Some(&entry.id) || is_working(thread.status) || now.saturating_sub(last) < IDLE_CLOSE_MS)
}

/// Drop missing, archived and idle threads.
fn without_idle(active: Vec<ActiveThread>, threads: &[Thread], shown: Option<&ThreadId>, now: i64) -> Vec<ActiveThread> {
    with_records(active, threads)
        .filter_map(|(entry, thread)| still_active(&entry, thread, shown, now).then_some(entry))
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
    fn remembered_folders_do_not_bypass_the_chat_owner() {
        let mut workspace = loft_client::model::WorkspaceModel::default();
        let mut lead = thread("lead", ThreadStatus::Running, 1);
        lead.role = Some(loft_protocol::ChatRole::Lead);
        let mut mine = thread("mine", ThreadStatus::Running, 2);
        mine.role = Some(loft_protocol::ChatRole::Project);
        workspace.threads = vec![lead, mine, thread("unknown", ThreadStatus::Idle, 0)];
        let elsewhere = ["lead".into(), "mine".into()];
        let scope = ChatScope::Project { project_path: "/src".into(), kind: "folder".into() };
        for (chat, expected) in [(scope, "mine"), (ChatScope::Lead, "lead")] {
            let ids: Vec<_> = matching_threads(&workspace, &chat, |_| false, &elsewhere).map(|thread| thread.id.0.as_str()).collect();
            assert_eq!(ids, [expected]);
        }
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
    fn host_closes_override_busy_threads_and_preserve_local_order_and_unread_markers() {
        let mut closed = thread("closed", ThreadStatus::Running, 5);
        closed.active_at_ms = Some(0);
        let list = vec![active("a", true, 1), active("closed", false, 1), active("b", false, 2)];
        let host = [thread("b", ThreadStatus::Idle, 8), closed, thread("a", ThreadStatus::Idle, 4), thread("c", ThreadStatus::Running, 7)];
        assert_eq!(shared_threads(list, host.iter(), None, 10), [active("c", false, 7), active("a", true, 4), active("b", false, 8)]);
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
    fn a_question_tells_more_than_work_an_error_and_what_is_unread() {
        let idle = DotState { shown: false, status: ThreadStatus::Idle, lead: true, unread: false };
        let unread = DotState { unread: true, ..idle };
        let [error, working, waiting] = [ThreadStatus::Error, ThreadStatus::Running, ThreadStatus::WaitingApproval].map(|status| DotState { status, ..idle });
        let mut states = vec![idle];
        assert_eq!(DotState::most_telling(states.clone()), None);
        for more in [unread, error, working, waiting] {
            states.insert(0, more);
            assert_eq!(DotState::most_telling(states.clone()), Some(more));
            assert_eq!(DotState::most_telling(states.iter().rev().copied()), Some(more));
        }
    }

    #[test]
    fn the_idle_dots_are_left_out_first() {
        let idle = DotState { shown: false, status: ThreadStatus::Idle, lead: false, unread: false };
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
