//! The chat's active threads: the ones the user works with, represented by dots
//! in the thread switch, until closed. The program that shows the chat may keep them
//! between sessions ([`ActiveThreads`]).

use std::cell::RefCell;
use std::collections::{HashMap, HashSet};

use loft_client::model::WorkspaceModel;
use loft_protocol::{IDLE_CLOSE_MS, Project, Thread, ThreadId, ThreadStatus};

use crate::background::LeftRunning;
use crate::scope::ChatScope;
use crate::threads::{in_history, row_title, started_by};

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

/// The threads a chat showed since it opened, the latest left last: which of the active
/// ones was used last, whatever the agents of the others did since.
#[derive(Default)]
pub struct ShownBefore(Vec<ThreadId>);

impl ShownBefore {
    /// The chat showed `thread` until now.
    pub fn left(&mut self, thread: &ThreadId) {
        self.0.retain(|shown| shown != thread);
        self.0.push(thread.clone());
    }

    /// The one of `active` used last besides `closed`: the one shown last, or, when none of
    /// them was shown, the one touched last.
    pub fn used_last(&self, active: impl IntoIterator<Item = ActiveThread>, closed: &ThreadId) -> Option<ThreadId> {
        let others = active.into_iter().filter(|entry| entry.id != *closed);
        others.max_by_key(|entry| (self.0.iter().position(|shown| *shown == entry.id), entry.touched_at_ms)).map(|entry| entry.id)
    }
}

/// The most dots shown for the active threads; the others are counted after them.
const MOST_DOTS: usize = 6;

/// The machine a Lead leads the work on, which tells how the Lead looks.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LeadOf {
    Machine,
    /// One that runs the tests of those that reach it.
    TestMachine,
}

impl LeadOf {
    /// The Lead of a machine, a `test_machine` or not.
    pub fn of(test_machine: bool) -> Self {
        match test_machine {
            true => LeadOf::TestMachine,
            false => LeadOf::Machine,
        }
    }
}

/// Selection is independent of the agent's status. The title bar marks the
/// current thread after collecting dots from all projects.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DotState {
    pub shown: bool,
    pub status: ThreadStatus,
    /// The Lead that lists it among the threads of other chats, if one does.
    pub lead: Option<LeadOf>,
    /// Its agent rests, and goes on by itself once what it waits for ends.
    pub waits: bool,
    unread: bool,
}

impl DotState {
    /// How `thread` stands, when it does not show and nothing in it is unread.
    pub fn of(thread: &Thread) -> Self {
        Self { shown: false, status: thread.status, lead: None, waits: waited_by(thread).is_some(), unread: false }
    }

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
            _ if self.waits => Some("waiting"),
            _ if self.unread() => Some("unread"),
            _ => None,
        }
    }

    /// The one of `states` that tells the most, for a place with room for one: a question
    /// for the user, then an agent at work, an error, one that waits, and what is unread; `None` when none
    /// has anything to tell.
    pub fn most_telling(states: impl IntoIterator<Item = Self>) -> Option<Self> {
        let rank = |state: &Self| match state.status {
            ThreadStatus::WaitingApproval => 5,
            ThreadStatus::Running => 4,
            ThreadStatus::Error => 3,
            _ if state.waits => 2,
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
    /// What it waits for while its state says that it does.
    waits_for: Option<LeftRunning>,
    /// The thread whose agent started it.
    pub started_by: Option<ThreadId>,
}

impl ActiveDot {
    /// The dot of `thread`, held `active`, when the chat shows `shown`.
    pub fn of(active: &ActiveThread, thread: &Thread, shown: Option<&ThreadId>) -> Self {
        Self {
            touched_at_ms: active.touched_at_ms,
            state: DotState { shown: shown == Some(&thread.id), unread: active.unread, ..DotState::of(thread) },
            waits_for: waited_by(thread),
            ..Self::from_thread(thread)
        }
    }

    /// What is said of it after its title where there is room: what it waits for, else its
    /// state's word.
    pub fn says(&self) -> Option<String> {
        match &self.waits_for {
            Some(left) => Some(left.line()),
            None => self.state.word().map(str::to_owned),
        }
    }

    pub fn history(thread: &Thread) -> Option<Self> {
        in_history(thread).then(|| Self::from_thread(thread))
    }

    fn from_thread(thread: &Thread) -> Self {
        Self {
            id: thread.id.clone(),
            touched_at_ms: thread.updated_at_ms,
            workspace_revision: thread.workspace_revision,
            harness: thread.harness.as_str().to_string(),
            title: row_title(thread).to_owned(),
            state: DotState { shown: false, status: ThreadStatus::Idle, lead: None, waits: false, unread: false },
            waits_for: None,
            started_by: started_by(thread).cloned(),
        }
    }

    /// It, as the chat `scope` lists it.
    fn listed_by(mut self, scope: &ChatScope) -> Self {
        self.state.lead = (*scope == ChatScope::Lead).then_some(LeadOf::Machine);
        self
    }

    /// It, when the Lead that lists it, if one does, is `of` such a machine.
    pub fn with_lead(mut self, of: LeadOf) -> Self {
        self.state.lead = self.state.lead.map(|_| of);
        self
    }
}

/// What the agent of `thread` rests until the end of, if it goes on by itself then.
fn waited_by(thread: &Thread) -> Option<LeftRunning> {
    LeftRunning::of(thread).filter(|left| left.awaited)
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

/// The threads of the chat `scope` that were worked in, active or not: of the folder
/// `in_folder` tells apart, or started `elsewhere`.
pub fn history_of(workspace: &WorkspaceModel, scope: &ChatScope, in_folder: impl Fn(&Project) -> bool, elsewhere: &[String]) -> Vec<ActiveDot> {
    matching_threads(workspace, scope, in_folder, elsewhere).filter_map(ActiveDot::history).map(|dot| dot.listed_by(scope)).collect()
}

/// The dots of the chat `scope` of the folder whose host project `in_folder` tells
/// apart, which shows `shown`: one for each of its `active` threads, in their order,
/// then one for each other thread at work, of those of `workspace` it lists: of the
/// folder, which it holds, or started `elsewhere` (the ids of its threads in other
/// folders).
pub fn dots_of(
    workspace: &WorkspaceModel,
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
    for thread in matching_threads(workspace, scope, in_folder, elsewhere) {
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

/// Whether a thread in `status` has its agent at work: in a turn, or waiting on an
/// approval.
pub fn is_working(status: ThreadStatus) -> bool {
    matches!(status, ThreadStatus::Running | ThreadStatus::WaitingApproval)
}

/// Which of `states` show a dot, in their order: at most `MOST_DOTS`, the idle ones
/// left out first.
pub fn shown_dots(states: &[DotState]) -> Vec<usize> {
    let idle = |state: &DotState| !state.shown && state.status == ThreadStatus::Idle && !state.unread && !state.waits;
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
pub fn opened(active: Vec<ActiveThread>, id: &ThreadId, now_ms: i64) -> Vec<ActiveThread> {
    touched(active, id, false, now_ms)
}

/// `active` with `id` touched at `now_ms`, unread when `unread`; `id` is added at the
/// start when it is not there.
pub fn touched(mut active: Vec<ActiveThread>, id: &ThreadId, unread: bool, now_ms: i64) -> Vec<ActiveThread> {
    match active.iter_mut().find(|thread| &thread.id == id) {
        Some(thread) => {
            thread.unread = unread;
            thread.touched_at_ms = now_ms;
        }
        None => active.insert(0, ActiveThread { id: id.clone(), unread, touched_at_ms: now_ms }),
    }
    active
}

/// Whether `thread`, worked in or drafted, was closed, by the user or for being idle: it
/// shows as it was left until the user opens it again. One its host never heard opened,
/// as a fork just made, is not.
pub fn is_closed(thread: &Thread, now: i64) -> bool {
    is_worked_in(thread) && thread.shared_activity(now) == Some(false)
}

/// Whether anything was ever written in `thread`.
pub fn is_worked_in(thread: &Thread) -> bool {
    thread.is_started() || thread.draft_text().is_some()
}

/// Merge host membership with local read markers. A recorded close wins
/// over cached membership even if the agent is still running.
pub fn shared_threads<'a>(mut active: Vec<ActiveThread>, threads: impl Iterator<Item = &'a Thread>, shown: Option<&ThreadId>, now: i64) -> Vec<ActiveThread> {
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
        } else if shared == Some(true) || (visible && !is_closed(thread, now)) {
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
pub fn with_records(active: Vec<ActiveThread>, threads: &[Thread]) -> impl Iterator<Item = (ActiveThread, &Thread)> {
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

pub fn still_active(entry: &ActiveThread, thread: &Thread, shown: Option<&ThreadId>, now: i64) -> bool {
    let last = entry.touched_at_ms.max(thread.updated_at_ms);
    thread.status != ThreadStatus::Archived
        && (shown == Some(&entry.id) || is_working(thread.status) || thread.is_waiting() || now.saturating_sub(last) < IDLE_CLOSE_MS)
}

/// Drop missing, archived and idle threads.
pub fn without_idle(active: Vec<ActiveThread>, threads: &[Thread], shown: Option<&ThreadId>, now: i64) -> Vec<ActiveThread> {
    with_records(active, threads)
        .filter_map(|(entry, thread)| still_active(&entry, thread, shown, now).then_some(entry))
        .collect()
}

pub fn now_ms() -> i64 {
    web_time::SystemTime::now().duration_since(web_time::UNIX_EPOCH).map(|since| since.as_millis() as i64).unwrap_or(0)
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
    fn a_thread_waiting_on_background_work_stays_active() {
        let mut waiting = thread("waiting", ThreadStatus::Idle, 0);
        let entry = active("waiting", false, 0);
        assert!(!still_active(&entry, &waiting, None, IDLE_CLOSE_MS));
        waiting.waiting_on = vec!["npm run dev".into()];
        assert!(still_active(&entry, &waiting, None, IDLE_CLOSE_MS));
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
        let scope = ChatScope::Project { project_path: "/src".into() };
        for (chat, expected) in [(scope, "mine"), (ChatScope::Lead, "lead")] {
            let ids: Vec<_> = matching_threads(&workspace, &chat, |_| false, &elsewhere).map(|thread| thread.id.0.as_str()).collect();
            assert_eq!(ids, [expected]);
        }
    }

    #[test]
    fn the_thread_shown_last_was_used_last_whatever_worked_since() {
        let list = || vec![active("new", false, 9), active("child", true, 8), active("parent", false, 5), active("older", false, 1)];
        let id = |id: &str| ThreadId(id.into());
        let mut before = ShownBefore::default();
        assert_eq!(before.used_last(list(), &id("new")), Some(id("child")));
        for left in ["parent", "older", "parent", "new"] {
            before.left(&id(left));
        }
        assert_eq!(before.used_last(list(), &id("new")), Some(id("parent")));
        assert_eq!(before.used_last(list().into_iter().skip(3), &id("parent")), Some(id("older")));
        assert_eq!(before.used_last(vec![active("new", false, 9)], &id("new")), None);
    }

    #[test]
    fn a_thread_shown_after_it_closed_stays_closed() {
        let mut idle = thread("idle", ThreadStatus::Idle, 0);
        idle.started_at_ms = Some(0);
        assert!(!is_closed(&idle, IDLE_CLOSE_MS), "nobody opened it yet");
        for at in [0, 1] {
            idle.active_at_ms = Some(at);
            assert!(is_closed(&idle, IDLE_CLOSE_MS + 1));
            assert!(shared_threads(Vec::new(), [&idle].into_iter(), Some(&idle.id), IDLE_CLOSE_MS + 1).is_empty());
        }
        idle.active_at_ms = Some(IDLE_CLOSE_MS);
        assert!(!is_closed(&idle, IDLE_CLOSE_MS + 1));
        let mut unused = thread("unused", ThreadStatus::Idle, 0);
        unused.active_at_ms = Some(0);
        assert!(!is_closed(&unused, 1), "there is nothing in it to read");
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
    fn a_thread_says_what_it_waits_for_until_its_agent_goes_on() {
        let entry = active("a", true, 1);
        let mut resting = thread("a", ThreadStatus::Idle, 1);
        let says = |thread: &Thread| {
            let dot = ActiveDot::of(&entry, thread, None);
            (dot.state.waits, dot.state.word(), dot.says())
        };
        assert_eq!(says(&resting), (false, Some("unread"), Some("unread".to_owned())));
        resting.background_tasks = serde_json::from_value(serde_json::json!([{ "id": "s", "title": "npm run dev", "started_at_ms": 0 }])).unwrap();
        assert!(!says(&resting).0, "it left a server running, and is done");
        resting.waiting_on = vec!["cargo test".into()];
        assert_eq!(says(&resting), (true, Some("waiting"), Some("Waiting on cargo test".to_owned())));
        for (status, word) in [(ThreadStatus::Running, "working"), (ThreadStatus::WaitingApproval, "Approve"), (ThreadStatus::Error, "error")] {
            let thread = Thread { status, ..resting.clone() };
            assert_eq!(says(&thread), (false, Some(word), Some(word.to_owned())));
        }
    }

    #[test]
    fn a_question_tells_more_than_work_an_error_and_what_is_unread() {
        let idle = DotState { shown: false, status: ThreadStatus::Idle, lead: Some(LeadOf::Machine), waits: false, unread: false };
        let unread = DotState { unread: true, ..idle };
        let goes_on = DotState { waits: true, ..idle };
        let [error, working, waiting] = [ThreadStatus::Error, ThreadStatus::Running, ThreadStatus::WaitingApproval].map(|status| DotState { status, ..idle });
        let mut states = vec![idle];
        assert_eq!(DotState::most_telling(states.clone()), None);
        for more in [unread, goes_on, error, working, waiting] {
            states.insert(0, more);
            assert_eq!(DotState::most_telling(states.clone()), Some(more));
            assert_eq!(DotState::most_telling(states.iter().rev().copied()), Some(more));
        }
    }

    #[test]
    fn the_idle_dots_are_left_out_first() {
        let idle = DotState { shown: false, status: ThreadStatus::Idle, lead: None, waits: false, unread: false };
        let shown = DotState { shown: true, ..idle };
        let working = DotState { status: ThreadStatus::Running, ..idle };
        let waiting = DotState { status: ThreadStatus::WaitingApproval, ..idle };
        let unread = DotState { unread: true, ..idle };
        let goes_on = DotState { waits: true, ..idle };
        let states = [idle, shown, idle, working, idle, waiting, idle, unread, goes_on];
        assert_eq!(shown_dots(&states), vec![0, 1, 3, 5, 7, 8]);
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
