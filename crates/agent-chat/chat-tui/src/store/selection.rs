//! Which thread the chat shows, which are active, and making new ones.

use agent_chat_model::active::{ActiveThread, is_closed, is_worked_in, is_working, now_ms, opened, shared_threads, still_active, touched, with_records, without_idle};
use agent_chat_model::closing::open_under;
use agent_chat_model::defaults::HostDefaults;
use agent_chat_model::scope::{ChatScope, CreationState, Making, NewThreadRequest, PendingCreation};
use agent_chat_model::threads::{closing_as_idle, started_by};
use loft_protocol::{HarnessId, IdeBinding, Request, Response, Thread, ThreadActivity, ThreadId, ThreadStatus, ThreadWorkspace, WorkIn};

use super::{ConnState, Store, StoreEvent};

/// The thread the chat was asked for. Only a project's chat waits for the program showing
/// it to show the thread's workspace.
#[derive(Default)]
pub(super) enum Selection {
    /// Threads show at once.
    #[default]
    Immediate,
    /// None: the project shows its original workspace.
    Original,
    /// The one used last, preferably this one, once the threads are known.
    Resume(Option<ThreadId>),
    Thread(ThreadId),
}

impl Store {
    /// The thread shown.
    pub fn selected(&self) -> Option<&ThreadId> {
        self.selected.as_ref()
    }

    /// Have whoever shows the chat show the workspace of each thread it shows.
    pub fn coordinate_selection(&mut self) {
        self.selection = Selection::Original;
    }

    pub fn requested_thread(&self) -> Option<&ThreadId> {
        match &self.selection {
            Selection::Thread(id) => Some(id),
            _ => None,
        }
    }

    /// Whether where `id` works is not known for sure: the threads have not come, or it is
    /// being moved.
    pub fn selection_loading(&self, id: &ThreadId) -> bool {
        !self.knows_threads || self.folder.is_none() || self.moving.contains(id)
    }

    /// Show the thread used last, preferably `last`.
    pub fn resume_project(&mut self, last: Option<ThreadId>) {
        if self.pending.is_none() {
            self.selection = Selection::Resume(self.requested_thread().cloned().or(last));
            self.refresh_selection();
        }
    }

    /// The threads or the folder became known, or the thread asked for moved.
    pub(super) fn refresh_selection(&mut self) {
        if let Selection::Resume(last) = &self.selection {
            if !self.knows_threads || self.folder.is_none() {
                return;
            }
            let resumed = self.listed_threads().filter(|thread| thread.status != ThreadStatus::Archived).max_by_key(|thread| {
                let activity = thread.updated_at_ms.max(thread.active_at_ms.unwrap_or_default());
                (last.as_ref() == Some(&thread.id), activity, thread.created_at_ms)
            });
            self.selection = resumed.map_or(Selection::Original, |thread| Selection::Thread(thread.id.clone()));
        }
        if let Some(id) = self.requested_thread().cloned() {
            self.show_listed(&id);
            self.ask(StoreEvent::SelectWorkspace(id));
        }
    }

    pub fn select_thread(&mut self, id: ThreadId) {
        self.pending = None;
        self.keep_open(&id);
        match self.selection {
            Selection::Immediate => self.display_thread(Some(id)),
            _ => {
                self.selection = Selection::Thread(id);
                self.refresh_selection();
            }
        }
    }

    /// The chat was asked for `id`, which has it stay open when it only closes yet: one the
    /// host said is closed is there to be read.
    fn keep_open(&mut self, id: &ThreadId) {
        let is_closed = self.workspace.thread(id).is_some_and(|thread| is_closed(thread, now_ms()));
        if self.closes.closing().has(id) && !is_closed && self.selected.as_ref() != Some(id) {
            self.closes.opens(id);
        }
    }

    /// Show the thread `id`, whose workspace shows already.
    pub fn reveal_presented(&mut self, id: ThreadId) {
        self.pending = None;
        self.selection = Selection::Thread(id.clone());
        self.show_listed(&id);
    }

    /// Show `id` when the chat lists it: it may come from saved state or an agent.
    fn show_listed(&mut self, id: &ThreadId) {
        let listed = self.knows_threads && self.listed_threads().any(|thread| &thread.id == id);
        self.display_thread(listed.then(|| id.clone()));
    }

    /// Show no thread; what is typed in it stays.
    pub fn clear_selection(&mut self) {
        self.pending = None;
        if !matches!(self.selection, Selection::Immediate) {
            self.selection = Selection::Original;
        }
        self.display_thread(None);
    }

    fn display_thread(&mut self, id: Option<ThreadId>) {
        if self.selected == id {
            return;
        }
        if let Some(id) = &id {
            self.start_when_empty = true;
            self.open_conversation(id);
            if self.knows_threads && !self.is_closed(id) {
                self.publish_active(id, ThreadActivity::Open);
            }
        }
        let left = std::mem::replace(&mut self.selected, id);
        self.follow_selection(left);
    }

    /// Let go of the thread shown when the chat does not list it, once that can be told.
    pub(super) fn keep_selection_listed(&mut self) {
        if !self.knows_threads || self.folder.is_none() {
            return;
        }
        let unlisted = self.selected.as_ref().and_then(|id| self.workspace.thread(id)).is_some_and(|thread| !self.lists(thread));
        if unlisted {
            let left = self.selected.take();
            self.follow_selection(left);
        }
    }

    /// The thread shown closed, or is to, here or by another client of the host.
    pub(super) fn follow_close(&mut self) {
        let Some(id) = self.selected.clone() else {
            return;
        };
        self.clear_selection();
        self.start_when_empty = false;
        self.ask(StoreEvent::ActiveThreadClosed(id));
    }

    /// The chat's panel shows again: an empty chat may start a thread.
    pub fn panel_shown(&mut self) {
        self.start_when_empty = true;
    }

    /// Give the chat, which shows, a thread when it has none to show: one nothing was ever
    /// written in, else a new one.
    pub fn fill_when_empty(&mut self) {
        if !self.needs_thread() {
            return;
        }
        let unused = self.listed_threads().filter(|thread| is_unused(thread)).max_by_key(|thread| thread.created_at_ms).map(|thread| thread.id.clone());
        match unused {
            Some(id) => self.select_thread(id),
            None => self.new_thread(),
        }
    }

    fn needs_thread(&self) -> bool {
        self.start_when_empty
            && self.pending.is_none()
            && self.conn == ConnState::Connected
            && self.knows_threads
            && self.folder.is_some()
            && self.selected.is_none()
            && matches!(self.selection, Selection::Immediate | Selection::Original)
    }

    /// Whether a new thread is being made.
    pub fn is_starting(&self) -> bool {
        self.pending.is_some()
    }

    // The active threads.

    /// The active threads the chat lists, the latest to become active first, but those
    /// closing.
    pub fn active_threads(&self) -> Vec<(ActiveThread, &Thread)> {
        let mut active = self.kept.active.list();
        active.retain(|entry| !self.closes.closing().has(&entry.id));
        with_records(active, &self.workspace.threads).filter(|(_, thread)| self.lists(thread)).collect()
    }

    /// Whether the thread `id` is closed, or closing: the chat shows its conversation,
    /// without a composer, till [`Self::reopen`].
    pub fn is_closed(&self, id: &ThreadId) -> bool {
        let Some(thread) = self.workspace.thread(id) else {
            return false;
        };
        match self.closes.closing().has(id) {
            true => is_worked_in(thread),
            false => is_closed(thread, now_ms()) && !self.is_active(id),
        }
    }

    pub(super) fn is_active(&self, id: &ThreadId) -> bool {
        self.kept.active.list().iter().any(|entry| entry.id == *id)
    }

    /// Make the closed thread shown active again, in the workspace it works in.
    pub fn reopen(&mut self) {
        let Some(id) = self.selected.clone() else {
            return;
        };
        self.kept.active.set(opened(self.kept.active.list(), &id, now_ms()));
        self.publish_active(&id, ThreadActivity::Open);
        self.refresh_selection();
    }

    /// The active thread the chat lists used last, besides `closed`.
    pub fn used_last(&self, closed: &ThreadId) -> Option<ThreadId> {
        self.shown_before.used_last(self.active_threads().into_iter().map(|(active, _)| active), closed)
    }

    fn publish_active(&mut self, id: &ThreadId, activity: ThreadActivity) {
        if activity == ThreadActivity::Open && !self.closes.opens(id) {
            return;
        }
        if self.client.is_none() {
            return;
        }
        self.request(Request::SetThreadActive { thread_id: id.clone(), activity, stop: false });
    }

    /// The program showing the chat closes thread `id`: from now on the lists are without it
    /// and the threads under it, and the chat shows none of them. The program says how that
    /// ended with [`Self::answered_close`].
    pub fn starts_closing(&mut self, id: &ThreadId) {
        let under = open_under(&self.workspace.threads, id);
        let is_shown = self.selected.as_ref().is_some_and(|shown| shown == id || under.contains(shown));
        self.closes.start(id.clone(), under, false);
        if is_shown {
            self.follow_close();
        }
    }

    /// Whether the close of `id`, which started, is still to be asked for: neither it nor a
    /// thread that would close with it was opened again.
    pub fn close_is_wanted(&self, id: &ThreadId) -> bool {
        self.closes.is_wanted(id)
    }

    /// The close of thread `id` is over: it `closed` with those under it, or they stay open.
    pub fn answered_close(&mut self, id: &ThreadId, closed: bool) {
        let shown_closing = self.requested_thread().is_some_and(|shown| self.closes.closing().has(shown));
        let reopened = self.closes.answered(id, closed);
        for thread in &reopened {
            self.publish_active(thread, ThreadActivity::Open);
        }
        let shown_opens = self.requested_thread().is_some_and(|shown| match closed {
            // The workspace that showed with it ended with the close.
            true => reopened.contains(shown),
            false => shown_closing && !self.closes.closing().has(shown),
        });
        if shown_opens {
            self.refresh_selection();
        }
    }

    /// The thread `left` was shown until now: it was seen, or closes when nothing was ever
    /// written in it. The one selected becomes active and read, unless it is closed.
    fn follow_selection(&mut self, left: Option<ThreadId>) {
        let now = now_ms();
        let mut active = self.kept.active.list();
        if let Some(left) = left {
            self.shown_before.left(&left);
            let empty = self.workspace.thread(&left).is_some_and(|thread| !is_worked_in(thread)) && !self.closes.closing().has(&left);
            if empty && active.iter().any(|entry| entry.id == left) {
                active.retain(|entry| entry.id != left);
                self.ask(StoreEvent::CloseIdle(vec![left]));
            } else if let Some(entry) = active.iter_mut().find(|entry| entry.id == left) {
                entry.touched_at_ms = now;
            }
        }
        // Until the host's threads come, one that was not active can be a closed one.
        if let Some(selected) = self.selected.as_ref().filter(|id| self.is_active(id) || (self.knows_threads && !self.is_closed(id))) {
            active = opened(active, selected, now);
        }
        // Until the host's threads come, none can be told gone or idle.
        if self.knows_threads {
            active = without_idle(active, &self.workspace.threads, self.selected.as_ref(), now);
        }
        self.kept.active.set(active);
    }

    /// `thread` went from `before` to its status now: one that starts working becomes
    /// active, and one that finishes while it does not show is unread.
    pub(super) fn follow_status(&mut self, thread: &Thread, before: Option<ThreadStatus>) {
        if !self.lists(thread) {
            return;
        }
        let shown = self.selected.as_ref() == Some(&thread.id);
        let unread = match (before.is_some_and(is_working), is_working(thread.status)) {
            (false, true) => false,
            (true, false) if thread.status != ThreadStatus::Archived => !shown,
            _ => return,
        };
        self.kept.active.set(touched(self.kept.active.list(), &thread.id, unread, now_ms()));
    }

    /// The host's threads came: those at work become active, and those gone or idle for too
    /// long close.
    pub(super) fn follow_host_threads(&mut self) {
        let (now, shown) = (now_ms(), self.selected.as_ref());
        let current = self.kept.active.list();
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
            self.publish_active(&id, ThreadActivity::Import);
        }
        if current != active {
            self.kept.active.set(active);
        }
    }

    /// Close every active thread that neither shows nor works.
    pub fn close_idle(&mut self) {
        let is_idle = |(entry, thread): &(ActiveThread, &Thread)| self.selected.as_ref() != Some(&entry.id) && !is_working(thread.status);
        let idle = closing_as_idle(self.active_threads(), |(entry, thread)| (&entry.id, started_by(thread)), is_idle).into_iter().map(|(entry, _)| entry.id).collect();
        self.ask(StoreEvent::CloseIdle(idle));
    }

    // New threads.

    /// Start a new thread, and show it once the host made it.
    pub fn new_thread(&mut self) {
        let Some(defaults) = &self.defaults else {
            return;
        };
        let harness = self.kept.choices.get().map_or_else(|| defaults.harness.clone(), |choice| choice.agent);
        let request = NewThreadRequest::new(defaults.dir.clone(), harness);
        self.clear_selection();
        self.start_when_empty = false;
        self.pending = Some(PendingCreation::Waiting(request));
        self.resume_creation();
    }

    /// New threads of a project's chat are made as `creation` says from now on.
    pub fn set_creation(&mut self, creation: CreationState) {
        self.creation = creation;
        self.resume_creation();
    }

    /// Go on with the gesture that waited for the threads, or for how threads are made.
    pub(super) fn resume_creation(&mut self) {
        if !self.knows_threads {
            return;
        }
        let request = match self.pending.take() {
            Some(PendingCreation::Waiting(request)) => request,
            Some(PendingCreation::Configured(request, making)) => return self.start(request, making),
            other => {
                self.pending = other;
                return;
            }
        };
        let making = match (&self.scope, &self.creation) {
            (ChatScope::Standalone, _) => Making::Unbound,
            (ChatScope::Lead, _) => Making::Lead,
            (ChatScope::Project { .. }, CreationState::Loading) => {
                self.pending = Some(PendingCreation::Waiting(request));
                return;
            }
            (ChatScope::Project { .. }, CreationState::Ready { binding, pinned }) => Making::Bound { binding: binding.clone(), pinned: *pinned },
            (ChatScope::Project { .. }, CreationState::Asks) => {
                self.pending = Some(PendingCreation::Configuring(request.request_id.clone()));
                return self.ask(StoreEvent::ConfigureThread(request));
            }
            (ChatScope::Project { .. }, CreationState::Refused(why)) => {
                let why = format!("Couldn't start the thread: {why}");
                return self.fail(why);
            }
        };
        self.start(request, making);
    }

    /// Whether the user is still asked how the thread of `request` is made.
    pub fn configuring(&self, request: &NewThreadRequest) -> bool {
        matches!(&self.pending, Some(PendingCreation::Configuring(id)) if id == &request.request_id)
    }

    pub fn cancel_configuration(&mut self, request: &NewThreadRequest) {
        if self.configuring(request) {
            self.pending = None;
        }
    }

    /// Make the thread of `request`, bound to `binding`, as the user configured it.
    pub fn start_configured(&mut self, request: NewThreadRequest, binding: IdeBinding, pinned: bool) {
        if self.configuring(&request) {
            self.pending = Some(PendingCreation::Configured(request, Making::Bound { binding, pinned }));
            self.resume_creation();
        }
    }

    /// Make the thread of `request` as `making` says, then show it with the agent, model
    /// and settings picked last.
    fn start(&mut self, mut request: NewThreadRequest, making: Making) {
        let Some(client) = self.client.clone() else {
            return;
        };
        let (id, agent) = (request.request_id.clone(), request.harness.clone());
        self.pending = Some(PendingCreation::Starting(id.clone()));
        let starting = async move {
            // Read as the thread is made: another client can change the default meanwhile.
            let defaults = HostDefaults::read(&client).await;
            if let Some(model) = &defaults.model {
                request.harness = model.agent.clone();
            }
            anyhow::Ok((making.start(&client, request).await?, defaults))
        };
        self.run(starting, move |store, started| store.on_started(&id, &agent, started));
    }

    fn on_started(&mut self, request: &str, agent: &HarnessId, started: anyhow::Result<(ThreadId, HostDefaults)>) {
        if !matches!(&self.pending, Some(PendingCreation::Starting(id)) if id == request) {
            return;
        }
        self.pending = None;
        match started {
            Ok((id, defaults)) => {
                self.apply_choice(&id, agent, defaults);
                self.select_thread(id);
            }
            Err(error) => self.fail(format!("Couldn't start the thread: {error:#}")),
        }
    }

    /// Have the thread `id`, not started yet, work where `work_in` says. Refused, its
    /// messages are held back until a choice succeeds: none goes where the user had just
    /// chosen it not to work.
    pub fn set_thread_workspace(&mut self, id: ThreadId, work_in: WorkIn) {
        let Some(expected_revision) = self.workspace_revision(&id) else {
            return self.fail("The chat's host on this machine is too old to move this thread; update code-code there.");
        };
        if !self.moving.insert(id.clone()) {
            return;
        }
        self.refresh_selection();
        let request = Request::ChooseThreadWorkspace { thread_id: id.clone(), expected_revision, work_in };
        self.request_result(request, move |store, result| {
            store.moving.remove(&id);
            match result {
                Ok(Response::Thread { thread: moved }) => {
                    if let Some(record) = store.workspace.threads.iter_mut().find(|thread| thread.id == id && thread.workspace_revision < moved.workspace_revision) {
                        *record = moved;
                    }
                    store.unmoved.remove(&id);
                    store.outbox().workspace_chosen(&id, Ok(store.thread(&id)));
                }
                result => {
                    let why = result.err().map_or_else(|| "The host did not confirm the workspace".to_owned(), |error| error.message);
                    store.outbox().workspace_chosen(&id, Err(&why));
                    store.unmoved.insert(id, why.clone());
                    store.fail(why);
                }
            }
            store.send_waiting();
            store.refresh_selection();
        });
    }

    /// Have the worktree of the thread `id` made now, before its first message.
    pub fn prepare_thread_workspace(&self, id: ThreadId) {
        self.request(Request::PrepareThreadWorkspace { thread_id: id });
    }

    /// The revision of where `id` works as last heard; `None` when the host counts none.
    pub(super) fn workspace_revision(&self, id: &ThreadId) -> Option<u64> {
        self.workspace.thread(id).map(|thread| thread.workspace_revision).filter(|revision| *revision > 0)
    }

    /// Why nothing can be sent to `id` now, if so.
    pub(super) fn held_back(&self, id: &ThreadId) -> Option<String> {
        let switching = !matches!(self.selection, Selection::Immediate) && (self.requested_thread() != Some(id) || self.selected.as_ref() != Some(id));
        if switching {
            return Some("Wait for the thread's workspace to open before sending.".into());
        }
        self.unmoved.get(id).map(|why| format!("Could not change workspace ({why}). Choose a workspace again."))
    }
}

/// Whether `thread` is as good as a new one: nothing was ever written in it, and still where new ones work.
fn is_unused(thread: &Thread) -> bool {
    !is_worked_in(thread) && thread.workspace == ThreadWorkspace::Local && thread.status == ThreadStatus::Idle
}

#[cfg(test)]
pub(crate) mod tests {
    use loft_client::model::ThreadModel;
    use loft_protocol::ProjectId;

    use super::*;
    use crate::store::Conversation;

    fn thread(id: &str, change: impl FnOnce(&mut Thread)) -> Thread {
        let mut thread: Thread = serde_json::from_value(serde_json::json!({
            "id": id, "project_id": "p", "title": id, "harness": "claude", "cwd": "/src",
            "model": null, "permission_mode": null, "native_session_id": null,
            "status": "idle", "created_at_ms": 0, "updated_at_ms": 0,
        }))
        .unwrap();
        change(&mut thread);
        thread
    }

    /// An empty chat whose host lists `threads`.
    fn chat_of(runtime: &tokio::runtime::Runtime, threads: Vec<Thread>) -> Store {
        let nowhere = agent_chat_connect::Where::Here { host_bin: "/nowhere/agent-chat-host".into() };
        let (mut store, _news) = Store::watching(runtime.handle().clone(), nowhere, Default::default(), Default::default());
        store.conn = ConnState::Connected;
        store.folder = Some(ProjectId("p".into()));
        store.workspace.threads = threads;
        store
    }

    /// A chat that shows the thread of `model`.
    pub fn chat_showing(runtime: &tokio::runtime::Runtime, model: ThreadModel) -> Store {
        let mut store = chat_of(runtime, vec![model.thread.clone()]);
        let id = model.thread.id.clone();
        store.selected = Some(id.clone());
        store.conversations.insert(id, Conversation { model: Some(model), revision: 1, ..Conversation::default() });
        store
    }

    #[test]
    fn an_empty_chat_takes_an_unused_thread_before_it_starts_one() {
        let runtime = tokio::runtime::Runtime::new().unwrap();
        let threads = vec![
            thread("unused", |_| {}),
            thread("used", |thread| thread.started_at_ms = Some(1)),
            thread("drafted", |thread| thread.draft = Some("Half a thought".into())),
            thread("elsewhere", |thread| thread.project_id = ProjectId("other".into())),
        ];
        let mut store = chat_of(&runtime, threads);
        store.fill_when_empty();
        assert_eq!(store.selected(), None, "not before the host's threads came");
        store.knows_threads = true;
        store.fill_when_empty();
        assert_eq!(store.selected(), Some(&ThreadId("unused".into())));
    }

    #[test]
    fn a_closed_thread_chosen_stays_closed_till_it_is_reopened() {
        let runtime = tokio::runtime::Runtime::new().unwrap();
        let mut store = chat_of(&runtime, vec![thread("closed", |thread| {
            thread.started_at_ms = Some(1);
            thread.active_at_ms = Some(0);
        })]);
        let id = ThreadId("closed".into());
        store.select_thread(id.clone());
        store.on_threads_listed();
        assert_eq!((store.selected(), store.is_closed(&id), store.active_threads().len()), (Some(&id), true, 0));
        store.reopen();
        assert_eq!((store.is_closed(&id), store.active_threads().len()), (false, 1));
    }

    #[test]
    fn threads_closed_in_one_change_are_all_closed_at_the_first_event() {
        let runtime = tokio::runtime::Runtime::new().unwrap();
        let open = |thread: &mut Thread| {
            thread.started_at_ms = Some(1);
            thread.active_at_ms = Some(now_ms());
        };
        let mut store = chat_of(&runtime, vec![thread("parent", open), thread("aside", open), thread("other", open)]);
        let id = |id: &str| ThreadId(id.into());
        store.selected = Some(id("aside"));
        store.knows_threads = true;
        store.follow_host_threads();
        let mut parent = thread("parent", open);
        parent.active_at_ms = Some(0);
        parent.closed_with = vec![id("aside")];
        let event = loft_protocol::Event::ThreadUpdated { thread: parent };
        store.on_workspace_event(&loft_protocol::EventEnvelope { seq: 1, at_ms: 1, event });

        assert_eq!(store.selected(), None);
        assert_eq!(store.used_last(&id("aside")), Some(id("other")));
        assert_eq!(store.active_threads().len(), 1);
        let asked = store.take_events();
        assert!(matches!(asked.as_slice(), [.., StoreEvent::ActiveThreadClosed(closed)] if *closed == id("aside")), "{asked:?}");
    }

    #[test]
    fn a_thread_leaves_the_chat_and_its_list_before_the_program_closed_it() {
        let runtime = tokio::runtime::Runtime::new().unwrap();
        let open = |thread: &mut Thread| {
            thread.started_at_ms = Some(1);
            thread.active_at_ms = Some(now_ms());
        };
        let id = |id: &str| ThreadId(id.into());
        let mut store = chat_of(&runtime, vec![thread("parent", open), thread("other", open), thread("child", |thread| {
            open(thread);
            thread.parent = serde_json::from_value(serde_json::json!({ "thread_id": "parent", "kind": "spawned" })).unwrap();
        })]);
        store.selected = Some(id("child"));
        store.knows_threads = true;
        store.follow_host_threads();
        store.starts_closing(&id("parent"));
        let listed = |store: &Store| {
            let mut listed: Vec<_> = store.active_threads().into_iter().map(|(entry, _)| entry.id.0).collect();
            listed.sort();
            listed
        };
        assert_eq!((store.selected(), listed(&store)), (None, vec!["other".to_owned()]));
        assert!(store.is_closed(&id("parent")));
        let asked = store.take_events();
        assert!(matches!(asked.as_slice(), [StoreEvent::ActiveThreadClosed(closed)] if *closed == id("child")), "{asked:?}");

        store.answered_close(&id("parent"), false);
        assert_eq!(listed(&store), ["child", "other", "parent"]);
        assert!(!store.is_closed(&id("parent")));

        store.starts_closing(&id("parent"));
        store.select_thread(id("child"));
        assert_eq!((store.selected(), listed(&store)), (Some(&id("child")), vec!["child".to_owned(), "other".to_owned()]));
        assert!(!store.close_is_wanted(&id("parent")), "it would close the one opened again");
    }

    #[test]
    fn a_renamed_thread_has_its_title_at_once_and_the_one_before_when_that_fails() {
        let runtime = tokio::runtime::Runtime::new().unwrap();
        let nowhere = agent_chat_connect::Where::Here { host_bin: "/nowhere/agent-chat-host".into() };
        let (mut store, mut news) = Store::watching(runtime.handle().clone(), nowhere, Default::default(), Default::default());
        store.workspace.threads = vec![thread("Old", |_| {})];
        let id = ThreadId("Old".into());
        let title = |store: &Store| store.thread(&id).unwrap().title.clone();
        store.rename_thread(id.clone(), "New".into());
        assert_eq!(title(&store), "New");
        while title(&store) == "New" {
            store.take(runtime.block_on(news.recv()).unwrap());
        }
        assert_eq!(title(&store), "Old");
        let told = store.take_events();
        assert!(matches!(told.as_slice(), [.., StoreEvent::Notify { error: true, .. }]), "{told:?}");
    }

    #[test]
    fn the_program_showing_the_chat_closes_its_threads() {
        let runtime = tokio::runtime::Runtime::new().unwrap();
        let open = |thread: &mut Thread| {
            thread.started_at_ms = Some(1);
            thread.active_at_ms = Some(now_ms());
        };
        let mut store = chat_of(&runtime, vec![thread("shown", open), thread("idle", open), thread("busy", |thread| {
            open(thread);
            thread.status = ThreadStatus::Running;
        })]);
        store.selected = Some(ThreadId("shown".into()));
        store.follow_host_threads();
        store.close_idle();
        let asked = store.take_events();
        assert!(matches!(asked.as_slice(), [StoreEvent::CloseIdle(threads)] if *threads == [ThreadId("idle".into())]), "{asked:?}");
    }
}
