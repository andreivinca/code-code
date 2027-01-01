// Taken from Agentloft (https://github.com/agentloft/agentloft, Apache-2.0) at 2413b70: crates/loft-ui/src/store.rs, and changed: one selected thread from agent-chat-host, the threads of the window's folder only, new threads bound to a project's workspace when the program showing the chat says so (`project_threads.rs`), without panes, sidebar, terminals, browser, devices, cards and views, and with code-code's artifacts opened in the browser (`StoreEvent::OpenArtifact`) and the threads of other projects in their own chats (`StoreEvent::OpenThread`).
//! UI-side state: the daemon connection, the mirrored workspace, and one
//! [`ThreadState`] entity per open thread (ADR-0010: client I/O on tokio,
//! state applied on the GPUI main thread).

use agent_chat_connect::Where;
use agent_chat_model::active::ShownBefore;
use agent_chat_model::asides;
use agent_chat_model::closing::Closes;
use agent_chat_model::defaults::HostDefaults;
use gpui_kit::{App, AppContext as _, AsyncApp, Context, Entity, Task, WeakEntity, Window};
use loft_client::model::WorkspaceModel;
use loft_client::{Client, ClientEvent};
use loft_protocol::{
    Attachment, DecisionKind, ErrorBody, Event, HarnessId, ItemId,
    ProjectId, Request, RequestId, RequestStatus, Response, RuntimeRequest, Snapshot, ThreadId, ThreadStatus, Topic,
};
use std::collections::{HashMap, HashSet};
use std::rc::Rc;
use std::time::Duration;
use tokio::sync::mpsc::{self, UnboundedReceiver};

use crate::agent_choice::Pick;
use crate::closing::{StandIn, closes_of_program};
use crate::project_threads::{ChatScope, CreationState, Making, NewThreadRequest, PendingCreation};

mod timeline;
mod workspace_events;

pub use timeline::{CardState, InfoCard, Row, ThreadState, WorkStats, is_steer};
pub(crate) use timeline::{agent_running, is_agent, push_runs};

pub(crate) use agent_chat_model::items::is_noise;
pub(crate) use agent_chat_model::spawned::{agentloft_mcp_op, spawned_thread_id, starts_thread};

pub const BUILD: &str = env!("CARGO_PKG_VERSION");

/// A message on its way out of the composer: what was typed, and the
/// images with it.
#[derive(Clone)]
pub struct Outgoing {
    pub text: String,
    pub images: Vec<crate::attachments::PendingImage>,
}

impl Outgoing {
    pub fn new(text: String, images: Vec<crate::attachments::PendingImage>) -> Self {
        Self { text, images }
    }

    fn is_empty(&self) -> bool {
        self.text.is_empty() && self.images.is_empty()
    }

    fn attachments(&self) -> Vec<Attachment> {
        self.images.iter().map(|i| i.to_attachment()).collect()
    }
}

/// App-wide UI events (e.g. a timeline row asking the panel to open a file).
#[derive(Debug, Clone)]
pub enum StoreEvent {
    /// A chat write succeeded after a possible storage failure.
    ChatSaved,
    /// The thread shown was closed, and none shows in its place.
    ActiveThreadClosed { thread_id: ThreadId },
    /// The thread shown until it was to close stays open, and none shows in its place.
    ThreadStaysOpen { thread_id: ThreadId },
    /// The host created the thread requested by the current gesture.
    ThreadCreated { thread_id: ThreadId },
    /// A desktop project requests a selection, or the selected destination changed.
    SelectWorkspace { thread_id: ThreadId },
    OpenFile {
        thread_id: ThreadId,
        rel_path: String,
    },
    OpenAgent {
        thread_id: ThreadId,
        item_id: ItemId,
    },
    /// Open in the browser the artifact titled `title` that `thread_id` published.
    OpenArtifact {
        thread_id: ThreadId,
        title: String,
    },
    /// Show `thread_id`, a thread of the IDE project at `project_path` on this chat's
    /// machine, in that project's chat.
    OpenThread {
        thread_id: ThreadId,
        project_path: String,
    },
    /// Show what one turn changed in the Changes panel (at `path`, if set).
    OpenTurnDiff {
        thread_id: ThreadId,
        turn_id: loft_protocol::TurnId,
        path: Option<String>,
    },
    /// Show the changes of the project `thread_id` works in, as the host
    /// counted them ([`AppStore::set_git`]).
    ShowChanges { thread_id: ThreadId },
    /// Show `page` of the project `thread_id` works in ([`HostActions::pages`]).
    ShowPage { thread_id: ThreadId, page: ProjectPage },
    /// Show `url` in the side-panel browser.
    Browse { url: String },
    /// An agent is using one of `thread_id`'s browser tabs.
    PageDriven {
        thread_id: ThreadId,
        page: Box<loft_protocol::PageInfo>,
    },
    /// An agent is using a simulator or emulator for `thread_id`.
    DeviceDriven {
        thread_id: ThreadId,
        device: Box<loft_protocol::DeviceInfo>,
    },
    /// `thread_id`'s browser tabs are these now (oldest first).
    PageTabs {
        thread_id: ThreadId,
        pages: Vec<loft_protocol::PageInfo>,
    },
    /// A transient message for the user (toast).
    Notify { message: String, error: bool },
    /// A newer release of an agent's CLI is out (shown once per release).
    AgentUpdate {
        harness: HarnessId,
        version: String,
        /// Agentloft can install it (`UpdateHarness`).
        can_update: bool,
    },
    /// Show (`Some`) or take down (`None`) the "working on it" toast of a
    /// slow action, so its result doesn't sit beside a stale progress note.
    Progress { message: Option<String> },
    /// List what `thread_id` made and what its agent left running.
    ShowWork { thread_id: ThreadId },
    /// Ask the user how the new thread of `request` is made, as the program showing
    /// a project's chat offers ([`CreationState::Asks`]): the program answers
    /// [`AppStore::start_configured`] once the user chose; nothing, when they cancel.
    ConfigureThread { request: NewThreadRequest },
    /// A newly opened thread is ready for the user's next message.
    FocusComposer { thread_id: ThreadId },
    /// Archiving needs confirmation (e.g. the worktree is dirty).
    ConfirmArchive { thread_id: ThreadId, reason: String },
    /// Put queued message `id` back in the composer to edit it.
    EditQueued { thread_id: ThreadId, id: u64 },
    /// A message couldn't be handed to the daemon: it is back in
    /// `AppStore::unsent` for the composer to take.
    Unsent { thread_id: ThreadId },
    /// Slash commands for an agent or thread arrived (refresh open `/` menu).
    CommandsUpdated,
    /// Open a terminal titled `title` where thread `thread_id` works and run
    /// `command` in it (e.g. 1-click agent CLI login).
    RunCommand {
        thread_id: ThreadId,
        title: String,
        command: String,
    },
}

impl gpui_kit::EventEmitter<StoreEvent> for AppStore {}

/// Issue a daemon request from any view entity and handle the result there.
pub fn request_in<T: 'static>(
    store: &Entity<AppStore>,
    body: Request,
    cx: &mut Context<T>,
    then: impl FnOnce(&mut T, Result<Response, ErrorBody>, &mut Context<T>) + 'static,
) {
    let fut: std::pin::Pin<Box<dyn Future<Output = Result<Response, ErrorBody>>>> =
        match store.read(cx).client.clone() {
            Some(client) => Box::pin(client.request(body)),
            None => Box::pin(async {
                Err(ErrorBody::new(
                    loft_protocol::ErrorCode::Internal,
                    "not connected to agentloftd",
                ))
            }),
        };
    cx.spawn(async move |this: WeakEntity<T>, cx: &mut AsyncApp| {
        let result = fut.await;
        let _ = this.update(cx, |this, cx| then(this, result, cx));
    })
    .detach();
}

#[derive(Debug, Clone, PartialEq)]
pub enum ConnState {
    Connecting,
    Connected,
    Disconnected(String),
}

/// Only an embedded project waits for the IDE to accept a selection. While a new
/// thread is being made, a later gesture supersedes its right to take focus.
#[derive(Default)]
enum Selection {
    #[default]
    Immediate,
    Original,
    Resume(Option<ThreadId>),
    Thread(ThreadId),
}

pub struct AppStore {
    runtime: crate::host::Runtime,
    /// Where `agent-chat-host` runs, and so where every thread works.
    place: Where,
    /// Connection attempts that failed in a row (the wait before the next
    /// grows with them).
    failures: u32,
    client: Option<Client>,
    return_check: Option<mpsc::Sender<()>>,
    /// This chat's connection offered for its SSH host's thread images,
    /// taken back when the chat goes.
    offered: Option<crate::host::Offered>,
    pub conn: ConnState,
    pub workspace: WorkspaceModel,
    ws_sub: Option<u64>,
    /// The daemon's thread list has arrived on this connection. Threads are
    /// only watched from then on: one remembered from last time may be gone.
    pub(crate) ws_ready: bool,
    /// Open thread views (subscribed).
    pub threads: HashMap<ThreadId, Entity<ThreadState>>,
    subs: HashMap<u64, ThreadId>,
    /// Optional host-wide watch. Keep only open requests, never the timelines.
    request_subs: Option<HashMap<u64, (ThreadId, Vec<RuntimeRequest>)>>,
    pub selected: Option<ThreadId>,
    /// Desktop projects show the requested thread at once and ask the IDE to resolve where it works.
    selection: Selection,
    /// Allow one automatic start per empty chat, including while + waits for the host.
    start_when_empty: bool,
    /// Draft moves in flight. No send or editor action may target the previous checkout.
    pub(crate) moving: HashSet<ThreadId>,
    /// The closes asked of the host that have not come back yet, in the order asked.
    pub(crate) closes: Closes,
    /// What shows in place of a thread the chat showed, while that one closes.
    pub(crate) stand_in: Option<StandIn>,
    /// The threads shown before the one shown now.
    pub(crate) shown_before: ShownBefore,
    /// Commands an agent offers in a folder, asked without a session
    /// (Codex's skills), by (harness, folder); `None` while asking.
    pub commands: HashMap<(String, String), Option<Vec<loft_protocol::SlashCommandInfo>>>,
    /// Messages the daemon didn't take (it couldn't be reached, say), for
    /// the composer to take back so nothing typed is lost.
    pub unsent: HashMap<ThreadId, Vec<Outgoing>>,
    /// A fork is being prepared (worktree and inherited context).
    forking: bool,
    /// Model pickers' options per harness (`ListModels`).
    pub models: HashMap<HarnessId, Vec<loft_protocol::ModelInfo>>,
    /// Why the last `ListModels` for a harness failed.
    model_errors: HashMap<HarnessId, String>,
    /// Harnesses with an in-flight `ListModels` request (value = generation).
    models_loading: HashMap<HarnessId, u64>,
    models_req_gen: u64,
    /// Installed CLIs (`ProbeHarness`).
    pub harness_status: HashMap<HarnessId, loft_protocol::HarnessStatus>,
    /// `[worktrees]` in the settings (cleaning up merged worktrees).
    pub worktrees_config: loft_config::WorktreeConfig,
    /// `[pricing]` in the settings: API prices over the built-in ones.
    /// (Agentloft reads its settings file; the chat window has none, so
    /// the built-in table prices what an agent doesn't.)
    pub pricing: std::collections::BTreeMap<String, loft_config::ModelPrice>,
    /// The model prices the daemon fetched (models.dev), as it last saved them.
    pub price_catalog: Option<std::sync::Arc<loft_config::pricing::Catalog>>,
    /// Models left out of the pickers, per agent. (Agentloft hides those
    /// its settings name; the chat has no settings, so it hides none.)
    pub hidden_models: HashMap<String, Vec<String>>,
    /// The folder and agent a new thread made from the list starts with.
    defaults: ChatDefaults,
    /// The project of that folder, once the host said: the list shows only
    /// its threads.
    folder: Option<ProjectId>,
    /// What keeps the threads started in other folders, which the list shows
    /// with the folder's own; none when the program showing the chat keeps none.
    other_folders: Option<Rc<dyn OtherFolders>>,
    /// Whose threads the chat lists and makes (`project_threads.rs`).
    pub(crate) scope: ChatScope,
    /// How the user's new threads of a project's chat are made (`project_threads.rs`).
    pub(crate) creation: CreationState,
    /// One gesture owns setup and focus, including while the host reconnects.
    pub(crate) pending: Option<PendingCreation>,
    /// The threads whose last choice of where they work failed, with why: their
    /// messages are held back until a choice succeeds (`project_threads.rs`).
    pub(crate) unmoved: HashMap<ThreadId, String>,
    /// What switches the branch of the folders the threads work in, when the program
    /// showing the chat does (`project_threads.rs`).
    pub(crate) thread_branches: Option<Rc<dyn crate::project_threads::ThreadBranches>>,
    /// Closes the chat's threads with what else belongs to them; `None` closes them at the
    /// host.
    pub(crate) thread_closer: Option<Rc<dyn crate::closing::ThreadCloser>>,
    /// What keeps the active threads (`active.rs`).
    pub(crate) active: Rc<dyn crate::active::ActiveThreads>,
    /// What keeps the user's last choice of agent, model, effort and permission
    /// mode (`agent_choice.rs`).
    pub(crate) agent_choices: Rc<dyn crate::agent_choice::AgentChoices>,
    /// The thread the user's last choice was picked in.
    pub(crate) picked_in: Option<ThreadId>,
    /// What the program showing the chat opens for it.
    host_actions: HostActions,
    /// The git repository of the chat's folder, as the program showing the chat
    /// reads it; `None` where it reads none.
    git: Option<ProjectGit>,
}

/// What the program showing the chat reads of the git repository of the chat's folder.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ProjectGit {
    /// The branch checked out; `None` when none is (a detached head).
    pub branch: Option<String>,
    /// How many files are changed.
    pub changed_files: usize,
}

/// What the program showing the chat opens for it, which the chat can't show
/// itself. The chat offers only what it opens.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct HostActions {
    /// A subagent's conversation ([`StoreEvent::OpenAgent`]).
    pub open_agent: bool,
    /// A published artifact ([`StoreEvent::OpenArtifact`]).
    pub open_artifact: bool,
    /// A thread of another project, in that project's chat ([`StoreEvent::OpenThread`]).
    pub open_thread: bool,
    /// The pages of the project a thread works in ([`StoreEvent::ShowPage`]), and its
    /// changes even while it has none. The phone opens these pages from the
    /// bottom toolbar and includes search in Explorer.
    pub pages: bool,
}

impl Default for HostActions {
    fn default() -> Self {
        Self { open_agent: true, open_artifact: true, open_thread: true, pages: false }
    }
}

/// A page of a project the program showing the chat shows of it, besides its changes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ProjectPage {
    /// Its files.
    Explorer,
    /// The search through its files.
    Search,
    /// What it runs.
    Run,
}

/// What the program showing the chat keeps of the threads a new thread of its
/// folder moved to other folders, which the chat lists with its own.
pub trait OtherFolders {
    /// Whether the chat started `thread` in another folder.
    fn has(&self, thread: &ThreadId) -> bool;

    /// Remember that the chat started `thread` in another folder.
    fn add(&self, thread: &ThreadId);

    /// Ask the user for a folder of the host's computer for a new thread to work
    /// in; `None` when they pick none.
    fn choose(&self, window: &mut Window, cx: &mut App) -> Task<Option<String>>;
}

/// The folder and fallback agent for threads started from a chat.
pub struct ChatDefaults {
    pub dir: String,
    pub harness: HarnessId,
}

type StartedThread = (ThreadId, HostDefaults);

impl AppStore {
    /// Connect to `place` and list the threads of this folder and scope.
    pub fn new(
        runtime: crate::host::Runtime,
        place: Where,
        defaults: ChatDefaults,
        scope: ChatScope,
        cx: &mut Context<Self>,
    ) -> Self {
        let mut this = Self {
            runtime,
            place,
            start_when_empty: true,
            failures: 0,
            client: None,
            return_check: None,
            offered: None,
            conn: ConnState::Connecting,
            workspace: WorkspaceModel::default(),
            ws_sub: None,
            ws_ready: false,
            threads: HashMap::new(),
            subs: HashMap::new(),
            request_subs: None,
            selected: None,
            selection: Selection::Immediate,
            moving: Default::default(),
            closes: closes_of_program(cx),
            stand_in: None,
            shown_before: ShownBefore::default(),
            commands: HashMap::new(),
            unsent: HashMap::new(),
            forking: false,
            models: HashMap::new(),
            model_errors: HashMap::new(),
            models_loading: HashMap::new(),
            models_req_gen: 0,
            harness_status: HashMap::new(),
            worktrees_config: Default::default(),
            pricing: Default::default(),
            price_catalog: None,
            hidden_models: HashMap::new(),
            defaults,
            folder: None,
            other_folders: None,
            scope,
            creation: CreationState::Loading,
            pending: None,
            unmoved: HashMap::new(),
            thread_branches: None,
            thread_closer: None,
            active: Rc::new(crate::active::KeptInMemory::default()),
            agent_choices: Rc::new(crate::agent_choice::KeptInMemory::default()),
            picked_in: None,
            host_actions: HostActions::default(),
            git: None,
        };
        this.connect(cx);
        this
    }

    fn connect(&mut self, cx: &mut Context<Self>) {
        self.conn = ConnState::Connecting;
        cx.notify();
        let connecting = crate::host::connect(self.runtime.clone(), self.place.clone(), BUILD);
        cx.spawn(
            async move |this: WeakEntity<Self>, cx: &mut AsyncApp| match connecting.await {
                Ok((client, rx)) => {
                    let (check, checks) = mpsc::channel(1);
                    if this.update(cx, |store, cx| {
                        store.return_check = Some(check);
                        store.on_connected(client, cx);
                    }).is_ok() {
                        pump(this, rx, checks, cx).await;
                    }
                }
                Err(err) => {
                    tracing::error!("connect failed: {err:#}");
                    let Ok(wait) = this.update(cx, |store, cx| {
                        store.conn = ConnState::Disconnected(format!("{err:#}"));
                        store.failures += 1;
                        cx.notify();
                        // Another computer may be asleep or offline: try
                        // less often the longer it stays away.
                        if store.remote().is_some() {
                            Duration::from_secs(2u64.pow(store.failures.min(5)).min(30))
                        } else {
                            Duration::from_secs(2)
                        }
                    }) else {
                        return;
                    };
                    cx.background_executor().timer(wait).await;
                    let _ = this.update(cx, |store, cx| {
                        // Unless "Try again" already did.
                        if matches!(store.conn, ConnState::Disconnected(_)) {
                            store.connect(cx)
                        }
                    });
                }
            },
        )
        .detach();
    }

    fn on_connected(&mut self, client: Client, cx: &mut Context<Self>) {
        tracing::info!(daemon = %client.welcome().daemon_build, pid = client.welcome().daemon_pid, "connected");
        self.conn = ConnState::Connected;
        self.failures = 0;
        // Open threads are watched once the thread list is in (see
        // `on_workspace_snapshot`).
        self.subs.clear();
        self.ws_ready = false;
        self.ws_sub = Some(client.subscribe(Topic::Workspace));
        if let Some(host) = self.place.route() {
            self.offered = Some(crate::host::set_remote_client(host, client.clone()));
        }
        self.client = Some(client);
        self.models_loading.clear();
        // Let the workspace and selected thread paint first before kicking off
        // CLI probes and model queries (each spawns agent subprocesses).
        cx.spawn(async move |this: WeakEntity<Self>, cx: &mut AsyncApp| {
            cx.background_executor()
                .timer(Duration::from_millis(350))
                .await;
            let _ = this.update(cx, |store, cx| {
                if matches!(store.conn, ConnState::Connected) {
                    store.probe_harnesses(cx);
                }
            });
        })
        .detach();
        self.find_folder(cx);
        cx.notify();
    }

    /// Resolve the folder to its host project once.
    fn find_folder(&mut self, cx: &mut Context<Self>) {
        let (Some(client), None) = (self.client.clone(), &self.folder) else {
            return;
        };
        let dir = self.defaults.dir.clone();
        let finding = self
            .runtime
            .spawn(async move { agent_chat_connect::add_project(&client, dir).await });
        cx.spawn(async move |this: WeakEntity<Self>, cx: &mut AsyncApp| {
            let found = finding.await.map_err(anyhow::Error::from).flatten();
            let _ = this.update(cx, |store, cx| match found {
                Ok(project) => {
                    store.folder = Some(project);
                    if store.ws_ready {
                        store.follow_host_threads(cx);
                    }
                    store.keep_selection_listed(cx);
                    store.refresh_selection(cx);
                    cx.notify();
                }
                Err(err) => store.fail(format!("Couldn't open the folder: {err:#}"), cx),
            });
        })
        .detach();
    }

    /// Whether the list shows `thread`: one of the window's folder that the chat's
    /// scope holds, once the host said which project that folder is, or one started
    /// in another folder and remembered by this project.
    pub fn lists(&self, thread: &loft_protocol::Thread) -> bool {
        let elsewhere = self.other_folders.as_ref().is_some_and(|folders| folders.has(&thread.id));
        let same_folder = self.folder.as_ref() == Some(&thread.project_id);
        (same_folder || elsewhere) && self.scope.holds(thread)
    }

    /// The threads the list shows, of all those the host keeps ([`Self::lists`]).
    pub fn listed_threads(&self) -> impl Iterator<Item = &loft_protocol::Thread> {
        self.workspace.threads.iter().filter(|thread| self.lists(thread))
    }

    /// Let go of the thread selected when the list doesn't show it (one the program
    /// remembered of another project of the folder, say), once the host listed its
    /// threads and said which project the folder is.
    fn keep_selection_listed(&mut self, cx: &mut Context<Self>) {
        if !self.ws_ready || self.folder.is_none() {
            return;
        }
        let unlisted = self
            .selected
            .as_ref()
            .and_then(|id| self.workspace.threads.iter().find(|thread| &thread.id == id))
            .is_some_and(|thread| !self.lists(thread));
        if unlisted {
            let left = self.selected.take();
            self.follow_selection(left, cx);
            cx.notify();
        }
    }

    /// Have `folders` keep the threads started in other folders: a new thread
    /// offers to move to another folder.
    pub fn set_other_folders(&mut self, folders: Rc<dyn OtherFolders>) {
        self.other_folders = Some(folders);
    }

    /// What keeps the threads started in other folders, when something does.
    pub fn other_folders(&self) -> Option<Rc<dyn OtherFolders>> {
        self.other_folders.clone()
    }

    /// A model's name as the agent lists it (`gpt-6.1-sol` → its display
    /// name), else a tidied id.
    pub fn model_display(&self, harness: &HarnessId, model: &str) -> String {
        self.models
            .get(harness)
            .and_then(|list| {
                list.iter()
                    .find(|k| k.id == model || k.resolved_id.as_deref() == Some(model))
            })
            .map(|k| k.display_name.clone())
            .unwrap_or_else(|| crate::workspace::pretty_model(model))
    }

    /// Whether `harness`'s models are currently being fetched.
    pub fn is_models_loading(&self, harness: &HarnessId) -> bool {
        self.models_loading.contains_key(harness)
    }

    /// Fetch `harness`'s models unless they're already here.
    pub fn ensure_models(&mut self, harness: HarnessId, cx: &mut Context<Self>) {
        if !self.models.get(&harness).is_some_and(|m| !m.is_empty()) {
            self.fetch_models(harness, cx);
        }
    }

    /// Ask the daemon to re-query `harness`'s CLI for its current models,
    /// bypassing its cache.
    pub fn refresh_models(&mut self, harness: HarnessId, cx: &mut Context<Self>) {
        self.fetch_models_inner(harness, true, cx);
    }

    fn fetch_models(&mut self, harness: HarnessId, cx: &mut Context<Self>) {
        self.fetch_models_inner(harness, false, cx);
    }

    fn fetch_models_inner(&mut self, harness: HarnessId, refresh: bool, cx: &mut Context<Self>) {
        if !refresh && self.models_loading.contains_key(&harness) {
            return;
        }
        self.models_req_gen += 1;
        let seq = self.models_req_gen;
        self.models_loading.insert(harness.clone(), seq);
        cx.notify();
        let body = Request::ListModels {
            harness: harness.clone(),
            refresh,
        };
        self.request_result(body, cx, move |store, result, cx| {
            if store.models_loading.get(&harness) != Some(&seq) {
                return;
            }
            store.models_loading.remove(&harness);
            match result {
                Ok(Response::Models { models }) => {
                    store.model_errors.remove(&harness);
                    store.models.insert(harness, models);
                }
                Ok(_) => {}
                Err(err) => {
                    let had_models = store.models.get(&harness).is_some_and(|m| !m.is_empty());
                    store
                        .model_errors
                        .insert(harness.clone(), err.message.clone());
                    if refresh && had_models {
                        let name = crate::workspace::harness_name(&harness);
                        store.fail(
                            format!("Couldn't refresh {name}'s models: {}", err.message),
                            cx,
                        );
                    }
                }
            }
            cx.notify();
        });
    }

    /// What a model list shows while `harness` has no models: still
    /// asking, why asking failed, or that it offered none.
    pub fn models_note(&self, harness: &HarnessId) -> String {
        if self.models_loading.contains_key(harness) {
            return "Asking the agent for its models…".into();
        }
        if let Some(err) = self.model_errors.get(harness) {
            return format!("Couldn't get the agent's models: {err}");
        }
        match self.models.get(harness) {
            Some(_) => "The agent didn't list any models. It uses its own default.".into(),
            None => "Asking the agent for its models…".into(),
        }
    }

    /// Every agent the picker offers: the built-in ones found. (Agentloft
    /// adds the `[[harness.acp]]` agents of its settings; the chat's are
    /// the host's, which it doesn't read.)
    pub fn available_harnesses_all(&self) -> Vec<(String, String)> {
        self.available_harnesses()
            .into_iter()
            .map(|(id, name)| (id.to_owned(), name.to_owned()))
            .collect()
    }

    /// Refresh which agent CLIs are installed.
    pub fn probe_harnesses(&mut self, cx: &mut Context<Self>) {
        let all: Vec<HarnessId> = [
            HarnessId::CLAUDE,
            HarnessId::CODEX,
            HarnessId::OPENCODE,
            HarnessId::ANTIGRAVITY,
            HarnessId::KIRO,
            crate::workspace::COPILOT,
        ]
        .into_iter()
        .map(|h| HarnessId(h.into()))
        .collect();
        for harness in all {
            let body = Request::ProbeHarness {
                harness: harness.clone(),
            };
            self.request_result(body, cx, move |store, result, cx| {
                if let Ok(Response::HarnessStatus { status }) = result {
                    let installed = status.installed;
                    store.harness_status.insert(harness.clone(), status);
                    // Only query models for installed agents (avoids
                    // spawning ACP servers for missing CLIs).
                    if installed {
                        store.ensure_models(harness, cx);
                    }
                    cx.notify();
                }
            });
        }
    }

    /// Offer optional ACP agents once their CLI is found.
    pub fn available_harnesses(&self) -> Vec<(&'static str, &'static str)> {
        let mut out = vec![
            (HarnessId::CLAUDE, "Claude Code"),
            (HarnessId::CODEX, "Codex"),
        ];
        for (id, name) in [
            (HarnessId::OPENCODE, "OpenCode"),
            (HarnessId::ANTIGRAVITY, "Antigravity"),
            (HarnessId::KIRO, "Kiro"),
            (crate::workspace::COPILOT, "GitHub Copilot"),
        ] {
            if self
                .harness_status
                .get(&HarnessId(id.into()))
                .is_some_and(|s| s.installed)
            {
                out.push((id, name));
            }
        }
        out
    }

    fn on_disconnected(&mut self, cx: &mut Context<Self>) {
        self.return_check = None;
        self.offered = None;
        self.client = None;
        self.closes.clear();
        self.ws_ready = false;
        if let Some(subs) = &mut self.request_subs {
            subs.clear();
        }
        self.conn = ConnState::Disconnected(match self.remote() {
            Some(host) => format!("Lost the connection to {host}. Reconnecting…"),
            None => "connection to agent-chat-host lost".into(),
        });
        cx.notify();
        // Reconnect (respawning the daemon if it died).
        cx.spawn(async move |this: WeakEntity<Self>, cx: &mut AsyncApp| {
            cx.background_executor()
                .timer(Duration::from_millis(500))
                .await;
            let _ = this.update(cx, |store, cx| {
                if matches!(store.conn, ConnState::Disconnected(_)) {
                    store.connect(cx);
                }
            });
        })
        .detach();
    }

    /// Subscribe only while a thread needs input. Workspace events carry its
    /// status, but only thread snapshots and events carry the questions and
    /// allowed decisions. These subscriptions never select or mark a chat read.
    pub fn watch_requests(&mut self) {
        self.request_subs.get_or_insert_with(HashMap::new);
        self.sync_request_subs();
    }

    pub fn pending_requests(&self) -> impl Iterator<Item = &RuntimeRequest> {
        self.request_subs.iter().flat_map(|subs| subs.values()).flat_map(|(_, requests)| requests)
    }

    fn sync_request_subs(&mut self) {
        let (Some(subs), Some(client)) = (&mut self.request_subs, &self.client) else { return };
        if !self.ws_ready {
            return;
        }
        let mut waiting: HashSet<_> = self.workspace.threads.iter()
            .filter(|t| t.status == ThreadStatus::WaitingApproval)
            .map(|t| &t.id).collect();
        subs.retain(|sub, (id, _)| {
            if waiting.remove(&*id) {
                return true;
            }
            client.unsubscribe(*sub);
            false
        });
        for id in waiting {
            let sub = client.subscribe(Topic::Thread(id.clone()));
            subs.insert(sub, (id.clone(), Vec::new()));
        }
    }

    fn on_client_event(&mut self, event: ClientEvent, cx: &mut Context<Self>) {
        match event {
            ClientEvent::Snapshot { sub_id, snapshot } => {
                if Some(sub_id) == self.ws_sub {
                    self.workspace.apply_snapshot(snapshot);
                    self.on_workspace_snapshot(cx);
                    self.sync_request_subs();
                    self.refresh_selection(cx);
                    cx.notify();
                } else if let Some((id, pending)) = self.request_subs.as_mut().and_then(|subs| subs.get_mut(&sub_id)) {
                    if let Snapshot::Thread { requests, .. } = snapshot {
                        *pending = requests.into_iter().filter(|r| r.thread_id == *id && r.status == RequestStatus::Open).collect();
                        cx.notify();
                    }
                } else if let Some(id) = self.subs.get(&sub_id)
                    && let Some(entity) = self.threads.get(id)
                {
                    entity.update(cx, |t, cx| t.apply_snapshot(snapshot, cx));
                }
            }
            ClientEvent::Event { sub_id, event } => {
                if Some(sub_id) == self.ws_sub {
                    self.on_workspace_event(&event, cx);
                } else if let Some((id, pending)) = self.request_subs.as_mut().and_then(|subs| subs.get_mut(&sub_id)) {
                    if let Event::RequestOpened { request } | Event::RequestUpdated { request } = event.event
                        && request.thread_id == *id
                    {
                        pending.retain(|r| r.id != request.id);
                        if request.status == RequestStatus::Open {
                            pending.push(request);
                        }
                        cx.notify();
                    }
                } else if let Some(id) = self.subs.get(&sub_id).cloned()
                    && let Some(entity) = self.threads.get(&id).cloned()
                {
                    entity.update(cx, |t, cx| t.apply_event(&event, cx));
                    if self.selected.as_ref() == Some(&id)
                        && (matches!(&event.event, Event::TurnStarted { .. } | Event::QueueUpdated { .. })
                            || matches!(&event.event, Event::TurnUpdated { turn } if turn.status.is_terminal()))
                    {
                        cx.emit(StoreEvent::ChatSaved);
                    }
                }
            }
            ClientEvent::Delta { sub_id, delta } => {
                if let Some(id) = self.subs.get(&sub_id)
                    && let Some(entity) = self.threads.get(id)
                {
                    entity.update(cx, |t, cx| t.apply_delta(&delta, cx));
                }
            }
            ClientEvent::Fatal(err) => self.fail(err.message, cx),
            ClientEvent::Disconnected => self.on_disconnected(cx),
            // Terminals, the browser and devices: the chat shows none.
            _ => {}
        }
    }

    // -- actions ------------------------------------------------------------

    /// A thread's live state, loading it if needed (without selecting it).
    pub fn ensure_thread(&mut self, id: &ThreadId, cx: &mut Context<Self>) -> Entity<ThreadState> {
        if let Some(entity) = self.threads.get(id) {
            return entity.clone();
        }
        let store = cx.entity().downgrade();
        let elsewhere = self.is_elsewhere();
        if let Some(host) = self.place.route() {
            crate::host::note_remote(host, [id.clone()]);
        }
        let entity = cx.new(|cx| ThreadState::new(id.clone(), store, elsewhere, cx));
        let live = self.live_spawned(id);
        entity.update(cx, |t, cx| t.set_live_spawned(live, cx));
        self.threads.insert(id.clone(), entity.clone());
        if self.ws_ready
            && let Some(client) = &self.client
        {
            let sub = client.subscribe(Topic::Thread(id.clone()));
            self.subs.insert(sub, id.clone());
        }
        entity
    }

    /// Only a close for this thread can dismiss it. Other updates can arrive while a reopen is in flight.
    /// The active thread used last shows in its place when `shows_next`, if there is one.
    pub(crate) fn follow_close(&mut self, shows_next: bool, cx: &mut Context<Self>) {
        let Some(thread_id) = self.selected.clone() else {
            return;
        };
        let next = self.shown_before.used_last(self.active_threads().into_iter().map(|(active, _)| active), &thread_id);
        if let Some(next) = next.filter(|_| shows_next) {
            self.select_thread(next, cx);
            return;
        }
        self.clear_selection(cx);
        // The chat can draw another frame before it lists its threads or the IDE hides it.
        self.start_when_empty = false;
        cx.emit(StoreEvent::ActiveThreadClosed { thread_id });
    }

    /// Allow an empty project chat to start a thread again when its panel reopens.
    pub fn panel_shown(&mut self) {
        self.start_when_empty = true;
    }

    pub(crate) fn needs_thread(&self) -> bool {
        self.start_when_empty && self.pending.is_none() && self.conn == ConnState::Connected && self.selected.is_none()
            && matches!(self.selection, Selection::Immediate | Selection::Original)
    }

    /// Start a new thread with the folder and agent the window began with,
    /// and show it once the host has made it (nothing shows till then).
    pub fn new_thread(&mut self, cx: &mut Context<Self>) {
        self.clear_selection(cx);
        let harness = self.agent_for_new_thread(self.defaults.harness.clone());
        self.request_creation(self.defaults.dir.clone(), harness, cx);
    }

    /// Start a thread in `dir` with the agent of `thread`, a new one with no
    /// message yet, in its place: the chat lists the new one with its own
    /// threads, and `thread` is deleted. A Lead's is the Lead's; any other is
    /// bound to no project, its folder's own.
    pub fn move_new_thread(&mut self, thread: ThreadId, dir: String, cx: &mut Context<Self>) {
        let harness = self
            .threads
            .get(&thread)
            .and_then(|state| Some(state.read(cx).model.as_ref()?.thread.harness.clone()));
        let Some(harness) = harness else {
            return;
        };
        let making = match self.scope {
            ChatScope::Lead => Making::Lead,
            ChatScope::Standalone | ChatScope::Project { .. } => Making::Unbound,
        };
        let agent = harness.clone();
        let Some(client) = self.client.clone() else { return };
        let request = NewThreadRequest::new(dir, harness);
        let starting = self.runtime.spawn(async move {
            // The thread moved keeps its agent, so the host's model does not count.
            let defaults = HostDefaults { model: None, ..HostDefaults::read(&client).await };
            anyhow::Ok((making.start(&client, request).await?, defaults))
        });
        cx.spawn(async move |this: WeakEntity<Self>, cx: &mut AsyncApp| {
            let started = starting.await.map_err(anyhow::Error::from).flatten();
            let _ = this.update(cx, |store, cx| match started {
                Ok((id, defaults)) => {
                    store.apply_choice(&id, &agent, defaults, cx);
                    if let Some(folders) = &store.other_folders {
                        folders.add(&id);
                    }
                    store.select_thread(id, cx);
                    store.request(Request::DeleteThread { thread_id: thread }, cx, |_, _, _| {});
                }
                Err(err) => store.fail(format!("Couldn't start the thread there: {err:#}"), cx),
            });
        })
        .detach();
    }

    /// The host making the thread of `request` as `making` says; `None` while the
    /// chat is not connected.
    pub(crate) fn starting(
        &self,
        mut request: NewThreadRequest,
        making: Making,
    ) -> Option<tokio::task::JoinHandle<anyhow::Result<StartedThread>>> {
        let client = self.client.clone()?;
        Some(self.runtime.spawn(async move {
            // Read at creation time so another client can change the default
            // while this chat stays open. Older hosts have no settings API.
            let defaults = HostDefaults::read(&client).await;
            if let Some(model) = &defaults.model {
                request.harness = model.agent.clone();
            }
            let id = making.start(&client, request).await?;
            Ok((id, defaults))
        }))
    }

    /// Have the embedding IDE coordinate both panes. Other clients select immediately.
    pub fn coordinate_selection(&mut self) {
        self.selection = Selection::Original;
    }

    /// Keep the gesture identity through plugin configuration and a host reconnect.
    fn request_creation(&mut self, dir: String, harness: HarnessId, cx: &mut Context<Self>) {
        self.start_when_empty = false;
        self.pending = Some(PendingCreation::Waiting(NewThreadRequest::new(dir, harness)));
        self.resume_creation(cx);
    }

    /// The phone selects immediately. The desktop can still be waiting for
    /// the host to list a newly created thread when its draft arrives.
    pub(crate) fn creation_selected(&self, id: &ThreadId) -> bool {
        match self.selection {
            Selection::Immediate => self.selected.as_ref() == Some(id),
            _ => self.requested_thread() == Some(id),
        }
    }

    pub fn requested_thread(&self) -> Option<&ThreadId> {
        match &self.selection {
            Selection::Thread(id) => Some(id),
            _ => None,
        }
    }

    /// A cached destination stays visible offline, but a pending move invalidates it.
    pub fn workspace_moving(&self, id: &ThreadId) -> bool {
        self.moving.contains(id)
    }

    /// A missing record during restore or a move must not be interpreted as Local.
    pub fn selection_loading(&self, id: &ThreadId) -> bool {
        !self.ws_ready || self.folder.is_none() || self.workspace_moving(id)
    }

    /// A project click may arrive before the first snapshot or folder lookup.
    pub fn resume_project(&mut self, last: Option<ThreadId>, cx: &mut Context<Self>) {
        if self.pending.is_some() {
            return;
        }
        self.selection = Selection::Resume(self.requested_thread().cloned().or(last));
        self.refresh_selection(cx);
    }

    /// A snapshot or a folder lookup can complete a request made during restore.
    pub(crate) fn refresh_selection(&mut self, cx: &mut Context<Self>) {
        if let Selection::Resume(last) = &self.selection {
            if !self.ws_ready || self.folder.is_none() {
                return;
            }
            // Closed threads still belong to the project. Prefer the saved selection,
            // then the most recently used thread in this project's history.
            let resume = self.listed_threads()
                .filter(|thread| thread.status != ThreadStatus::Archived)
                .max_by_key(|thread| {
                    let activity = thread.updated_at_ms.max(thread.active_at_ms.unwrap_or_default());
                    (last.as_ref() == Some(&thread.id), activity, thread.created_at_ms)
                })
                .map(|thread| thread.id.clone());
            self.selection = resume.map_or(Selection::Original, Selection::Thread);
            cx.notify();
        }
        if let Some(thread_id) = self.requested_thread().cloned() {
            self.show_listed(&thread_id, cx);
            cx.emit(StoreEvent::SelectWorkspace { thread_id });
        }
    }

    /// Show a known conversation immediately while the IDE resolves its files.
    pub fn select_thread(&mut self, id: ThreadId, cx: &mut Context<Self>) {
        self.pending = None;
        self.keep_open(&id, cx);
        if matches!(self.selection, Selection::Immediate) {
            self.display_thread(Some(id), cx);
        } else {
            self.selection = Selection::Thread(id);
            self.refresh_selection(cx);
        }
    }

    /// Whether [`Self::open_thread`] shows `thread`: one this chat lists, or one of another
    /// project when the program showing the chat opens those.
    pub(crate) fn opens_thread(&self, thread: &loft_protocol::Thread) -> bool {
        self.lists(thread) || (self.host_actions.open_thread && thread.ide_binding.is_some())
    }

    /// Show the thread `id`: here when this chat lists it, else in its own project's chat.
    pub(crate) fn open_thread(&mut self, id: ThreadId, cx: &mut Context<Self>) {
        let Some(thread) = self.workspace.threads.iter().find(|thread| thread.id == id) else {
            return;
        };
        if self.lists(thread) {
            self.select_thread(id, cx);
        } else if let Some(binding) = &thread.ide_binding {
            cx.emit(StoreEvent::OpenThread { thread_id: id, project_path: binding.project_path.clone() });
        }
    }

    /// A file reveal already selected the IDE workspace. Do not echo it to the shell.
    pub(crate) fn reveal_presented(&mut self, id: ThreadId, cx: &mut Context<Self>) {
        self.pending = None;
        self.selection = Selection::Thread(id.clone());
        self.show_listed(&id, cx);
    }

    /// A requested ID may come from MCP or saved state. Only subscribe, mark read and
    /// enable the composer once the host confirms it belongs to this project.
    fn show_listed(&mut self, id: &ThreadId, cx: &mut Context<Self>) {
        let listed = self.ws_ready && self.listed_threads().any(|thread| &thread.id == id);
        self.display_thread(listed.then(|| id.clone()), cx);
    }

    /// Leave the selection without unloading thread state or unsent messages.
    pub fn clear_selection(&mut self, cx: &mut Context<Self>) {
        self.pending = None;
        if !matches!(self.selection, Selection::Immediate) {
            self.selection = Selection::Original;
        }
        self.display_thread(None, cx);
    }

    fn display_thread(&mut self, id: Option<ThreadId>, cx: &mut Context<Self>) {
        if self.selected == id {
            return;
        }
        if let Some(id) = &id {
            self.start_when_empty = true;
            self.ensure_thread(id, cx);
            if self.ws_ready && !self.is_closed(id) {
                self.publish_active(id, loft_protocol::ThreadActivity::Open, cx);
            }
        }
        let left = std::mem::replace(&mut self.selected, id);
        self.follow_selection(left, cx);
        cx.notify();
    }

    /// Ask (once) which commands `harness` offers in `cwd`.
    pub fn ensure_commands(&mut self, harness: &str, cwd: &str, cx: &mut Context<Self>) {
        let key = (harness.to_owned(), cwd.to_owned());
        if self.commands.contains_key(&key) || self.client.is_none() {
            return;
        }
        self.commands.insert(key.clone(), None);
        let body = Request::ListCommands {
            harness: HarnessId(harness.to_owned()),
            cwd: cwd.to_owned(),
        };
        // Background discovery: don't flash an error toast if an agent isn't
        // installed or signed in yet.
        self.request_result(body, cx, move |s, result, cx| {
            if let Ok(Response::Commands { commands }) = result {
                s.commands.insert(key, Some(commands));
                cx.emit(StoreEvent::CommandsUpdated);
                cx.notify();
            }
        });
    }

    /// What the program showing the chat opens for it.
    pub fn host_actions(&self) -> HostActions {
        self.host_actions
    }

    /// The program showing the chat opens only `actions` for it: the chat
    /// offers no other.
    pub fn set_host_actions(&mut self, actions: HostActions, cx: &mut Context<Self>) {
        self.host_actions = actions;
        cx.notify();
    }

    /// The git repository of the chat's folder, as the program showing the chat reads it.
    pub fn git(&self) -> Option<&ProjectGit> {
        self.git.as_ref()
    }

    /// The program showing the chat read `git` of the repository of its folder;
    /// `None` where it reads none.
    pub fn set_git(&mut self, git: Option<ProjectGit>, cx: &mut Context<Self>) {
        if self.git != git {
            self.git = git;
            cx.notify();
        }
    }

    /// Ask the program showing the chat for the changes of the project `thread_id` works in.
    pub fn show_changes(&mut self, thread_id: ThreadId, cx: &mut Context<Self>) {
        cx.emit(StoreEvent::ShowChanges { thread_id });
    }

    /// Ask the program showing the chat for `page` of the project `thread_id` works in.
    pub fn show_page(&mut self, thread_id: ThreadId, page: ProjectPage, cx: &mut Context<Self>) {
        cx.emit(StoreEvent::ShowPage { thread_id, page });
    }

    /// The SSH host the agents run on, if not this computer.
    pub fn remote(&self) -> Option<&str> {
        self.place.machine()
    }

    /// The daemon runs on another computer: its files and apps aren't
    /// this one's (no Finder, no editor, no reading its paths directly).
    pub fn is_elsewhere(&self) -> bool {
        crate::host::IS_WEB || self.remote().is_some()
    }

    pub(crate) fn check_on_return(&self) {
        if let Some(check) = &self.return_check {
            let _ = check.try_send(());
        }
    }

    /// Ask for the current conversation again, keeping its view and draft.
    fn refresh_conversation(&mut self, client: &Client) {
        let Some(id) = &self.selected else {
            return;
        };
        if let Some(old) = self.subs.iter().find_map(|(&sub, watched)| (watched == id).then_some(sub)) {
            client.unsubscribe(old);
            self.subs.remove(&old);
            self.subs.insert(client.subscribe(Topic::Thread(id.clone())), id.clone());
        }
    }

    /// Try to connect now (after a failure), rather than at the next retry.
    pub fn retry_now(&mut self, cx: &mut Context<Self>) {
        if !matches!(self.conn, ConnState::Connected | ConnState::Connecting) {
            self.failures = 0;
            self.connect(cx);
        }
    }

    pub fn client(&self) -> Option<Client> {
        self.client.clone()
    }

    /// The folder a thread works in, if the thread is loaded.
    pub fn thread_cwd(&self, thread_id: &ThreadId, cx: &App) -> Option<String> {
        let state = self.threads.get(thread_id)?.read(cx);
        Some(state.model.as_ref()?.thread.cwd.clone())
    }

    /// The command that signs `harness`'s CLI in, as its probe said.
    pub fn login_command(&self, harness: &HarnessId) -> Option<&str> {
        self.harness_status
            .get(harness)?
            .auth
            .as_ref()?
            .login_command
            .as_deref()
    }

    /// Sign `harness`'s CLI in, in a terminal where thread `thread_id` works.
    pub fn sign_in(&mut self, thread_id: ThreadId, harness: &HarnessId, cx: &mut Context<Self>) {
        let Some(command) = self.login_command(harness) else {
            return;
        };
        cx.emit(StoreEvent::RunCommand {
            thread_id,
            title: format!("Sign in to {}", crate::workspace::harness_name(harness)),
            command: command.to_owned(),
        });
    }

    pub fn open_file(&mut self, thread_id: ThreadId, rel_path: String, cx: &mut Context<Self>) {
        cx.emit(StoreEvent::OpenFile {
            thread_id,
            rel_path,
        });
    }

    pub fn open_agent(&mut self, thread_id: ThreadId, item_id: ItemId, cx: &mut Context<Self>) {
        cx.emit(StoreEvent::OpenAgent { thread_id, item_id });
    }

    /// List in its Artifacts menu what `thread_id` made and what its agent left running.
    pub fn show_work(&mut self, thread_id: ThreadId, cx: &mut Context<Self>) {
        cx.emit(StoreEvent::ShowWork { thread_id });
    }

    /// Ask for the artifact titled `title` that `thread_id` published, in the browser.
    pub fn open_artifact(&mut self, thread_id: ThreadId, title: String, cx: &mut Context<Self>) {
        cx.emit(StoreEvent::OpenArtifact { thread_id, title });
    }

    pub fn open_turn_diff(
        &mut self,
        thread_id: ThreadId,
        turn_id: loft_protocol::TurnId,
        path: Option<String>,
        cx: &mut Context<Self>,
    ) {
        cx.emit(StoreEvent::OpenTurnDiff {
            thread_id,
            turn_id,
            path,
        });
    }

    pub fn selected_thread(&self) -> Option<Entity<ThreadState>> {
        self.selected
            .as_ref()
            .and_then(|id| self.threads.get(id).cloned())
    }

    /// Tell the user something went wrong (an error toast).
    pub(crate) fn fail(&mut self, message: impl Into<String>, cx: &mut Context<Self>) {
        cx.emit(StoreEvent::Notify {
            message: message.into(),
            error: true,
        });
    }

    /// Fire a request; errors are shown to the user as a toast.
    pub fn request(
        &mut self,
        body: Request,
        cx: &mut Context<Self>,
        then: impl FnOnce(&mut Self, Response, &mut Context<Self>) + 'static,
    ) {
        // Not connected: the "reconnecting" banner already says so.
        let Some(client) = self.client.clone() else {
            return;
        };
        let fut = client.request(body);
        cx.spawn(async move |this: WeakEntity<Self>, cx: &mut AsyncApp| {
            let result: Result<Response, ErrorBody> = fut.await;
            let _ = this.update(cx, |store, cx| match result {
                Ok(resp) => then(store, resp, cx),
                Err(err) => store.fail(err.message, cx),
            });
        })
        .detach();
    }

    /// Like [`Self::request`], but the callback also gets errors.
    pub(crate) fn request_result(
        &mut self,
        body: Request,
        cx: &mut Context<Self>,
        then: impl FnOnce(&mut Self, Result<Response, ErrorBody>, &mut Context<Self>) + 'static,
    ) {
        let fut: std::pin::Pin<Box<dyn Future<Output = Result<Response, ErrorBody>>>> =
            match self.client.clone() {
                Some(client) => Box::pin(client.request(body)),
                None => Box::pin(async {
                    Err(ErrorBody::new(
                        loft_protocol::ErrorCode::Internal,
                        "not connected to agentloftd",
                    ))
                }),
            };
        cx.spawn(async move |this: WeakEntity<Self>, cx: &mut AsyncApp| {
            let result = fut.await;
            let _ = this.update(cx, |store, cx| then(store, result, cx));
        })
        .detach();
    }

    /// An error toast in this store's windows.
    pub fn toast_error(&mut self, message: String, cx: &mut Context<Self>) {
        cx.emit(StoreEvent::Notify {
            message,
            error: true,
        });
    }

    /// Say `message` in this store's windows.
    pub(crate) fn tell(&mut self, message: impl Into<String>, cx: &mut Context<Self>) {
        self.notify_result(Ok(message.into()), cx);
    }

    fn notify_result(&mut self, result: Result<String, ErrorBody>, cx: &mut Context<Self>) {
        let (message, error) = match result {
            Ok(message) => (message, false),
            Err(err) => (err.message, true),
        };
        cx.emit(StoreEvent::Notify { message, error });
    }

    /// Remove a worktree whose work is in its base (and per the settings
    /// its branch); the thread stays and gets a new one with its next
    /// message.
    pub fn clean_up_worktree(&mut self, thread_id: ThreadId, cx: &mut Context<Self>) {
        let body = Request::CleanUpWorktree { thread_id };
        self.request_result(body, cx, |store, result, cx| {
            let result = result.map(|r| match r {
                Response::Thread { thread } => match thread.workspace {
                    loft_protocol::ThreadWorkspace::Released { tip: Some(_), .. } => {
                        "Worktree and branch removed".into()
                    }
                    _ => "Worktree removed".into(),
                },
                _ => "Worktree removed".into(),
            });
            store.notify_result(result, cx);
        });
    }

    /// Bring back the branch a worktree cleanup deleted.
    pub fn restore_branch(&mut self, thread_id: ThreadId, cx: &mut Context<Self>) {
        let body = Request::RestoreBranch { thread_id };
        self.request_result(body, cx, |store, result, cx| {
            store.notify_result(result.map(|_| "Branch restored".into()), cx);
        });
    }

    /// Fork into `harness` (ADR-0011) and open it with context already saved.
    /// `at_turn` forks from the end of that turn instead of the latest.
    pub fn fork_thread(
        &mut self,
        thread_id: ThreadId,
        harness: HarnessId,
        at_turn: Option<loft_protocol::TurnId>,
        cx: &mut Context<Self>,
    ) {
        if self.forking {
            return;
        }
        self.forking = true;
        cx.emit(StoreEvent::Progress {
            message: Some("Creating fork…".into()),
        });
        let body = Request::ForkThread {
            thread_id,
            harness: Some(harness),
            share_workspace: false,
            at_turn,
        };
        self.request_result(body, cx, |store, result, cx| {
            store.forking = false;
            cx.emit(StoreEvent::Progress { message: None });
            match result {
                Ok(Response::Forked { thread, .. }) => {
                    store.select_thread(thread.id.clone(), cx);
                    cx.emit(StoreEvent::FocusComposer {
                        thread_id: thread.id,
                    });
                }
                Ok(_) => {}
                Err(err) => store.notify_result(Err(err), cx),
            }
        });
    }

    /// Show the thread the side questions about `thread_id` are asked in, and ask it
    /// `question` when it holds one.
    pub fn ask_aside(&mut self, thread_id: ThreadId, question: Outgoing, cx: &mut Context<Self>) {
        let body = Request::OpenAside { thread_id: thread_id.clone() };
        self.request_result(body, cx, move |store, result, cx| match result {
            Ok(Response::Thread { thread }) => {
                store.select_thread(thread.id.clone(), cx);
                cx.emit(StoreEvent::FocusComposer { thread_id: thread.id.clone() });
                if !question.is_empty() {
                    store.send_aside(thread.id, question, cx);
                }
            }
            Ok(_) => {}
            Err(err) => {
                store.fail(err.message, cx);
                let typed = Outgoing { text: asides::typed(&question.text), ..question };
                store.give_back(thread_id, typed, cx);
            }
        });
    }

    /// Send `question` to `aside`, whose workspace may still be opening: it works where the
    /// thread it is about does.
    fn send_aside(&mut self, aside: ThreadId, question: Outgoing, cx: &mut Context<Self>) {
        let body = Request::Enqueue {
            thread_id: aside.clone(),
            text: question.text.clone(),
            attachments: question.attachments(),
        };
        self.request_result(body, cx, move |store, result, cx| {
            if let Err(err) = result {
                store.fail(err.message, cx);
                store.give_back(aside, question, cx);
            }
        });
    }

    pub fn rename_thread(&mut self, thread_id: ThreadId, title: String, cx: &mut Context<Self>) {
        let body = Request::RenameThread { thread_id, title };
        self.request_result(body, cx, |store, result, cx| {
            if let Err(err) = result {
                store.notify_result(Err(err), cx);
            }
        });
    }

    /// Restore the thread's files to before `turn_id`.
    /// Ask what a failed turn asked again, as a new turn.
    pub fn retry_turn(
        &mut self,
        thread_id: ThreadId,
        turn_id: loft_protocol::TurnId,
        cx: &mut Context<Self>,
    ) {
        self.request(Request::RetryTurn { thread_id, turn_id }, cx, |_, _, _| {});
    }

    pub fn revert_turn(
        &mut self,
        thread_id: ThreadId,
        turn_id: loft_protocol::TurnId,
        cx: &mut Context<Self>,
    ) {
        let body = Request::RevertTurn { thread_id, turn_id };
        self.request_result(body, cx, |store, result, cx| {
            let result = result.map(|r| match r {
                Response::Text { text } => text,
                _ => "Files restored".into(),
            });
            store.notify_result(result, cx);
        });
    }

    /// A thread is gone for good: close its pane and drop what we held for
    /// it, so nothing asks the daemon about it again.
    fn forget_thread(&mut self, thread_id: &ThreadId, cx: &mut Context<Self>) {
        if self.requested_thread() == Some(thread_id) {
            self.refresh_selection(cx);
        }
        if self.selected.as_ref() == Some(thread_id) {
            self.selected = None;
        }
        self.threads.remove(thread_id);
        self.unsent.remove(thread_id);
        self.closes.forget(thread_id);
        let subs: Vec<u64> = self
            .subs
            .iter()
            .filter(|(_, id)| *id == thread_id)
            .map(|(sub, _)| *sub)
            .collect();
        for sub in subs {
            self.subs.remove(&sub);
            if let Some(client) = &self.client {
                client.unsubscribe(sub);
            }
        }
        cx.notify();
    }

    // -- the queue (the daemon holds it; `ThreadModel::queue` mirrors it) ----

    /// Hold a message until the running turn completes (the daemon sends
    /// it then, whether or not this window is still open). If the daemon
    /// doesn't take it, it goes back to the composer.
    pub fn enqueue(&mut self, thread_id: ThreadId, message: Outgoing, cx: &mut Context<Self>) {
        let body = Request::Enqueue {
            thread_id: thread_id.clone(),
            text: message.text.clone(),
            attachments: message.attachments(),
        };
        self.hand_over(thread_id, message, body, cx, |_, _, _, _| false);
    }

    /// A message into the running turn. If it can't go in (the agent can't
    /// take one mid-turn, say), it waits in the queue instead, and nothing
    /// is lost.
    pub fn steer(&mut self, thread_id: ThreadId, message: Outgoing, cx: &mut Context<Self>) {
        let body = Request::Steer {
            thread_id: thread_id.clone(),
            text: message.text.clone(),
            attachments: message.attachments(),
        };
        self.hand_over(
            thread_id,
            message,
            body,
            cx,
            |store, thread_id, message, cx| {
                store.enqueue(thread_id, message, cx);
                true
            },
        );
    }

    /// Send `body`, which carries `message`. Refused: `otherwise` may deal
    /// with it (and say so); if it doesn't, the message goes back to the
    /// composer.
    fn hand_over(
        &mut self,
        thread_id: ThreadId,
        message: Outgoing,
        body: Request,
        cx: &mut Context<Self>,
        otherwise: fn(&mut Self, ThreadId, Outgoing, &mut Context<Self>) -> bool,
    ) {
        if !self.can_send(&thread_id, cx) {
            self.give_back(thread_id, message, cx);
            return;
        }
        let Some(client) = self.client.clone() else {
            self.give_back(thread_id, message, cx);
            return;
        };
        let fut = client.request(body);
        cx.spawn(async move |this: WeakEntity<Self>, cx: &mut AsyncApp| {
            let result = fut.await;
            let _ = this.update(cx, |store, cx| {
                if let Err(err) = result {
                    store.fail(err.message, cx);
                    if !otherwise(store, thread_id.clone(), message.clone(), cx) {
                        store.give_back(thread_id, message, cx);
                    }
                }
            });
        })
        .detach();
    }

    fn give_back(&mut self, thread_id: ThreadId, message: Outgoing, cx: &mut Context<Self>) {
        self.unsent
            .entry(thread_id.clone())
            .or_default()
            .push(message);
        cx.emit(StoreEvent::Unsent { thread_id });
    }

    /// A queued message as the daemon holds it.
    pub fn queued(
        &self,
        thread_id: &ThreadId,
        id: u64,
        cx: &gpui_kit::App,
    ) -> Option<loft_protocol::QueuedMessage> {
        let thread = self.threads.get(thread_id)?.read(cx);
        thread
            .model
            .as_ref()?
            .queue
            .iter()
            .find(|m| m.id == id)
            .cloned()
    }

    /// Take a queued message out of line.
    pub fn dequeue(&mut self, thread_id: &ThreadId, id: u64, cx: &mut Context<Self>) {
        let thread_id = thread_id.clone();
        self.request(Request::Dequeue { thread_id, id }, cx, |_, _, _| {});
    }

    /// Send a queued message now: into the running turn (the agent reads
    /// it at its next step; nothing stops), or as the next turn when none
    /// is running. The rest stay queued.
    pub fn send_queued_now(&mut self, thread_id: ThreadId, id: u64, cx: &mut Context<Self>) {
        self.request(Request::SendQueued { thread_id, id }, cx, |_, _, _| {});
    }

    /// Move queued message `id` to where message `to` is (moving down, it
    /// lands after it; up, before). The first in line goes next. By id, so
    /// a message sent meanwhile doesn't shift the wrong one.
    pub fn move_queued(&mut self, thread_id: &ThreadId, id: u64, to: u64, cx: &mut Context<Self>) {
        let thread_id = thread_id.clone();
        self.request(Request::MoveQueued { thread_id, id, to }, cx, |_, _, _| {});
    }

    /// For a thread its agent's usage limit stopped: carry on by itself
    /// when the limit resets, or don't.
    pub fn resume_at_reset(&mut self, thread_id: ThreadId, on: bool, cx: &mut Context<Self>) {
        self.request(Request::ResumeAtReset { thread_id, on }, cx, |_, _, _| {});
    }

    /// Say something in a thread as the user, from outside the composer
    /// (a button in a view the agent drew): sent now, or queued behind the
    /// turn that is running, as a typed message would be.
    pub fn say(&mut self, thread_id: ThreadId, text: String, cx: &mut Context<Self>) {
        let running = self.threads.get(&thread_id).is_some_and(|t| {
            t.read(cx)
                .model
                .as_ref()
                .is_some_and(|m| m.running_turn().is_some())
        });
        if running {
            self.enqueue(thread_id, Outgoing::new(text, Vec::new()), cx);
        } else {
            self.send_message(thread_id, text, Vec::new(), cx);
        }
    }

    /// A failed or pending choice also holds commands, queue and steering messages.
    fn can_send(&mut self, thread: &ThreadId, cx: &mut Context<Self>) -> bool {
        let switching = !matches!(self.selection, Selection::Immediate)
            && (self.requested_thread() != Some(thread) || self.selected.as_ref() != Some(thread));
        if switching || self.workspace_moving(thread) {
            self.fail("Wait for the thread's workspace to open before sending.", cx);
            return false;
        }
        if let Some(reason) = self.unmoved(thread) {
            let reason = format!("Could not change workspace ({reason}). Choose a workspace again or confirm the current one.");
            self.fail(reason, cx);
            return false;
        }
        true
    }

    /// The composer and chat commands must agree on which workspace receives a message.
    fn message_request(&self, thread_id: ThreadId, text: String, attachments: Vec<Attachment>) -> Request {
        match self.workspace_revision(&thread_id) {
            Some(workspace_revision) => Request::SendMessageAt { thread_id, text, attachments, workspace_revision },
            None => Request::SendMessage { thread_id, text, attachments },
        }
    }

    /// Send a composer message; if the daemon refuses it (or we're
    /// disconnected), put its text and images back into the composer so
    /// nothing typed is lost.
    pub fn send_outgoing(
        &mut self,
        thread_id: ThreadId,
        message: Outgoing,
        cx: &mut Context<Self>,
    ) {
        let body = self.message_request(thread_id.clone(), message.text.clone(), message.attachments());
        self.hand_over(thread_id, message, body, cx, |_, _, _, _| false);
    }

    pub fn send_message(
        &mut self,
        thread_id: ThreadId,
        text: String,
        attachments: Vec<Attachment>,
        cx: &mut Context<Self>,
    ) {
        if self.can_send(&thread_id, cx) {
            let body = self.message_request(thread_id, text, attachments);
            self.request(body, cx, |_, _, _| {});
        }
    }

    pub fn set_permission_mode(
        &mut self,
        thread_id: ThreadId,
        mode: Option<loft_protocol::PermissionMode>,
        cx: &mut Context<Self>,
    ) {
        self.remember_pick(&thread_id, Pick::PermissionMode(mode), cx);
        self.request(
            Request::SetPermissionMode { thread_id, mode },
            cx,
            |_, _, _| {},
        );
    }

    /// Switch a thread to another harness (before its first message, or
    /// between turns with cross-harness context handoff).
    pub fn set_thread_harness(
        &mut self,
        thread_id: ThreadId,
        harness: HarnessId,
        cx: &mut Context<Self>,
    ) {
        self.remember_pick(&thread_id, Pick::Agent(harness.clone()), cx);
        self.request(
            Request::SetThreadHarness {
                thread_id,
                harness,
                model: None,
                effort: None,
            },
            cx,
            |_, _, _| {},
        );
    }

    pub fn set_model(
        &mut self,
        thread_id: ThreadId,
        model: Option<String>,
        cx: &mut Context<Self>,
    ) {
        self.remember_pick(&thread_id, Pick::Model(model.clone()), cx);
        self.request(Request::SetModel { thread_id, model }, cx, |_, _, _| {});
    }

    pub(crate) fn reconnect_agent(&mut self, thread_id: ThreadId, cx: &mut Context<Self>) {
        self.request_result(Request::ReconnectAgent { thread_id }, cx, |store, result, cx| {
            store.notify_result(result.map(|_| "The agent will reconnect on your next message.".into()), cx);
        });
    }

    pub fn set_effort(
        &mut self,
        thread_id: ThreadId,
        effort: Option<String>,
        cx: &mut Context<Self>,
    ) {
        self.remember_pick(&thread_id, Pick::Effort(effort.clone()), cx);
        self.request(Request::SetEffort { thread_id, effort }, cx, |_, _, _| {});
    }

    /// Save a thread's unsent composer text (empty clears it).
    pub fn set_draft(&mut self, thread_id: ThreadId, text: String, cx: &mut Context<Self>) {
        self.request(Request::SetDraft { thread_id, text }, cx, |_, _, _| {});
    }

    /// Stop one running subagent.
    pub fn stop_subagent(&mut self, thread_id: ThreadId, item_id: ItemId, cx: &mut Context<Self>) {
        self.request(
            Request::StopSubagent { thread_id, item_id },
            cx,
            |_, _, _| {},
        );
    }

    /// Stop one thing the thread's agent left running in the background.
    pub fn stop_background_task(&mut self, thread_id: ThreadId, task_id: String, cx: &mut Context<Self>) {
        self.request(Request::StopBackgroundTask { thread_id, task_id }, cx, |_, _, _| {});
    }

    pub fn interrupt(&mut self, thread_id: ThreadId, cx: &mut Context<Self>) {
        let stopping = self.threads.get(&thread_id)
            .and_then(|state| state.read(cx).model.as_ref()?.running_turn())
            .map(|turn| turn.id.clone());
        self.request_result(Request::Interrupt { thread_id: thread_id.clone() }, cx, move |store, result, cx| {
            let Err(error) = result else { return };
            if error.code == loft_protocol::ErrorCode::Conflict && error.message == "no running turn"
                && let Some(stopping) = stopping
                && let Some(state) = store.threads.get(&thread_id).cloned()
            {
                // A delayed Stop response must never stop a subsequent turn.
                if state.update(cx, |state, cx| state.no_running_turn(stopping, cx)) {
                    if let Some(thread) = store.workspace.threads.iter_mut().find(|t| t.id == thread_id)
                        && thread.status == ThreadStatus::Running
                    {
                        thread.status = ThreadStatus::Idle;
                    }
                    // Pick up any final output missed by this subscription.
                    if store.selected.as_ref() == Some(&thread_id) && let Some(client) = store.client() {
                        store.refresh_conversation(&client);
                    }
                    cx.notify();
                }
                return;
            }
            store.fail(error.message, cx);
        });
    }

    pub fn respond(
        &mut self,
        thread_id: ThreadId,
        request_id: RequestId,
        decision: DecisionKind,
        cx: &mut Context<Self>,
    ) {
        self.respond_with(thread_id, request_id, decision, None, cx);
    }

    /// Answer a request, with answers to its questions or feedback on its
    /// plan.
    pub fn respond_with(
        &mut self,
        thread_id: ThreadId,
        request_id: RequestId,
        decision: DecisionKind,
        reply: Option<loft_protocol::RequestReply>,
        cx: &mut Context<Self>,
    ) {
        self.request(
            Request::RespondRequest {
                thread_id,
                request_id,
                decision,
                reply,
            },
            cx,
            |_, _, _| {},
        );
    }
}

/// A window activation checks the same stream as the conversation. A silent
/// SSH connection can look open to both ends until something is sent.
async fn check_returns(this: WeakEntity<AppStore>, mut cx: AsyncApp, mut checks: mpsc::Receiver<()>) {
    while checks.recv().await.is_some() {
        let Ok(Some(client)) = this.update(&mut cx, |store, _| store.client()) else {
            return;
        };
        let timeout = cx.background_executor().timer(Duration::from_secs(5));
        if !answered(client.request(Request::Ping), timeout).await {
            tracing::warn!("Remote chat host stopped answering, reconnecting");
            return;
        }
        let _ = this.update(&mut cx, |store, _| store.refresh_conversation(&client));
    }
}

async fn answered(
    pong: impl Future<Output = Result<Response, ErrorBody>>,
    timeout: impl Future<Output = ()>,
) -> bool {
    tokio::select! {
        biased;
        result = pong => matches!(result, Ok(Response::Pong)),
        _ = timeout => false,
    }
}

/// A pending check belongs to this stream and ends with it, so a late timeout
/// cannot disconnect a replacement connection.
async fn pump(
    this: WeakEntity<AppStore>,
    mut rx: UnboundedReceiver<ClientEvent>,
    checks: mpsc::Receiver<()>,
    cx: &mut AsyncApp,
) {
    let mut returns = std::pin::pin!(check_returns(this.clone(), cx.clone(), checks));
    loop {
        let event = tokio::select! {
            event = rx.recv() => event.unwrap_or(ClientEvent::Disconnected),
            _ = &mut returns => ClientEvent::Disconnected,
        };
        let disconnected = matches!(event, ClientEvent::Disconnected);
        if this
            .update(cx, |store, cx| store.on_client_event(event, cx))
            .is_err()
        {
            return;
        }
        if disconnected {
            return;
        }
    }
}

#[cfg(test)]
mod return_tests {
    use std::future::{pending, ready};
    use super::{Response, answered};

    #[tokio::test]
    async fn a_silent_remote_chat_times_out_even_without_eof() {
        assert!(!answered(pending(), ready(())).await);
    }

    #[tokio::test]
    async fn an_answer_already_received_wins_over_the_elapsed_timer() {
        assert!(answered(ready(Ok(Response::Pong)), ready(())).await);
    }
}
