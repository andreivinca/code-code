//! What a chat holds of its host: the connection, the threads the host lists and the
//! conversations open. It follows the desktop's (`agent-chat-ui`'s `AppStore`), without a
//! view framework: whoever shows the chat passes it the [`News`] as they come, and does
//! what its [`StoreEvent`]s ask.

mod connection;
mod messages;
pub(crate) mod places;
pub(crate) mod selection;
mod settings;

use std::collections::{HashMap, HashSet};
use std::pin::Pin;
use std::sync::Arc;
use std::time::Duration;

use agent_chat_connect::Where;
use agent_chat_model::active::{ActiveThread, ShownBefore, dots_of, history_of};
use agent_chat_model::closing::{Closed, Closes, ClosingThreads, close_together};
use agent_chat_model::limits::PlanLimits;
use agent_chat_model::outbox::{Courier, LOOK_EVERY, Outbox, named_by};
use agent_chat_model::renaming::Renames;
use agent_chat_model::scope::{ChatScope, CreationState, NewThreadRequest, PendingCreation};
use agent_chat_model::threads::started_by;
use agent_chat_model::{active, choice, turns};
use loft_client::model::{ThreadModel, WorkspaceModel};
use loft_client::{Client, ClientEvent};
use loft_protocol::{ErrorBody, ErrorCode, Event, EventEnvelope, HarnessId, HarnessStatus, ItemId, ItemsPage, ModelInfo, Project, ProjectId, Request, Response, SlashCommandInfo, Snapshot, Thread, ThreadId, ThreadStatus, Topic, TurnId};
use ratatui::layout::Position;
use tokio::runtime::Handle;
use tokio::sync::Notify;
use tokio::sync::mpsc::{UnboundedReceiver, UnboundedSender, unbounded_channel};

use connection::What;
pub use places::Places;
pub use connection::News;
pub use messages::{Delivery, Outgoing};
use selection::Selection;

/// How long after connecting the agents are looked for: the threads show first.
const PROBE_AFTER: Duration = Duration::from_millis(350);

/// The folder and agent new threads start with, unless the user picked another agent.
pub struct ChatDefaults {
    pub dir: String,
    pub harness: HarnessId,
}

/// What keeps the chat's state between sessions.
pub struct Kept {
    pub active: Box<dyn active::ActiveThreads>,
    pub choices: Box<dyn choice::AgentChoices>,
    /// The threads the chat started in other folders, which it lists with its own.
    pub elsewhere: Box<dyn Fn() -> Vec<String>>,
    /// The threads closing, which the program's chats and the stores watching their hosts
    /// share.
    pub closing: ClosingThreads,
    /// What was written and not confirmed, which they share too.
    pub outbox: Outbox,
}

impl Default for Kept {
    /// Kept for as long as the chat is open.
    fn default() -> Self {
        Self { active: Box::new(active::KeptInMemory::default()), choices: Box::new(choice::KeptInMemory::default()), elsewhere: Box::new(Vec::new), closing: ClosingThreads::default(), outbox: Outbox::default() }
    }
}

/// What the chat asks whoever shows it to do.
#[derive(Clone, Debug)]
pub enum StoreEvent {
    /// The thread shown closed, or is to, and none shows in its place.
    ActiveThreadClosed(ThreadId),
    /// Close the thread with everything it started, asking the user first when something
    /// of it still runs.
    CloseThread(ThreadId),
    /// Close these threads, one after the other, leaving open those something still runs of.
    CloseIdle(Vec<ThreadId>),
    /// Open the menu of the thread at this place of the screen.
    ShowThreadMenu(ThreadId, Position),
    /// The thread asked for changed, or where it works did: show its workspace.
    SelectWorkspace(ThreadId),
    /// Ask the user how the new thread is made, and answer [`Store::start_configured`].
    ConfigureThread(NewThreadRequest),
    /// Show the file at this path, relative to the folder the thread works in or whole.
    OpenFile { thread: ThreadId, path: String },
    /// Show what is changed where the thread works.
    ShowChanges(ThreadId),
    /// Switch the folder the thread works in to `branch`, as `git switch` does, unless the
    /// thread moved since `revision`.
    SwitchBranch { thread: ThreadId, revision: u64, branch: String },
    /// Open the artifact with this title, which the thread published.
    OpenArtifact { thread: ThreadId, title: String },
    /// Show the thread, of the project at `project_path` on the chat's machine, in that
    /// project's chat.
    OpenThread { thread: ThreadId, project_path: String },
    /// Tell the user.
    Notify { message: String, error: bool },
    /// A message could not be sent: it waits in [`Store::take_unsent`].
    Unsent(ThreadId),
    /// Put `text` on the clipboard.
    Copy(String),
}

/// What is shown of the git repository a thread works in.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ShownGit {
    /// The branch checked out; `None` when none is, or outside a repository.
    pub branch: Option<String>,
    /// How many files are changed.
    pub changed_files: usize,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ConnState {
    Connecting,
    Connected,
    Disconnected(String),
}

/// A conversation open in the chat.
#[derive(Default)]
pub struct Conversation {
    /// `None` until the host sent it.
    pub model: Option<ThreadModel>,
    /// Counts what changed in it, for whoever keeps something made of it.
    pub revision: u64,
    /// The page of older turns is on its way.
    loading_older: bool,
    /// The subagents whose steps were asked for.
    steps_asked: HashSet<ItemId>,
    /// The turn the host said does not run although it is recorded as running.
    absent_turn: Option<TurnId>,
    /// It came on the connection there is: the host tells what changes in it.
    is_current: bool,
}

impl Conversation {
    fn change(&mut self, check_idle: bool, change: impl FnOnce(&mut ThreadModel) -> bool) {
        let Some(model) = &mut self.model else {
            return;
        };
        if change(model) {
            turns::reconcile(model, check_idle, self.absent_turn.as_ref());
            self.revision += 1;
        }
    }

    /// Take in items fetched apart from the snapshot.
    fn merge(&mut self, mut items: Vec<loft_protocol::Item>, older: Option<bool>) {
        self.change(false, |model| {
            turns::reconcile_page(model, &mut items);
            model.merge(items);
            model.older = older.unwrap_or(model.older);
            true
        });
    }
}

pub struct Store {
    runtime: Handle,
    news: UnboundedSender<News>,
    /// Told to end the wait before the next attempt to connect.
    retry: Arc<Notify>,
    /// The machine the host runs on; `None` for this one.
    machine: Option<String>,
    client: Option<Client>,
    pub conn: ConnState,
    pub workspace: WorkspaceModel,
    workspace_sub: Option<u64>,
    /// Whether the host's list of threads came on this connection.
    knows_threads: bool,
    conversations: HashMap<ThreadId, Conversation>,
    subs: HashMap<u64, ThreadId>,
    /// The thread shown.
    selected: Option<ThreadId>,
    selection: Selection,
    /// Whether an empty chat may start a thread by itself: once each time.
    start_when_empty: bool,
    /// The threads being moved to another workspace: nothing may be sent to them.
    moving: HashSet<ThreadId>,
    /// The threads whose last choice of where they work failed, with why.
    unmoved: HashMap<ThreadId, String>,
    /// The closes asked of the host that have not come back yet, in the order asked.
    closes: Closes,
    /// The titles given to threads that the host has not answered for yet.
    renames: Renames,
    /// The threads shown before the one shown now.
    shown_before: ShownBefore,
    /// Sends what was written and the host has not confirmed.
    courier: Courier,
    /// The change of the outbox followed last.
    outbox_seen: u64,
    unsent: HashMap<ThreadId, Vec<Outgoing>>,
    models: HashMap<HarnessId, Result<Vec<ModelInfo>, String>>,
    /// The agents whose models were asked for on this connection.
    models_asked: HashSet<HarnessId>,
    /// The plan limits agents told last.
    limits: HashMap<HarnessId, PlanLimits>,
    pub harness_status: HashMap<HarnessId, HarnessStatus>,
    /// The commands an agent offers in a folder; `None` while asking.
    commands: HashMap<(HarnessId, String), Option<Vec<SlashCommandInfo>>>,
    /// The files searched for last, and what was found.
    looked_for: String,
    files: Vec<String>,
    /// Where the thread asked about last may work.
    places: Places,
    /// What whoever shows the chat read of the git repository the thread shown works in.
    pub git: ShownGit,
    /// `None` for a store that only watches the host's threads.
    defaults: Option<ChatDefaults>,
    /// The host's project of the chat's folder, once it said.
    folder: Option<ProjectId>,
    scope: ChatScope,
    creation: CreationState,
    pending: Option<PendingCreation>,
    kept: Kept,
    /// The thread the user's last choice was picked in.
    picked_in: Option<ThreadId>,
    events: Vec<StoreEvent>,
}

impl Store {
    /// The chat `scope` of the folder of `defaults`, on the host at `place`, and what it is
    /// to take ([`Self::take`]).
    pub fn new(runtime: Handle, place: Where, defaults: ChatDefaults, scope: ChatScope, kept: Kept) -> (Self, UnboundedReceiver<News>) {
        Self::open(runtime, place, Some(defaults), scope, kept)
    }

    /// A store that only hears how the threads of the host at `place` stand, those `closing`
    /// left out, and sends what of `outbox` waits for it, with what other programs leave there
    /// unsent.
    pub fn watching(runtime: Handle, place: Where, closing: ClosingThreads, outbox: Outbox) -> (Self, UnboundedReceiver<News>) {
        let (store, news) = Self::open(runtime, place, None, ChatScope::Standalone, Kept { closing, outbox, ..Kept::default() });
        store.look_for_left();
        (store, news)
    }

    /// Look every now and then for what other programs left unsent.
    fn look_for_left(&self) {
        self.run(async { tokio::time::sleep(LOOK_EVERY).await }, |store, ()| {
            store.courier.outbox().take_left();
            store.follow_outbox();
            store.look_for_left();
        });
    }

    fn open(runtime: Handle, place: Where, defaults: Option<ChatDefaults>, scope: ChatScope, kept: Kept) -> (Self, UnboundedReceiver<News>) {
        let (news, incoming) = unbounded_channel();
        let retry = Arc::new(Notify::new());
        let machine = place.machine().map(str::to_string);
        runtime.spawn(connection::keep(place, news.clone(), retry.clone()));
        let store = Self {
            runtime,
            news,
            retry,
            machine,
            client: None,
            conn: ConnState::Connecting,
            workspace: WorkspaceModel::default(),
            workspace_sub: None,
            knows_threads: false,
            conversations: HashMap::new(),
            subs: HashMap::new(),
            selected: None,
            selection: Selection::Immediate,
            start_when_empty: true,
            moving: HashSet::new(),
            unmoved: HashMap::new(),
            closes: Closes::sharing(kept.closing.clone()),
            renames: Renames::default(),
            shown_before: ShownBefore::default(),
            courier: Courier::sharing(kept.outbox.clone()),
            outbox_seen: 0,
            unsent: HashMap::new(),
            models: HashMap::new(),
            models_asked: HashSet::new(),
            limits: HashMap::new(),
            harness_status: HashMap::new(),
            commands: HashMap::new(),
            looked_for: String::new(),
            files: Vec::new(),
            places: Places::default(),
            git: ShownGit::default(),
            defaults,
            folder: None,
            scope,
            creation: CreationState::Loading,
            pending: None,
            kept,
            picked_in: None,
            events: Vec::new(),
        };
        (store, incoming)
    }

    /// The machine the agents work on; `None` for this one.
    pub fn machine(&self) -> Option<&str> {
        self.machine.as_deref()
    }

    pub fn is_leads(&self) -> bool {
        self.scope == ChatScope::Lead
    }

    /// Whether the host has said which threads it has, since it was last connected to.
    pub fn knows_threads(&self) -> bool {
        self.knows_threads
    }

    /// The folder the chat's new threads work in.
    pub fn dir(&self) -> &str {
        self.defaults.as_ref().map_or("", |defaults| &defaults.dir)
    }

    /// What the chat asked for since the last time.
    pub fn take_events(&mut self) -> Vec<StoreEvent> {
        std::mem::take(&mut self.events)
    }

    /// Ask whoever shows the chat for `event`.
    pub fn ask(&mut self, event: StoreEvent) {
        self.events.push(event);
    }

    /// Tell the user something went wrong.
    pub fn fail(&mut self, message: impl Into<String>) {
        self.ask(StoreEvent::Notify { message: message.into(), error: true });
    }

    fn say(&mut self, message: impl Into<String>) {
        self.ask(StoreEvent::Notify { message: message.into(), error: false });
    }

    /// Try to connect now, rather than at the next attempt.
    pub fn retry_now(&self) {
        self.retry.notify_one();
    }

    pub fn take(&mut self, news: News) {
        match news.0 {
            What::Connected(client) => self.on_connected(client),
            What::Unreachable(why) => self.conn = ConnState::Disconnected(why),
            What::Lost => self.on_lost(),
            What::FromHost(event) => self.on_host_event(*event),
            What::Then(then) => then(self),
        }
    }

    fn on_connected(&mut self, client: Client) {
        self.conn = ConnState::Connected;
        self.subs.clear();
        self.models_asked.clear();
        self.commands.clear();
        self.courier.connected();
        self.workspace_sub = Some(client.subscribe(Topic::Workspace));
        self.client = Some(client);
        if self.defaults.is_some() {
            self.find_folder();
            self.run(async { tokio::time::sleep(PROBE_AFTER).await }, |store, ()| store.probe_agents());
        }
    }

    fn on_lost(&mut self) {
        self.client = None;
        self.knows_threads = false;
        self.closes.clear();
        self.moving.clear();
        for conversation in self.conversations.values_mut() {
            conversation.is_current = false;
        }
        self.conn = ConnState::Disconnected(match &self.machine {
            Some(machine) => format!("Lost the connection to {machine}. Reconnecting…"),
            None => "Lost the connection to the chat's host. Reconnecting…".into(),
        });
    }

    /// Resolve the chat's folder to the host's project of it, once.
    fn find_folder(&mut self) {
        let (Some(client), None, Some(defaults)) = (self.client.clone(), &self.folder, &self.defaults) else {
            return;
        };
        let dir = defaults.dir.clone();
        self.run(async move { agent_chat_connect::add_project(&client, dir).await }, |store, found| match found {
            Ok(project) => {
                store.folder = Some(project);
                if store.knows_threads {
                    store.follow_host_threads();
                }
                store.keep_selection_listed();
                store.refresh_selection();
            }
            Err(error) => store.fail(format!("Couldn't open the folder: {error:#}")),
        });
    }

    /// Run `then` with what `work` answers, once it does.
    fn run<T: Send + 'static>(&self, work: impl Future<Output = T> + Send + 'static, then: impl FnOnce(&mut Self, T) + Send + 'static) {
        let news = self.news.clone();
        self.runtime.spawn(async move {
            let answer = work.await;
            let _ = news.send(News(What::Then(Box::new(move |store| then(store, answer)))));
        });
    }

    /// Ask the host for `body`, then run `then` with its answer or why there is none.
    fn request_result(&self, body: Request, then: impl FnOnce(&mut Self, Result<Response, ErrorBody>) + Send + 'static) {
        self.run(self.answer_to(body), then);
    }

    /// What the host answers to `body`, or why it does not.
    fn answer_to(&self, body: Request) -> impl Future<Output = Result<Response, ErrorBody>> + Send + use<> {
        // Holding the client, it would wait without end for one whose connection is gone.
        let answer = self.client.as_ref().map(|client| -> Pin<Box<dyn Future<Output = _> + Send>> { Box::pin(client.request(body)) });
        async move {
            match answer {
                Some(answer) => answer.await,
                None => Err(ErrorBody::new(ErrorCode::Internal, "The chat's host is not connected")),
            }
        }
    }

    /// Ask the host for `body`; the user is told when it fails.
    fn request(&self, body: Request) {
        self.request_result(body, |store, result| {
            if let Err(error) = result {
                store.fail(error.message);
            }
        });
    }

    fn on_host_event(&mut self, event: ClientEvent) {
        match event {
            ClientEvent::Snapshot { sub_id, snapshot } if Some(sub_id) == self.workspace_sub => {
                self.workspace.apply_snapshot(snapshot);
                self.renames.keep(&mut self.workspace.threads);
                self.on_threads_listed();
            }
            ClientEvent::Snapshot { sub_id, snapshot } => self.take_conversation(sub_id, snapshot),
            ClientEvent::Event { sub_id, event } if Some(sub_id) == self.workspace_sub => self.on_workspace_event(&event),
            ClientEvent::Event { sub_id, event } => {
                self.outbox().told(named_by(&event.event));
                let check_idle = matches!(event.event, Event::ThreadUpdated { .. });
                if let Some(conversation) = self.conversation_of(sub_id) {
                    conversation.change(check_idle, |model| model.apply_event(&event));
                }
            }
            ClientEvent::Delta { sub_id, delta } => {
                if let Some(conversation) = self.conversation_of(sub_id) {
                    conversation.change(false, |model| model.apply_delta(&delta));
                }
            }
            ClientEvent::Fatal(error) => self.fail(error.message),
            _ => {}
        }
    }

    fn conversation_of(&mut self, sub: u64) -> Option<&mut Conversation> {
        self.conversations.get_mut(self.subs.get(&sub)?)
    }

    /// The conversation subscribed to came whole; the older turns read before stay.
    fn take_conversation(&mut self, sub: u64, snapshot: Snapshot) {
        let Some(mut model) = ThreadModel::from_snapshot(snapshot) else {
            return;
        };
        let outbox = self.outbox().clone();
        let Some(conversation) = self.conversation_of(sub) else {
            return;
        };
        outbox.conversation_came(&model);
        conversation.is_current = true;
        turns::reconcile(&mut model, true, conversation.absent_turn.as_ref());
        conversation.model = Some(model);
        conversation.revision += 1;
        conversation.loading_older = false;
        conversation.steps_asked.clear();
    }

    /// The conversation of `id`, once it is open.
    pub fn conversation(&self, id: &ThreadId) -> Option<&Conversation> {
        self.conversations.get(id)
    }

    /// The conversation shown, once the host sent it.
    pub fn shown_model(&self) -> Option<&ThreadModel> {
        self.conversations.get(self.selected.as_ref()?)?.model.as_ref()
    }

    pub fn thread(&self, id: &ThreadId) -> Option<&Thread> {
        self.workspace.thread(id)
    }

    /// Follow the conversation of `id` from now on.
    fn open_conversation(&mut self, id: &ThreadId) {
        self.conversations.entry(id.clone()).or_default();
        self.subscribe(id);
    }

    fn subscribe(&mut self, id: &ThreadId) {
        if self.knows_threads
            && !self.subs.values().any(|watched| watched == id)
            && let Some(client) = &self.client
        {
            self.outbox().conversation_asked(id);
            self.subs.insert(client.subscribe(Topic::Thread(id.clone())), id.clone());
        }
    }

    /// Ask for the turns before those the thread shown has here, one page at a time.
    pub fn load_older(&mut self) {
        let Some(id) = self.selected.clone() else {
            return;
        };
        let Some(conversation) = self.conversations.get_mut(&id).filter(|conversation| !conversation.loading_older) else {
            return;
        };
        let Some(ordinal) = conversation.model.as_ref().filter(|model| model.older).and_then(ThreadModel::first_ordinal) else {
            return;
        };
        conversation.loading_older = true;
        let body = Request::ThreadItems { thread_id: id.clone(), page: ItemsPage::Before { ordinal } };
        self.request_result(body, move |store, result| {
            let Some(conversation) = store.conversations.get_mut(&id) else {
                return;
            };
            conversation.loading_older = false;
            match result {
                Ok(Response::Items { items, older }) => conversation.merge(items, Some(older)),
                Ok(_) => {}
                Err(error) => store.fail(format!("Couldn't read the earlier messages: {}", error.message)),
            }
        });
    }

    /// Ask for everything the subagent `of` of the thread shown did, once.
    pub fn load_steps(&mut self, of: &ItemId) {
        let Some(id) = self.selected.clone() else {
            return;
        };
        if !self.conversations.get_mut(&id).is_some_and(|conversation| conversation.steps_asked.insert(of.clone())) {
            return;
        }
        let body = Request::ThreadItems { thread_id: id.clone(), page: ItemsPage::Steps { of: of.clone() } };
        self.request_result(body, move |store, result| match (result, store.conversations.get_mut(&id)) {
            (Ok(Response::Items { items, .. }), Some(conversation)) => conversation.merge(items, None),
            (Err(error), _) => store.fail(format!("Couldn't read what the agent did: {}", error.message)),
            _ => {}
        });
    }

    pub(super) fn on_workspace_event(&mut self, event: &EventEnvelope) {
        let before = match &event.event {
            Event::ThreadUpdated { thread } | Event::ThreadCreated { thread } => self.workspace.thread(&thread.id).map(Before::of),
            _ => None,
        };
        if !self.workspace.apply_event(event) {
            return;
        }
        self.renames.keep(&mut self.workspace.threads);
        self.outbox().told(named_by(&event.event));
        match &event.event {
            Event::ThreadUpdated { thread } | Event::ThreadCreated { thread } => {
                // The conversation of the one that started it shows how it stands.
                if let Some(conversation) = started_by(thread).and_then(|parent| self.conversations.get_mut(parent)) {
                    conversation.revision += 1;
                }
                let moved = before.as_ref().is_none_or(|before| before.revision != thread.workspace_revision || before.workspace != thread.workspace);
                if moved && self.requested_thread() == Some(&thread.id) {
                    self.refresh_selection();
                }
                if matches!(event.event, Event::ThreadUpdated { .. }) {
                    self.on_thread_updated(thread, before);
                } else {
                    // A message can be written in it before the host tells of it here.
                    self.send_waiting();
                }
            }
            Event::ThreadDeleted { thread_id } => {
                self.outbox().forget(thread_id);
                self.forget_thread(thread_id);
            }
            _ => {}
        }
    }

    fn on_thread_updated(&mut self, thread: &Thread, before: Option<Before>) {
        let activity = before.as_ref().and_then(|before| before.active_at_ms) != thread.active_at_ms;
        if activity && thread.active_at_ms != Some(0) {
            self.closes.told_open(&thread.id);
        }
        let was_active = self.is_active(&thread.id);
        let status = before.as_ref().map(|before| before.status);
        let shown_closed = self.take_closes(thread, activity);
        if thread.active_at_ms != Some(0) {
            self.follow_status(thread, status);
        }
        if activity || (thread.active_at_ms.is_none() && status != Some(thread.status)) {
            self.follow_host_threads();
        }
        // Only now does the list of active threads lack all that closed.
        if shown_closed {
            self.follow_close();
        }
        // Another client opened it again, or its agent works: its workspace can show.
        if !was_active && self.is_active(&thread.id) && self.requested_thread() == Some(&thread.id) {
            self.refresh_selection();
        }
    }

    /// When `thread` is closed, which it `just` became or was, take those that closed with
    /// it as closed too; whether the thread shown is one of them, and was not opened again.
    fn take_closes(&mut self, thread: &Thread, just: bool) -> bool {
        if thread.active_at_ms != Some(0) {
            return false;
        }
        let told = self.closes.told(&thread.id);
        if !just {
            return false;
        }
        let mut shown_closed = self.selected.as_ref() == Some(&thread.id) && told != Closed::Reopened;
        for id in close_together(&mut self.workspace.threads, thread) {
            let told = self.closes.told(&id);
            shown_closed |= self.selected.as_ref() == Some(&id) && told != Closed::Reopened;
        }
        shown_closed
    }

    /// The host's threads came: those it no longer has go, and the open ones are followed.
    fn on_threads_listed(&mut self) {
        let listed: HashSet<ThreadId> = self.workspace.threads.iter().map(|thread| thread.id.clone()).collect();
        let gone: Vec<ThreadId> = self.conversations.keys().filter(|id| !listed.contains(*id)).cloned().collect();
        for id in gone {
            self.forget_thread(&id);
        }
        for thread in self.workspace.threads.iter().filter(|thread| thread.active_at_ms != Some(0)) {
            self.closes.told_open(&thread.id);
        }
        self.outbox().told(self.workspace.threads.iter().flat_map(|thread| &thread.dropped_messages));
        self.knows_threads = true;
        self.send_waiting();
        self.resume_creation();
        // One closed already when it was shown stays, to be read.
        let was_active = self.selected.as_ref().is_some_and(|id| self.is_active(id));
        self.follow_host_threads();
        let closed = |id: &ThreadId| self.workspace.thread(id).is_some_and(|thread| thread.active_at_ms == Some(0));
        if was_active && self.selected.as_ref().is_some_and(closed) {
            self.follow_close();
        }
        self.keep_selection_listed();
        let open: Vec<ThreadId> = self.conversations.keys().cloned().collect();
        for id in open {
            self.subscribe(&id);
        }
        self.refresh_selection();
    }

    /// The thread `id` is gone for good.
    fn forget_thread(&mut self, id: &ThreadId) {
        if self.requested_thread() == Some(id) {
            self.refresh_selection();
        }
        self.selected.take_if(|selected| selected == id);
        self.conversations.remove(id);
        self.unsent.remove(id);
        self.closes.forget(id);
        let over: Vec<u64> = self.subs.iter().filter(|(_, watched)| *watched == id).map(|(sub, _)| *sub).collect();
        for sub in over {
            self.subs.remove(&sub);
            if let Some(client) = &self.client {
                client.unsubscribe(sub);
            }
        }
    }

    /// Whether the chat lists `thread`: one of its folder that its scope holds, or one it
    /// started in another folder.
    pub fn lists(&self, thread: &Thread) -> bool {
        let in_folder = self.folder.as_ref() == Some(&thread.project_id);
        (in_folder || (self.kept.elsewhere)().contains(&thread.id.0)) && self.scope.holds(thread)
    }

    /// Whether [`Self::open_thread`] shows `thread`: one this chat lists, or one of a project.
    pub fn opens_thread(&self, thread: &Thread) -> bool {
        self.lists(thread) || thread.ide_binding.is_some()
    }

    /// Show the thread `id`: here when this chat lists it, else in its own project's chat.
    pub fn open_thread(&mut self, id: ThreadId) {
        let Some(thread) = self.workspace.thread(&id) else {
            return;
        };
        if self.lists(thread) {
            self.select_thread(id);
        } else if let Some(binding) = &thread.ide_binding {
            let project_path = binding.project_path.clone();
            self.ask(StoreEvent::OpenThread { thread: id, project_path });
        }
    }

    pub fn listed_threads(&self) -> impl Iterator<Item = &Thread> {
        self.workspace.threads.iter().filter(|thread| self.lists(thread))
    }

    /// How many agents work now on the host, whatever chat their threads are of.
    pub fn working(&self) -> usize {
        self.workspace.threads.iter().filter(|thread| active::is_working(thread.status)).count()
    }

    /// The dots of the chat `scope` of the folder `in_folder` tells apart, for a store that
    /// watches the host for every chat of its machine.
    pub fn dots_of(&self, scope: &ChatScope, in_folder: impl Fn(&Project) -> bool, active: Vec<ActiveThread>, elsewhere: &[String], shown: Option<&ThreadId>) -> Vec<active::ActiveDot> {
        let live = active::without_idle(active, &self.workspace.threads, shown, active::now_ms());
        let mut dots = dots_of(&self.workspace, scope, in_folder, &live, elsewhere, shown);
        dots.retain(|dot| !self.closes.closing().has(&dot.id));
        dots
    }

    /// The threads of the chat `scope` that were worked in, as [`Self::dots_of`] finds them.
    pub fn history_of(&self, scope: &ChatScope, in_folder: impl Fn(&Project) -> bool, elsewhere: &[String]) -> Vec<active::ActiveDot> {
        history_of(&self.workspace, scope, in_folder, elsewhere)
    }
}

/// What the host said last of a thread that just changed.
struct Before {
    status: ThreadStatus,
    active_at_ms: Option<i64>,
    revision: u64,
    workspace: loft_protocol::ThreadWorkspace,
}

impl Before {
    fn of(thread: &Thread) -> Self {
        Self { status: thread.status, active_at_ms: thread.active_at_ms, revision: thread.workspace_revision, workspace: thread.workspace.clone() }
    }
}
