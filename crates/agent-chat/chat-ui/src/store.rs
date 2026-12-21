// Taken from Agentloft (https://github.com/agentloft/agentloft, Apache-2.0) at 3a35dcf: crates/loft-ui/src/store.rs, and changed: one thread from agent-chat-host (one named, a new one, or the latest of a folder), the threads of the window's folder only, new threads bound to a project's workspace when the program showing the chat says so (`project_threads.rs`), without panes, sidebar, terminals, browser, devices, cards and views, and with code-code's artifacts opened in the browser (`StoreEvent::OpenArtifact`).
//! UI-side state: the daemon connection, the mirrored workspace, and one
//! [`ThreadState`] entity per open thread (ADR-0010: client I/O on tokio,
//! state applied on the GPUI main thread).

use agent_chat_connect::Where;
use gpui_kit::component::message_scroller::MessageScrollerState;
use gpui_kit::component::text::TextViewState;
use gpui_kit::{App, AppContext as _, AsyncApp, Context, Entity, Task, WeakEntity, Window};
use loft_client::model::{ThreadModel, WorkspaceModel};
use loft_client::{Client, ClientEvent};
use loft_protocol::{
    Attachment, DecisionKind, Delta, ErrorBody, Event, HarnessId, ItemBody, ItemId,
    ItemStatus, ProjectId, Request, RequestId, RequestStatus, Response, RuntimeRequest, Snapshot, ThreadId, ThreadStatus, Topic,
};
use std::collections::{HashMap, HashSet};
use std::rc::Rc;
use std::time::Duration;
use tokio::sync::mpsc::{self, UnboundedReceiver};

use crate::agent_choice::Pick;
use crate::project_threads::{ChatScope, CreationState, Making, NewThreadRequest};

mod turns;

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

    fn attachments(&self) -> Vec<Attachment> {
        self.images.iter().map(|i| i.to_attachment()).collect()
    }
}

/// Something the user said (as opposed to the agent's work).
fn is_said(item: &loft_protocol::Item) -> bool {
    matches!(item.body, ItemBody::UserMessage { .. })
}

/// What of a turn's `work` stays in view while it is folded under "Worked
/// for …": what the user said along the way (a steer is part of the
/// conversation, not of the agent's work), agents still at work, and views
/// the agent drew (they are part of its answer, not a step towards it).
fn shown_when_folded(
    items: &[loft_protocol::Item],
    work: &[usize],
    still_running: impl Fn(usize) -> bool,
) -> Vec<usize> {
    work.iter()
        .copied()
        .filter(|&i| is_said(&items[i]) || crate::view::is_view(&items[i]) || still_running(i))
        .collect()
}

/// Whether item `ix` is something the user said into a turn already under
/// way (a steer), not the message that started it.
pub fn is_steer(items: &[loft_protocol::Item], ix: usize) -> bool {
    let Some(item) = items.get(ix).filter(|item| is_said(item)) else {
        return false;
    };
    let Some(turn) = &item.turn_id else {
        return false;
    };
    items[..ix]
        .iter()
        .rev()
        .take_while(|earlier| earlier.turn_id.as_ref() == Some(turn))
        .any(|earlier| earlier.parent_id.is_none() && !is_said(earlier))
}

#[cfg(test)]
mod steer_tests {
    use super::*;
    use loft_protocol::{Item, ItemStatus, TurnId};

    fn item(turn: &TurnId, body: ItemBody) -> Item {
        Item {
            id: ItemId::new(),
            thread_id: ThreadId::new(),
            turn_id: Some(turn.clone()),
            ordinal: 0,
            status: ItemStatus::Completed,
            body,
            updated_at_ms: 0,
            parent_id: None,
            started_at_ms: None,
        }
    }

    fn said(turn: &TurnId, text: &str) -> Item {
        item(
            turn,
            ItemBody::UserMessage {
                text: text.into(),
                attachments: Vec::new(),
            },
        )
    }

    fn note(turn: &TurnId, text: &str) -> Item {
        item(turn, ItemBody::AssistantMessage { text: text.into() })
    }

    #[test]
    fn a_steer_stays_in_view_when_the_work_is_folded() {
        let (first, second) = (TurnId::new(), TurnId::new());
        let items = vec![
            said(&first, "do some work"),
            note(&first, "looking"),
            said(&first, "stop"),
            note(&first, "one more thing"),
            note(&first, "Stopped."),
            said(&second, "thanks"),
        ];
        // The prompt opens its turn; what is said into it later steers it.
        assert!(!is_steer(&items, 0));
        assert!(is_steer(&items, 2));
        assert!(!is_steer(&items, 1), "not something the user said");
        assert!(!is_steer(&items, 5), "the next turn's own prompt");
        assert!(!is_steer(&items, 99));

        // Folded, the steer shows and the agent's steps don't.
        let work = [1, 2, 3];
        assert_eq!(shown_when_folded(&items, &work, |_| false), [2]);
        // An agent still running stays too, in order.
        assert_eq!(shown_when_folded(&items, &work, |i| i == 3), [2, 3]);
        assert!(shown_when_folded(&items, &[1, 3], |_| false).is_empty());
    }

    #[test]
    fn two_messages_sent_together_are_both_the_prompt() {
        let turn = TurnId::new();
        let items = vec![
            said(&turn, "first"),
            said(&turn, "and this"),
            note(&turn, "ok"),
        ];
        assert!(!is_steer(&items, 0) && !is_steer(&items, 1));
    }

    fn thought(turn: &TurnId, text: &str, status: ItemStatus) -> Item {
        let mut it = item(turn, ItemBody::Reasoning { text: text.into() });
        it.status = status;
        it
    }

    fn tool(turn: &TurnId, kind: loft_protocol::ToolKind, status: ItemStatus) -> Item {
        let mut it = item(
            turn,
            ItemBody::ToolCall {
                tool: "Shell".into(),
                tool_kind: kind,
                title: "Shell".into(),
                input: serde_json::Value::Null,
                output: None,
                is_error: false,
            },
        );
        it.status = status;
        it
    }

    #[test]
    fn rolling_window_pairs_steps_and_folds_older_work() {
        use loft_protocol::ToolKind;
        let turn = TurnId::new();
        // 6 paired steps: 5 completed (thought + tool) + 1 active thought.
        let mut items = Vec::new();
        for i in 0..5 {
            items.push(thought(&turn, &format!("Step {i}"), ItemStatus::Completed));
            items.push(tool(&turn, ToolKind::FileRead, ItemStatus::Completed));
        }
        items.push(thought(&turn, "Step 5", ItemStatus::InProgress));
        let work: Vec<usize> = (0..items.len()).collect();

        let units = build_work_units(&items, &work);
        assert_eq!(units.len(), 6);
        let stats = work_stats(&items, &work, &units);
        assert_eq!(stats.steps, 6);
        assert_eq!(stats.reads, 5);
        assert_eq!(stats.label().as_deref(), Some("6 steps · 5 reads"));

        let mut rows = Vec::new();
        let mut expanded = HashMap::new();
        push_work_rows(
            &mut rows,
            &items,
            &turn,
            units,
            true,
            false,
            &expanded,
            |_| false,
        );
        // 3 earlier steps folded into 1 WorkRollup + 3 recent WorkSteps.
        assert_eq!(rows.len(), 4);
        let rollup_key = match &rows[0] {
            Row::WorkRollup {
                key,
                steps,
                tools,
                expanded: exp,
            } => {
                assert_eq!(*steps, 3);
                assert_eq!(tools.len(), 3);
                assert!(!exp);
                key.clone()
            }
            other => panic!("expected WorkRollup, got {other:?}"),
        };
        assert!(matches!(
            rows[1],
            Row::WorkStep {
                reasoning: Some(6),
                active: false,
                first: true,
                last: false,
                ..
            }
        ));
        assert!(matches!(
            rows[2],
            Row::WorkStep {
                reasoning: Some(8),
                active: false,
                first: false,
                last: false,
                ..
            }
        ));
        assert!(matches!(
            rows[3],
            Row::WorkStep {
                reasoning: Some(10),
                active: true,
                first: false,
                last: true,
                ..
            }
        ));

        // Expanding the rollup puts all 6 steps on one continuous rail.
        expanded.insert(rollup_key, true);
        let mut open_rows = Vec::new();
        let units = build_work_units(&items, &work);
        push_work_rows(
            &mut open_rows,
            &items,
            &turn,
            units,
            true,
            false,
            &expanded,
            |_| false,
        );
        assert_eq!(open_rows.len(), 7);
        assert!(matches!(
            open_rows[0],
            Row::WorkRollup { expanded: true, .. }
        ));
        assert!(matches!(
            open_rows[1],
            Row::WorkStep {
                first: true,
                last: false,
                ..
            }
        ));
        assert!(matches!(
            open_rows[4],
            Row::WorkStep {
                first: false,
                last: false,
                ..
            }
        ));
        assert!(matches!(
            open_rows[6],
            Row::WorkStep {
                active: true,
                first: false,
                last: true,
                ..
            }
        ));
    }

    #[test]
    fn rolling_window_never_hides_steers_or_open_approvals() {
        use loft_protocol::ToolKind;
        let turn = TurnId::new();
        // [S0, S1, Steer, S2(approval), S3, S4, S5(live)]
        let items = vec![
            thought(&turn, "s0", ItemStatus::Completed),
            tool(&turn, ToolKind::Command, ItemStatus::Completed),
            thought(&turn, "s1", ItemStatus::Completed),
            said(&turn, "check this too"),
            thought(&turn, "s2", ItemStatus::Completed),
            tool(&turn, ToolKind::Command, ItemStatus::Completed), // index 5: open approval
            thought(&turn, "s3", ItemStatus::Completed),
            thought(&turn, "s4", ItemStatus::Completed),
            thought(&turn, "s5", ItemStatus::InProgress),
        ];
        let work: Vec<usize> = (0..items.len()).collect();
        let units = build_work_units(&items, &work);
        let mut rows = Vec::new();
        push_work_rows(
            &mut rows,
            &items,
            &turn,
            units,
            true,
            false,
            &HashMap::new(),
            |i| i == 5,
        );
        // S0+S1 roll up, Steer stays in place, S2 stays visible (open approval), then S3..S5.
        assert!(matches!(rows[0], Row::WorkRollup { steps: 2, .. }));
        assert!(matches!(rows[1], Row::Item(3)));
        assert!(matches!(
            rows[2],
            Row::WorkStep {
                reasoning: Some(4),
                first: true,
                last: false,
                ..
            }
        ));
        assert_eq!(rows.len(), 6);
    }

    #[test]
    fn finished_turn_does_not_add_rollup_when_opened() {
        let turn = TurnId::new();
        let items: Vec<Item> = (0..6)
            .map(|i| thought(&turn, &format!("s{i}"), ItemStatus::Completed))
            .collect();
        let work: Vec<usize> = (0..items.len()).collect();
        let units = build_work_units(&items, &work);
        let mut rows = Vec::new();
        push_work_rows(
            &mut rows,
            &items,
            &turn,
            units,
            false,
            false,
            &HashMap::new(),
            |_| false,
        );
        assert_eq!(rows.len(), 6);
        assert!(
            rows.iter()
                .all(|r| matches!(r, Row::WorkStep { active: false, .. }))
        );
    }
}

/// App-wide UI events (e.g. a timeline row asking the panel to open a file).
#[derive(Debug, Clone)]
pub enum StoreEvent {
    /// A chat write succeeded after a possible storage failure.
    ChatSaved,
    ActiveThreadClosed,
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
    Creating(String),
    Thread(ThreadId),
}

pub struct AppStore {
    runtime: crate::host::Runtime,
    /// Where `agent-chat-host` runs, and so where every thread works.
    place: Where,
    /// The thread to show once connected: one started before, or a new
    /// one made then. Taken on the first connection.
    open: Option<Open>,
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
    pub defaults: Option<(String, HarnessId)>,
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
    /// The user's gesture for a new thread waiting for the program to say how threads
    /// of its project are made ([`CreationState::Loading`]).
    pub(crate) pending: Option<NewThreadRequest>,
    /// The threads whose last choice of where they work failed, with why: their
    /// messages are held back until a choice succeeds (`project_threads.rs`).
    pub(crate) unmoved: HashMap<ThreadId, String>,
    /// What switches the branch of the folders the threads work in, when the program
    /// showing the chat does (`project_threads.rs`).
    pub(crate) thread_branches: Option<Rc<dyn crate::project_threads::ThreadBranches>>,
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
    /// The pages of the project a thread works in ([`StoreEvent::ShowPage`]), and its
    /// changes even while it has none. The phone opens these pages from the
    /// bottom toolbar and includes search in Explorer.
    pub pages: bool,
}

impl Default for HostActions {
    fn default() -> Self {
        Self { open_agent: true, open_artifact: true, pages: false }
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

/// The thread a window shows.
#[derive(Debug, Clone)]
pub enum Open {
    /// One started before, by its id.
    Thread(ThreadId),
    /// A new one with `harness`, in `dir` on the host's computer.
    New { dir: String, harness: HarnessId },
    /// The one in `dir` on the host's computer that changed last; a new one
    /// with `harness` when there is none.
    Latest { dir: String, harness: HarnessId },
    /// None yet: the window starts on its list of threads. `dir` and
    /// `harness` are what a new thread made from there starts with.
    List { dir: String, harness: HarnessId },
}

type StartedThread = (ThreadId, Option<loft_protocol::DefaultModel>);

impl AppStore {
    /// A store for the thread `open` on the host at `place`, of the chat `scope`,
    /// connecting now.
    pub fn new(
        runtime: crate::host::Runtime,
        place: Where,
        open: Open,
        scope: ChatScope,
        cx: &mut Context<Self>,
    ) -> Self {
        let defaults = match &open {
            Open::New { dir, harness }
            | Open::Latest { dir, harness }
            | Open::List { dir, harness } => Some((dir.clone(), harness.clone())),
            Open::Thread(_) => None,
        };
        let mut this = Self {
            runtime,
            place,
            start_when_empty: matches!(open, Open::List { .. }),
            open: Some(open),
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
        if let Some(open) = self.open.take() {
            self.open_thread(open, cx);
        }
        self.find_folder(cx);
        cx.notify();
    }

    /// Ask the host for the project of the window's folder, whose threads
    /// the list shows, unless it said already or the window has no folder.
    fn find_folder(&mut self, cx: &mut Context<Self>) {
        let (Some(client), Some((dir, _)), None) =
            (self.client.clone(), self.defaults.clone(), &self.folder)
        else {
            return;
        };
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
    /// in another folder; any, for a window with no folder.
    pub fn lists(&self, thread: &loft_protocol::Thread) -> bool {
        let elsewhere = self.other_folders.as_ref().is_some_and(|folders| folders.has(&thread.id));
        let same_folder = self.defaults.is_none() || self.folder.as_ref() == Some(&thread.project_id);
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
        if !self.ws_ready || (self.defaults.is_some() && self.folder.is_none()) {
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

    /// Whether the window keeps to one folder, whose threads alone it lists.
    pub fn has_folder(&self) -> bool {
        self.defaults.is_some()
    }

    /// Show `open`'s thread, making it first if it is a new one.
    pub fn open_thread(&mut self, open: Open, cx: &mut Context<Self>) {
        let Some(client) = self.client.clone() else {
            return;
        };
        let starting = match open {
            Open::Thread(id) => {
                self.select_thread(id, cx);
                return;
            }
            Open::New { dir, harness } => {
                let harness = self.agent_for_new_thread(harness);
                self.request_creation(dir, harness, cx);
                return;
            }
            Open::Latest { dir, harness } => {
                self.runtime.spawn(async move {
                    agent_chat_connect::latest_thread(&client, dir, harness).await
                })
            }
            // Nothing to open: the window shows its list.
            Open::List { .. } => return,
        };
        cx.spawn(async move |this: WeakEntity<Self>, cx: &mut AsyncApp| {
            let started = starting.await.map_err(anyhow::Error::from).flatten();
            let _ = this.update(cx, |store, cx| match started {
                Ok(id) => store.select_thread(id, cx),
                Err(err) => store.fail(format!("Couldn't start the thread: {err:#}"), cx),
            });
        })
        .detach();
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
        let blocking = self.request_subs.iter().flat_map(|subs| subs.values()).flat_map(|(_, requests)| requests);
        let questions = self.workspace.threads.iter()
            .filter(|t| t.status != ThreadStatus::Archived)
            .filter_map(|t| t.async_question.as_deref().filter(|q| q.thread_id == t.id && q.kind == loft_protocol::RequestKind::Question));
        blocking.chain(questions)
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
                    let activity_changed = match &event.event {
                        Event::ThreadUpdated { thread } => self.workspace.threads.iter().find(|t| t.id == thread.id)
                            .and_then(|t| t.active_at_ms) != thread.active_at_ms,
                        _ => false,
                    };
                    let moved = match &event.event {
                        Event::ThreadUpdated { thread } | Event::ThreadCreated { thread } if self.requested_thread() == Some(&thread.id) => {
                            self.workspace.threads.iter().find(|old| old.id == thread.id)
                                .is_none_or(|old| old.workspace_revision != thread.workspace_revision || old.workspace != thread.workspace)
                        }
                        _ => false,
                    };
                    let had_session = match &event.event {
                        Event::ThreadUpdated { thread } => self
                            .workspace
                            .threads
                            .iter()
                            .find(|t| t.id == thread.id)
                            .is_some_and(|t| t.native_session_id.is_some()),
                        _ => true,
                    };
                    let before = match &event.event {
                        Event::ThreadUpdated { thread } => self
                            .workspace
                            .threads
                            .iter()
                            .find(|t| t.id == thread.id)
                            .map(|t| t.status),
                        _ => None,
                    };
                    let commands_changed = match &event.event {
                        Event::ThreadUpdated { thread } => self
                            .workspace
                            .threads
                            .iter()
                            .find(|t| t.id == thread.id)
                            .is_some_and(|t| {
                                t.command_info != thread.command_info
                                    || t.slash_commands != thread.slash_commands
                                    || t.harness != thread.harness
                            }),
                        _ => false,
                    };
                    if self.workspace.apply_event(&event) {
                        self.sync_request_subs();
                        if moved {
                            self.refresh_selection(cx);
                        }
                        if let Event::ThreadUpdated { thread } = &event.event {
                            self.refresh_parent(&thread.id, cx);
                            if activity_changed && thread.active_at_ms == Some(0) && self.selected.as_ref() == Some(&thread.id) {
                                self.follow_close(cx);
                            }
                            if thread.active_at_ms != Some(0) {
                                self.follow_status(thread, before);
                            }
                            if activity_changed || (thread.active_at_ms.is_none() && before != Some(thread.status)) {
                                self.follow_host_threads(cx);
                            }
                            // A first session may have told the daemon which
                            // models this agent offers (ACP).
                            let session_started =
                                !had_session && thread.native_session_id.is_some();
                            let turn_ended = before == Some(loft_protocol::ThreadStatus::Running)
                                && thread.status != loft_protocol::ThreadStatus::Running;
                            if (session_started || turn_ended)
                                && self.models.get(&thread.harness).is_none_or(Vec::is_empty)
                            {
                                self.fetch_models(thread.harness.clone(), cx);
                            }
                            if commands_changed {
                                cx.emit(StoreEvent::CommandsUpdated);
                            }
                        }
                        // Deleted (here or from another window or agent).
                        if let Event::ThreadDeleted { thread_id } = &event.event {
                            self.forget_thread(thread_id, cx);
                        }
                        cx.notify();
                    }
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
    /// Threads `parent`'s agent started that are still running.
    fn live_spawned(&self, parent: &ThreadId) -> std::collections::HashSet<ThreadId> {
        self.workspace
            .threads
            .iter()
            .filter(|t| {
                t.parent.as_ref().is_some_and(|p| {
                    &p.thread_id == parent && p.kind == loft_protocol::ForkKind::Spawned
                }) && (matches!(
                    t.status,
                    loft_protocol::ThreadStatus::Running
                        | loft_protocol::ThreadStatus::WaitingApproval
                ) || t.is_waiting())
            })
            .map(|t| t.id.clone())
            .collect()
    }

    /// A spawned thread changed: its parent's cards follow.
    fn refresh_parent(&mut self, child: &ThreadId, cx: &mut Context<Self>) {
        let Some(parent) = self
            .workspace
            .threads
            .iter()
            .find(|t| &t.id == child)
            .and_then(|t| t.parent.clone())
            .filter(|p| p.kind == loft_protocol::ForkKind::Spawned)
        else {
            return;
        };
        if let Some(entity) = self.threads.get(&parent.thread_id).cloned() {
            let live = self.live_spawned(&parent.thread_id);
            entity.update(cx, |t, cx| t.set_live_spawned(live, cx));
        }
    }

    pub fn ensure_thread(&mut self, id: &ThreadId, cx: &mut Context<Self>) -> Entity<ThreadState> {
        if let Some(entity) = self.threads.get(id) {
            return entity.clone();
        }
        let store = cx.entity().downgrade();
        let elsewhere = self.is_elsewhere();
        if let Some(host) = self.place.route() {
            crate::host::note_remote(host, [id.clone()]);
        }
        let entity = cx.new(|cx| {
            let mut thread = ThreadState::new(id.clone(), store, cx);
            thread.elsewhere = elsewhere;
            thread
        });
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
    pub(crate) fn follow_close(&mut self, cx: &mut Context<Self>) {
        self.clear_selection(cx);
        // A project panel can draw another frame while the IDE is hiding it.
        if !matches!(self.selection, Selection::Immediate) {
            self.start_when_empty = false;
        }
        cx.emit(StoreEvent::ActiveThreadClosed);
    }

    /// The daemon's thread list is in: let go of threads it no longer has
    /// (one deleted since this window last showed it, say), then watch the
    /// open ones.
    fn on_workspace_snapshot(&mut self, cx: &mut Context<Self>) {
        let gone: Vec<ThreadId> = self
            .threads
            .keys()
            .chain(self.selected.iter())
            .filter(|id| !self.workspace.threads.iter().any(|t| &t.id == *id))
            .cloned()
            .collect();
        for id in gone {
            self.forget_thread(&id, cx);
        }
        self.ws_ready = true;
        if let Some(request) = self.pending.take() {
            self.make_thread(request, cx);
        }
        self.follow_host_threads(cx);
        if let Some(id) = self.selected.as_ref()
            && self.workspace.threads.iter().any(|t| &t.id == id && t.active_at_ms == Some(0))
        {
            self.follow_close(cx);
        }
        self.keep_selection_listed(cx);
        let Some(client) = &self.client else {
            return;
        };
        for id in self.threads.keys() {
            if !self.subs.values().any(|watched| watched == id) {
                let sub = client.subscribe(Topic::Thread(id.clone()));
                self.subs.insert(sub, id.clone());
            }
        }
    }

    /// Allow an empty project chat to start a thread again when its panel reopens.
    pub fn panel_shown(&mut self) {
        self.start_when_empty = true;
    }

    pub(crate) fn needs_thread(&self) -> bool {
        self.start_when_empty && self.conn == ConnState::Connected && self.selected.is_none()
            && matches!(self.selection, Selection::Immediate | Selection::Original)
            && self.defaults.is_some()
    }

    /// Start a new thread with the folder and agent the window began with,
    /// and show it once the host has made it (nothing shows till then).
    pub fn new_thread(&mut self, cx: &mut Context<Self>) {
        let Some((dir, harness)) = self.defaults.clone() else {
            return;
        };
        self.clear_selection(cx);
        let harness = self.agent_for_new_thread(harness);
        self.request_creation(dir, harness, cx);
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
        let starting = self.runtime.spawn(async move { making.start(&client, request).await });
        cx.spawn(async move |this: WeakEntity<Self>, cx: &mut AsyncApp| {
            let started = starting.await.map_err(anyhow::Error::from).flatten();
            let _ = this.update(cx, |store, cx| match started {
                Ok(id) => {
                    store.apply_choice(&id, &agent, None, cx);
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
            let default = match client.request(Request::GetSettings).await {
                Ok(Response::Json { value }) => value.get(loft_protocol::DEFAULT_MODEL_SETTING)
                    .and_then(|value| serde_json::from_value::<loft_protocol::DefaultModel>(value.clone()).ok()),
                _ => None,
            };
            if let Some(choice) = &default {
                request.harness = choice.agent.clone();
            }
            let id = making.start(&client, request).await?;
            Ok((id, default))
        }))
    }

    /// Have the embedding IDE coordinate both panes. Other clients select immediately.
    pub fn coordinate_selection(&mut self) {
        self.selection = Selection::Original;
    }

    /// Keep the gesture identity through plugin configuration and a host reconnect.
    fn request_creation(&mut self, dir: String, harness: HarnessId, cx: &mut Context<Self>) {
        self.start_when_empty = false;
        let request = NewThreadRequest::new(dir, harness);
        if !matches!(self.selection, Selection::Immediate) {
            self.selection = Selection::Creating(request.request_id.clone());
        }
        self.make_thread(request, cx);
    }

    pub(crate) fn wants_creation(&self, request: &str) -> bool {
        match &self.selection {
            Selection::Immediate => true,
            Selection::Creating(id) => id == request,
            Selection::Original | Selection::Resume(_) | Selection::Thread(_) => false,
        }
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
        if matches!(self.selection, Selection::Creating(_)) {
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
        if matches!(self.selection, Selection::Immediate) {
            self.display_thread(Some(id), cx);
        } else {
            self.selection = Selection::Thread(id);
            self.refresh_selection(cx);
        }
    }

    /// A file reveal already selected the IDE workspace. Do not echo it to the shell.
    pub(crate) fn reveal_presented(&mut self, id: ThreadId, cx: &mut Context<Self>) {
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
            if self.ws_ready {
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

/// Compact counts for a turn's work header ("12 steps · 28 reads · 14 cmds").
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct WorkStats {
    pub steps: usize,
    pub reads: usize,
    pub edits: usize,
    pub commands: usize,
    pub searches: usize,
    pub fetches: usize,
    pub mcp: usize,
    pub agents: usize,
    pub other: usize,
}

impl WorkStats {
    /// Compact label for the right side of a turn's work header.
    pub fn label(&self) -> Option<String> {
        if self.steps == 0 {
            return None;
        }
        let mut parts = Vec::new();
        parts.push(format!(
            "{} {}",
            self.steps,
            if self.steps == 1 { "step" } else { "steps" }
        ));
        let kinds = [
            (self.edits, "edit", "edits"),
            (self.reads, "read", "reads"),
            (self.commands, "cmd", "cmds"),
            (self.searches, "search", "searches"),
            (self.agents, "agent", "agents"),
            (self.fetches, "page", "pages"),
            (self.mcp, "MCP", "MCP"),
            (self.other, "tool", "tools"),
        ];
        for (n, one, many) in kinds.into_iter().filter(|(n, _, _)| *n > 0).take(3) {
            parts.push(format!("{n} {}", if n == 1 { one } else { many }));
        }
        Some(parts.join(" · "))
    }
}

/// A display row in the timeline. Consecutive tool calls fold into one
/// group row; each finished turn gets a footer row.
#[derive(Debug, Clone, PartialEq)]
pub enum Row {
    Item(usize),
    /// A run of top-level tool calls (item indices).
    ToolGroup {
        members: Vec<usize>,
    },
    /// A turn's work (thinking, tools, interim notes) under one header:
    /// "Working for 12s" while it runs, "Worked for 1m 58s ›" after.
    Work {
        turn_ix: usize,
        open: bool,
        stats: WorkStats,
    },
    /// Older completed steps folded into one expandable bar during a running turn.
    WorkRollup {
        key: ItemId,
        steps: usize,
        tools: Vec<usize>,
        expanded: bool,
    },
    /// One step of a turn's work on the timeline rail: an optional thought
    /// paired with the tool calls it immediately led to.
    WorkStep {
        reasoning: Option<usize>,
        tools: Vec<usize>,
        active: bool,
        first: bool,
        last: bool,
    },
    /// The agent is between steps (or hasn't answered yet).
    Pending,
    /// No turn running, but background work the agent started is.
    Waiting,
    /// A report asked for with `/context` or `/usage` (index into `cards`).
    Card(usize),
    TurnFooter {
        turn_ix: usize,
    },
    /// The agent's usage limit stopped the thread: when it resets, and
    /// whether the thread carries on then.
    Limit,
    /// The worktree's work is all in its base (offer to clean it up), or
    /// it was cleaned up (the next message makes a new one).
    Worktree,
    /// A message of yours waiting for the turn to end (its id in the
    /// thread's queue): the last rows, in the order they'll go.
    Queued(u64),
}

impl Row {
    /// Whether `other` is this row, what it shows maybe changed since: the
    /// same item, run of tools, turn header, step or footer. A step whose
    /// tools grew, a header whose counts went up, a step no longer active
    /// once the agent is thinking again: each is still the row the reader
    /// may be in.
    fn is_same_as(&self, other: &Row) -> bool {
        match (self, other) {
            (Row::ToolGroup { members: a }, Row::ToolGroup { members: b }) => a.first() == b.first(),
            (Row::Work { turn_ix: a, .. }, Row::Work { turn_ix: b, .. }) => a == b,
            (Row::WorkRollup { key: a, .. }, Row::WorkRollup { key: b, .. }) => a == b,
            (
                Row::WorkStep { reasoning: a, tools: a_tools, .. },
                Row::WorkStep { reasoning: b, tools: b_tools, .. },
            ) => a == b && a_tools.first() == b_tools.first(),
            _ => self == other,
        }
    }
}

/// How the rows changed from one rebuild to the next, as the virtual list
/// takes it: rows put in place of others, and rows kept but changed.
#[derive(Debug, Default, PartialEq)]
struct RowChanges {
    /// The old rows that went, and how many new rows took their place.
    spliced: Option<(std::ops::Range<usize>, usize)>,
    /// The rows kept whose content changed, at their new index: measured
    /// again where they are, so a reader inside one stays where they read.
    changed: Vec<usize>,
}

/// What changed from the rows `old` to the rows `new`: the rows both start
/// and end with stay, measured again where they changed, and the rows
/// between them are replaced.
fn row_changes(old: &[Row], new: &[Row]) -> RowChanges {
    let same = |(a, b): &(&Row, &Row)| a.is_same_as(b);
    let prefix = old.iter().zip(new).take_while(same).count();
    let room = old.len().min(new.len()) - prefix;
    let suffix = old.iter().rev().zip(new.iter().rev()).take(room).take_while(same).count();
    let replaced = prefix..old.len() - suffix;
    let added = new.len() - suffix - prefix;
    let spliced = (!replaced.is_empty() || added > 0).then_some((replaced, added));
    let kept = (0..prefix).chain(new.len() - suffix..new.len());
    let shift = new.len() as isize - old.len() as isize;
    let changed = kept
        .filter(|&ix| {
            let old_ix = if ix < prefix { ix } else { (ix as isize - shift) as usize };
            old[old_ix] != new[ix]
        })
        .collect();
    RowChanges { spliced, changed }
}

#[cfg(test)]
mod row_changes_tests {
    use super::*;

    fn step(reasoning: usize, tools: &[usize], active: bool) -> Row {
        Row::WorkStep { reasoning: Some(reasoning), tools: tools.to_vec(), active, first: false, last: false }
    }

    #[test]
    fn rows_that_stay_alike_change_nothing() {
        let rows = vec![Row::Item(0), step(1, &[2], true)];
        assert_eq!(row_changes(&rows, &rows), RowChanges::default());
    }

    #[test]
    fn thinking_again_measures_the_last_step_again_and_adds_its_row() {
        let old = vec![Row::Item(0), step(1, &[2], true)];
        let new = vec![Row::Item(0), step(1, &[2], false), Row::Pending];
        assert_eq!(row_changes(&old, &new), RowChanges { spliced: Some((2..2, 1)), changed: vec![1] });
    }

    #[test]
    fn a_header_whose_counts_went_up_keeps_the_steps_under_it() {
        let header = |steps| Row::Work { turn_ix: 0, open: true, stats: WorkStats { steps, ..WorkStats::default() } };
        let old = vec![header(1), step(1, &[2], true)];
        let new = vec![header(2), step(1, &[2], false), step(3, &[], true)];
        assert_eq!(row_changes(&old, &new), RowChanges { spliced: Some((2..2, 1)), changed: vec![0, 1] });
    }

    #[test]
    fn rows_after_a_replaced_one_are_kept_at_their_new_index() {
        let old = vec![Row::Item(0), Row::Pending, Row::Item(5), Row::Queued(1)];
        let new = vec![Row::Item(0), step(1, &[2], true), step(3, &[4], true), Row::Item(5), Row::Queued(1)];
        assert_eq!(row_changes(&old, &new), RowChanges { spliced: Some((1..2, 2)), changed: vec![] });
    }

    #[test]
    fn a_row_that_went_is_spliced_out() {
        let old = vec![Row::Item(0), step(1, &[2], false), Row::Pending];
        let new = vec![Row::Item(0), step(1, &[2], true)];
        assert_eq!(row_changes(&old, &new), RowChanges { spliced: Some((2..3, 0)), changed: vec![1] });
    }
}

/// How long a running turn must sit with nothing in progress before the
/// timeline says "Thinking…".
const PENDING_AFTER: Duration = Duration::from_millis(700);

/// One open thread: its mirrored model plus view-side state (display rows,
/// scroll list, markdown documents, expansion state).
pub struct ThreadState {
    pub id: ThreadId,
    /// The host explicitly reported this turn was gone, even if a reconnect
    /// sends the same stale snapshot again.
    absent_turn: Option<loft_protocol::TurnId>,
    pub model: Option<ThreadModel>,
    pub rows: Vec<Row>,
    pub scroller: Entity<MessageScrollerState>,
    pub markdown: HashMap<ItemId, Entity<TextViewState>>,
    /// Tool groups / reasoning items the user expanded or collapsed,
    /// keyed by their first item id. `true` = expanded.
    pub expanded: HashMap<ItemId, bool>,
    /// Reports asked for in this window (`/context`, `/usage`); not saved.
    pub cards: Vec<InfoCard>,
    /// Repaints while a turn runs (its elapsed time).
    ticker: Option<gpui_kit::Task<()>>,
    /// When an item last changed: "Thinking…" waits for a quiet moment so
    /// it doesn't blink between back-to-back tool calls.
    last_activity: Option<web_time::Instant>,
    /// A message to scroll to once the thread has loaded (a search hit).
    reveal: Option<ItemId>,
    /// Threads this one's agent started that are still running: their
    /// cards stay in view even under a folded "Worked for …".
    live_spawned: std::collections::HashSet<ThreadId>,
    /// Where your messages' rows were drawn this frame (row → bounds), and
    /// which of them were in view at the last paint (the turn map's lit
    /// ticks).
    pub drawn_messages:
        std::rc::Rc<std::cell::RefCell<HashMap<usize, gpui_kit::Bounds<gpui_kit::Pixels>>>>,
    pub visible_messages: std::rc::Rc<std::cell::RefCell<Vec<usize>>>,
    /// Turns from before turns kept their changes, asked for once (the
    /// daemon then keeps them on the turn).
    asked_changes: HashSet<loft_protocol::TurnId>,
    /// Turns whose "changed files" card is open (they start folded).
    pub open_diffs: HashSet<loft_protocol::TurnId>,
    store: WeakEntity<AppStore>,
    /// Earlier turns have been asked for and haven't come yet.
    loading_older: bool,
    /// Subagents whose whole run has been asked for (since the snapshot).
    steps_asked: HashSet<ItemId>,
    /// The daemon is on another computer (a browser, an SSH host): paths in
    /// replies are asked about rather than looked at.
    elsewhere: bool,
}

/// How close to the top of a thread's loaded turns the reader gets before
/// the turns before them are asked for, in rows.
const OLDER_WITHIN_ROWS: usize = 8;

impl ThreadState {
    fn no_running_turn(&mut self, stopping: loft_protocol::TurnId, cx: &mut Context<Self>) -> bool {
        let Some(model) = self.model.as_mut() else { return false };
        if model.running_turn().is_none_or(|turn| turn.id != stopping) {
            return false;
        }
        self.absent_turn = Some(stopping);
        turns::reconcile(model, false, self.absent_turn.as_ref());
        self.sync_rows(None, cx);
        cx.notify();
        true
    }

    fn new(id: ThreadId, store: WeakEntity<AppStore>, cx: &mut Context<Self>) -> Self {
        let scroller = cx.new(|cx| MessageScrollerState::new(0, cx));
        // Near the top of what is here: the turns before come in.
        cx.observe(&scroller, |this: &mut Self, scroller, cx| {
            if this.has_older()
                && !this.loading_older
                && scroller.read(cx).logical_scroll_top().item_ix < OLDER_WITHIN_ROWS
            {
                this.load_older(cx);
            }
        })
        .detach();
        // A picture from another computer is drawn at its size once it has
        // come, so rows measured before then are measured again.
        cx.observe_global::<crate::host::PictureArrived>(|this: &mut Self, cx| {
            if this.elsewhere {
                this.scroller.update(cx, |s, cx| s.remeasure(cx));
            }
        })
        .detach();
        Self {
            id,
            absent_turn: None,
            asked_changes: HashSet::new(),
            open_diffs: HashSet::new(),
            store,
            model: None,
            rows: Vec::new(),
            scroller,
            markdown: HashMap::new(),
            expanded: HashMap::new(),
            cards: Vec::new(),
            ticker: None,
            last_activity: None,
            reveal: None,
            live_spawned: Default::default(),
            drawn_messages: Default::default(),
            visible_messages: Default::default(),
            loading_older: false,
            steps_asked: HashSet::new(),
            elsewhere: false,
        }
    }

    /// Whether earlier turns are still to come (a long thread comes in
    /// part, its last turns first).
    pub fn has_older(&self) -> bool {
        self.model.as_ref().is_some_and(|m| m.older)
    }

    /// Ask for the turns before those here (once at a time).
    pub fn load_older(&mut self, cx: &mut Context<Self>) {
        let Some(ordinal) = self
            .model
            .as_ref()
            .filter(|m| m.older)
            .and_then(|m| m.first_ordinal())
        else {
            return;
        };
        if std::mem::replace(&mut self.loading_older, true) {
            return;
        }
        let body = Request::ThreadItems {
            thread_id: self.id.clone(),
            page: loft_protocol::ItemsPage::Before { ordinal },
        };
        self.fetch(body, cx, |this, result, cx| {
            this.loading_older = false;
            match result {
                Ok(Response::Items { items, older }) => this.take_older(items, older, cx),
                Ok(_) => {}
                Err(err) => tracing::warn!(err = %err.message, "earlier turns"),
            }
        });
    }

    /// Ask for everything subagent `of` did (its row only has its latest
    /// steps), once.
    pub fn load_steps(&mut self, of: &ItemId, cx: &mut Context<Self>) {
        if self.model.is_none() || !self.steps_asked.insert(of.clone()) {
            return;
        }
        let body = Request::ThreadItems {
            thread_id: self.id.clone(),
            page: loft_protocol::ItemsPage::Steps { of: of.clone() },
        };
        let of = of.clone();
        self.fetch(body, cx, move |this, result, cx| match result {
            Ok(Response::Items { items, .. }) => this.take_steps(items, cx),
            Ok(_) => {}
            Err(err) => {
                // Asked again the next time its tab is drawn.
                this.steps_asked.remove(&of);
                tracing::warn!(err = %err.message, "a subagent's steps");
            }
        });
    }

    /// Send `body` once the update this runs in is over (it may be the
    /// store's own, which can't be read until then).
    fn fetch(
        &mut self,
        body: Request,
        cx: &mut Context<Self>,
        then: impl FnOnce(&mut Self, Result<Response, ErrorBody>, &mut Context<Self>) + 'static,
    ) {
        let (this, store) = (cx.entity().downgrade(), self.store.clone());
        cx.defer(move |cx| {
            let Some(store) = store.upgrade() else {
                return;
            };
            let _ = this.update(cx, |_, cx| request_in(&store, body, cx, then));
        });
    }

    /// Earlier turns came: they go in above, where the reader is stays put.
    fn take_older(&mut self, items: Vec<loft_protocol::Item>, older: bool, cx: &mut Context<Self>) {
        if self.model.is_none() {
            return;
        }
        self.merge_keeping_cards(items.clone());
        if let Some(model) = self.model.as_mut() {
            model.older = older;
        }
        for item in &items {
            self.sync_markdown(&item.id, &item.body, cx);
        }
        self.drawn_messages.borrow_mut().clear();
        self.visible_messages.borrow_mut().clear();
        let before = self.rows.len();
        self.rebuild_rows();
        let added = self.rows.len().saturating_sub(before);
        tracing::debug!(
            items = items.len(),
            rows = added,
            older,
            "earlier turns came"
        );
        self.scroller.update(cx, |s, cx| {
            s.prepend(added, cx);
        });
        // A message asked to be shown may be in what came.
        if let Some(id) = self.reveal.take() {
            match self.row_of_item(&id) {
                Some(row) => self.scroller.update(cx, |s, cx| {
                    tracing::debug!(row, "showing the message asked for");
                    s.scroll_to_item(row, cx);
                }),
                None => {
                    self.reveal = Some(id);
                    self.load_older(cx);
                }
            }
        }
        cx.notify();
    }

    /// A subagent's whole run came (for its tab).
    fn take_steps(&mut self, items: Vec<loft_protocol::Item>, cx: &mut Context<Self>) {
        if self.model.is_none() {
            return;
        }
        self.merge_keeping_cards(items.clone());
        for item in &items {
            self.sync_markdown(&item.id, &item.body, cx);
        }
        tracing::debug!(items = items.len(), "a subagent's steps came");
        // Steps aren't timeline rows; their indexes moved, though.
        self.sync_rows(None, cx);
        cx.notify();
    }

    /// Which of the threads this one started are running (from the store).
    pub fn set_live_spawned(
        &mut self,
        live: std::collections::HashSet<ThreadId>,
        cx: &mut Context<Self>,
    ) {
        if live == self.live_spawned {
            return;
        }
        self.live_spawned = live;
        if self.model.is_none() {
            return;
        }
        self.sync_rows(None, cx);
        let Some(model) = self.model.as_ref() else {
            return;
        };
        // Agent rows change size as their agents finish (a group folds).
        let agent_rows: Vec<usize> = self
            .rows
            .iter()
            .enumerate()
            .filter(|(_, r)| {
                matches!(r, Row::ToolGroup { members }
                    if members.iter().any(|&i| is_agent(&model.items[i])))
            })
            .map(|(ix, _)| ix)
            .collect();
        self.scroller.update(cx, |s, cx| {
            for row in agent_rows {
                s.remeasure_items(row..row + 1, cx);
            }
        });
        cx.notify();
    }

    /// Scroll to a message: now if it's loaded, else once it is.
    pub fn reveal(&mut self, id: ItemId, cx: &mut Context<Self>) {
        match self.row_of_item(&id) {
            Some(row) => self.scroller.update(cx, |s, cx| {
                s.scroll_to_item(row, cx);
            }),
            None if self.model.is_none() => self.reveal = Some(id),
            // In an earlier turn not here yet: bring turns in until it is.
            None if self.has_older() => {
                self.reveal = Some(id);
                self.load_older(cx);
            }
            None => {}
        }
    }

    pub fn toggle(&mut self, key: ItemId, default_open: bool, cx: &mut Context<Self>) {
        let open = self.expanded.get(&key).copied().unwrap_or(default_open);
        self.expanded.insert(key.clone(), !open);
        if let Some(row) = self.row_of_item(&key) {
            self.scroller.update(cx, |s, cx| {
                s.remeasure_items(row..row + 1, cx);
            });
        }
        cx.notify();
    }

    pub fn is_expanded(&self, key: &ItemId, default_open: bool) -> bool {
        self.expanded.get(key).copied().unwrap_or(default_open)
    }

    fn row_of_item(&self, id: &ItemId) -> Option<usize> {
        let model = self.model.as_ref()?;
        // Group and fold keys are an item's id, prefixed.
        let id =
            id.0.strip_prefix("group:")
                .or_else(|| id.0.strip_prefix("fold:"))
                .unwrap_or(&id.0);
        let mut ix = model.items.iter().position(|i| i.id.0 == id)?;
        // A subagent's step shows on its subagent's row.
        while let Some(parent) = &model.items[ix].parent_id {
            match model.items.iter().position(|i| &i.id == parent) {
                Some(p) => ix = p,
                None => break,
            }
        }
        self.rows.iter().position(|r| match r {
            Row::Item(i) => *i == ix,
            Row::ToolGroup { members } => members.contains(&ix),
            Row::WorkStep {
                reasoning, tools, ..
            } => *reasoning == Some(ix) || tools.contains(&ix),
            Row::Work { .. }
            | Row::WorkRollup { .. }
            | Row::Pending
            | Row::Waiting
            | Row::TurnFooter { .. }
            | Row::Card(_)
            | Row::Limit
            | Row::Worktree
            | Row::Queued(_) => false,
        })
    }

    fn rebuild_rows(&mut self) -> Vec<Row> {
        let Some(model) = self.model.as_ref() else {
            return std::mem::take(&mut self.rows);
        };
        let mut rows = Vec::with_capacity(model.items.len());
        let items = &model.items;
        // Subagent activity lives in its own panel tab, not the main timeline.
        let top: Vec<usize> = (0..items.len())
            .filter(|&i| items[i].parent_id.is_none() && !is_noise(&items[i]))
            .collect();
        let mut k = 0;
        while k < top.len() {
            let turn_id = items[top[k]].turn_id.clone();
            let mut end = k + 1;
            while end < top.len() && turn_id.is_some() && items[top[end]].turn_id == turn_id {
                end += 1;
            }
            let run = &top[k..end];
            k = end;
            let turn_ix = turn_id
                .as_ref()
                .and_then(|id| model.turns.iter().position(|t| &t.id == id));
            let Some(turn_ix) = turn_ix else {
                push_runs(&mut rows, items, run);
                continue;
            };
            let turn = &model.turns[turn_ix];
            let done = turn.status.is_terminal();
            // Any cross-harness handoff divider + the prompt, then the work,
            // then (once done) the answer.
            let lead = run
                .iter()
                .take_while(|&&i| {
                    matches!(
                        items[i].body,
                        ItemBody::UserMessage { .. } | ItemBody::Handoff { .. }
                    )
                })
                .count();
            push_runs(&mut rows, items, &run[..lead]);
            let rest = &run[lead..];
            // A turn that ends on a notice and no reply (a compaction: what
            // it saved) has that for its answer.
            let closing_notice = rest
                .last()
                .is_some_and(|&i| matches!(items[i].body, ItemBody::Notice { .. }))
                .then(|| rest.len() - 1);
            let answer_at = done
                .then(|| {
                    rest.iter()
                        .rposition(|&i| matches!(items[i].body, ItemBody::AssistantMessage { .. }))
                        .or(closing_notice)
                })
                .flatten()
                .unwrap_or(rest.len());
            let is_error = |i: usize| matches!(items[i].body, ItemBody::Error { .. });
            let work: Vec<usize> = rest[..answer_at]
                .iter()
                .copied()
                .filter(|&i| !(done && is_error(i)))
                .collect();
            // A finished turn that only drew views has nothing to unfold.
            let only_views = done && work.iter().all(|&i| crate::view::is_view(&items[i]));
            let mut turn_open = true;
            let mut will_pend = false;
            if !done {
                // Between steps: say so, instead of looking stuck.
                // An agent working in the background isn't a step the
                // thread's own agent is on.
                let busy = work.iter().any(|&i| {
                    items[i].status == ItemStatus::InProgress
                        && !crate::items::in_background(&items[i])
                }) || model.open_requests().next().is_some();
                // Only once things have gone quiet: the gap between one tool
                // call ending and the next starting would flash it.
                let settled = work.is_empty()
                    || self
                        .last_activity
                        .is_none_or(|t| t.elapsed() >= PENDING_AFTER);
                will_pend = !busy && settled;
            }
            if only_views {
                push_runs(&mut rows, items, &work);
            } else if !done || !work.is_empty() {
                let key = if done {
                    ItemId(format!("work:{}", turn.id.0))
                } else {
                    ItemId(format!("work-live:{}", turn.id.0))
                };
                let open = self.expanded.get(&key).copied().unwrap_or(!done);
                turn_open = open;
                let units = build_work_units(items, &work);
                let stats = work_stats(items, &work, &units);
                rows.push(Row::Work {
                    turn_ix,
                    open,
                    stats,
                });
                if open {
                    push_work_rows(
                        &mut rows,
                        items,
                        &turn.id,
                        units,
                        !done,
                        will_pend,
                        &self.expanded,
                        |i| has_open_approval(model, &items[i]),
                    );
                } else {
                    let shown = shown_when_folded(items, &work, |i| {
                        (is_agent(&items[i]) && agent_running(&items[i], &self.live_spawned))
                            || has_open_approval(model, &items[i])
                    });
                    push_runs(&mut rows, items, &shown);
                }
            }
            if !done {
                if turn_open && will_pend {
                    rows.push(Row::Pending);
                }
                continue;
            }
            let visible: Vec<usize> = rest[..answer_at]
                .iter()
                .copied()
                .filter(|&i| is_error(i))
                .chain(rest[answer_at..].iter().copied())
                .collect();
            push_runs(&mut rows, items, &visible);
            rows.push(Row::TurnFooter { turn_ix });
        }
        if model.thread.is_waiting() {
            rows.push(Row::Waiting);
        }
        // Reports sit where they were asked: before the first row holding a
        // later item.
        for (ix, card) in self.cards.iter().enumerate() {
            let at = rows
                .iter()
                .position(|r| match r {
                    Row::Item(i) => *i >= card.after,
                    Row::ToolGroup { members } => members.first().is_some_and(|i| *i >= card.after),
                    Row::WorkStep {
                        reasoning, tools, ..
                    } => reasoning
                        .iter()
                        .chain(tools.iter())
                        .copied()
                        .min()
                        .is_some_and(|i| i >= card.after),
                    Row::WorkRollup { tools, .. } => {
                        tools.first().is_some_and(|i| *i >= card.after)
                    }
                    _ => false,
                })
                .unwrap_or(rows.len());
            rows.insert(at, Row::Card(ix));
        }
        if model.thread.limit.is_some() && model.running_turn().is_none() {
            rows.push(Row::Limit);
        }
        let released = matches!(
            model.thread.workspace,
            loft_protocol::ThreadWorkspace::Released { .. }
        );
        if (model.thread.landed || released)
            && model.running_turn().is_none()
            && model.thread.status != loft_protocol::ThreadStatus::Archived
            && !model.items.is_empty()
        {
            rows.push(Row::Worktree);
        }
        rows.extend(model.queue.iter().map(|m| Row::Queued(m.id)));
        std::mem::replace(&mut self.rows, rows)
    }

    /// Merge fetched items in. Reports sit before a given item (by index),
    /// so they are pinned to that item's place again after.
    fn merge_keeping_cards(&mut self, mut items: Vec<loft_protocol::Item>) {
        let pins = self.card_pins();
        let Some(model) = self.model.as_mut() else {
            return;
        };
        turns::reconcile_page(model, &mut items);
        model.merge(items);
        self.repin_cards(pins);
    }

    /// The ordinal of the item each report sits before (none: at the end).
    fn card_pins(&self) -> Vec<Option<u64>> {
        let Some(model) = self.model.as_ref() else {
            return vec![None; self.cards.len()];
        };
        self.cards
            .iter()
            .map(|card| model.items.get(card.after).map(|i| i.ordinal))
            .collect()
    }

    /// Put each report back before the item it was pinned to by
    /// [`Self::card_pins`], wherever that item now is.
    fn repin_cards(&mut self, pins: Vec<Option<u64>>) {
        let Some(model) = self.model.as_ref() else {
            return;
        };
        for (card, pin) in self.cards.iter_mut().zip(pins) {
            card.after = match pin {
                Some(ordinal) => model.items.partition_point(|i| i.ordinal < ordinal),
                None => model.items.len(),
            };
        }
    }

    /// Ask the agent for a report and show it as a card here.
    pub fn add_card(
        &mut self,
        kind: loft_protocol::AgentInfoKind,
        client: Option<loft_client::Client>,
        cx: &mut Context<Self>,
    ) {
        let after = self.model.as_ref().map_or(0, |m| m.items.len());
        self.cards.push(InfoCard {
            kind,
            after,
            state: CardState::Loading,
            open: true,
            week: false,
            filter: 0,
            model: 0,
            expanded: Vec::new(),
        });
        let ix = self.cards.len() - 1;
        self.sync_rows(None, cx);
        self.load_card(ix, client, cx);
        self.scroller.update(cx, |s, cx| s.scroll_to_end(cx));
    }

    /// (Re)load card `ix` from the agent.
    pub fn load_card(
        &mut self,
        ix: usize,
        client: Option<loft_client::Client>,
        cx: &mut Context<Self>,
    ) {
        let Some(card) = self.cards.get_mut(ix) else {
            return;
        };
        let Some(client) = client else {
            card.state = CardState::Failed("not connected to agentloftd".into());
            cx.notify();
            return;
        };
        card.state = CardState::Loading;
        let body = Request::AgentInfo {
            thread_id: self.id.clone(),
            kind: card.kind,
        };
        cx.spawn(async move |this, cx| {
            let state = match client.request(body).await {
                Ok(Response::AgentInfo { info }) => CardState::Ready(info),
                Ok(_) => CardState::Failed("unexpected answer".into()),
                Err(err) => CardState::Failed(err.message),
            };
            let _ = this.update(cx, |this, cx| {
                if let Some(card) = this.cards.get_mut(ix) {
                    card.state = state;
                }
                if let Some(row) = this.rows.iter().position(|r| *r == Row::Card(ix)) {
                    this.scroller.update(cx, |s, cx| {
                        s.remeasure_items(row..row + 1, cx);
                    });
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    pub fn remove_card(&mut self, ix: usize, cx: &mut Context<Self>) {
        if ix < self.cards.len() {
            self.cards.remove(ix);
            self.sync_rows(None, cx);
            cx.notify();
        }
    }

    /// Change how card `ix` is shown (its controls), then redraw it.
    pub fn card_ui(&mut self, ix: usize, f: impl FnOnce(&mut InfoCard), cx: &mut Context<Self>) {
        if let Some(card) = self.cards.get_mut(ix) {
            f(card);
            if let Some(row) = self.rows.iter().position(|r| *r == Row::Card(ix)) {
                self.scroller.update(cx, |s, cx| {
                    s.remeasure_items(row..row + 1, cx);
                });
            }
            cx.notify();
        }
    }

    /// Fold or unfold a card's details.
    pub fn toggle_card(&mut self, ix: usize, cx: &mut Context<Self>) {
        if let Some(card) = self.cards.get_mut(ix) {
            card.open = !card.open;
            if let Some(row) = self.rows.iter().position(|r| *r == Row::Card(ix)) {
                self.scroller.update(cx, |s, cx| {
                    s.remeasure_items(row..row + 1, cx);
                });
            }
            cx.notify();
        }
    }

    /// Fold or unfold a turn's work (finished or currently running).
    pub fn toggle_work(&mut self, turn: &loft_protocol::TurnId, cx: &mut Context<Self>) {
        let done = self
            .model
            .as_ref()
            .and_then(|m| m.turns.iter().find(|t| &t.id == turn))
            .is_none_or(|t| t.status.is_terminal());
        let key = if done {
            ItemId(format!("work:{}", turn.0))
        } else {
            ItemId(format!("work-live:{}", turn.0))
        };
        let open = self.expanded.get(&key).copied().unwrap_or(!done);
        self.expanded.insert(key, !open);
        self.sync_rows(None, cx);
        cx.notify();
    }

    /// Expand or collapse a rolling-window rollup of earlier steps.
    pub fn toggle_rollup(&mut self, key: ItemId, cx: &mut Context<Self>) {
        let open = self.expanded.get(&key).copied().unwrap_or(false);
        self.expanded.insert(key, !open);
        self.sync_rows(None, cx);
        cx.notify();
    }

    /// While a turn runs, repaint every second so "Working for 12s" ticks
    /// (and "Thinking…" shows once a pause has lasted).
    fn ensure_ticker(&mut self, cx: &mut Context<Self>) {
        let running = self
            .model
            .as_ref()
            .is_some_and(|m| m.running_turn().is_some());
        if !running || self.ticker.is_some() {
            return;
        }
        self.ticker = Some(cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor().timer(Duration::from_secs(1)).await;
                let alive = this.update(cx, |t, cx| {
                    let running = t.model.as_ref().is_some_and(|m| m.running_turn().is_some());
                    t.sync_rows(None, cx);
                    cx.notify();
                    if !running {
                        t.ticker = None;
                    }
                    running
                });
                if !matches!(alive, Ok(true)) {
                    break;
                }
            }
        }));
    }

    /// Turns that ended before turns kept their changes: ask the daemon
    /// once, and it keeps them on the turn (the card shows on its update).
    fn fetch_turn_diffs(&mut self, cx: &mut Context<Self>) {
        let Some(model) = self.model.as_ref() else {
            return;
        };
        let wanted: Vec<_> = model
            .turns
            .iter()
            .filter(|t| t.status.is_terminal() && t.changes.is_none())
            .filter(|t| t.checkpoint_before.is_some() && t.checkpoint_after.is_some())
            .filter(|t| !self.asked_changes.contains(&t.id))
            .map(|t| t.id.clone())
            .collect();
        if wanted.is_empty() {
            return;
        }
        self.asked_changes.extend(wanted.iter().cloned());
        // This runs inside the store's own updates (snapshots, events), so
        // the requests go out once that update is over.
        let (this, store) = (cx.entity().downgrade(), self.store.clone());
        cx.defer(move |cx| {
            let Some(store) = store.upgrade() else {
                return;
            };
            let _ = this.update(cx, |this, cx| {
                for turn_id in wanted {
                    let body = Request::GetDiff {
                        thread_id: this.id.clone(),
                        scope: loft_protocol::DiffScope::Turn(turn_id),
                        from: None,
                    };
                    request_in(&store, body, cx, |_, _, _| {});
                }
            });
        });
    }

    /// The card under a turn changed height.
    fn remeasure_turn_footer(&mut self, turn_id: &loft_protocol::TurnId, cx: &mut Context<Self>) {
        let Some(model) = self.model.as_ref() else {
            return;
        };
        let Some(turn_ix) = model.turns.iter().position(|t| &t.id == turn_id) else {
            return;
        };
        if let Some(row) = self
            .rows
            .iter()
            .position(|r| matches!(r, Row::TurnFooter { turn_ix: ix } if *ix == turn_ix))
        {
            self.scroller
                .update(cx, |s, cx| s.remeasure_items(row..row + 1, cx));
        }
        cx.notify();
    }

    pub fn toggle_turn_diff(&mut self, turn_id: &loft_protocol::TurnId, cx: &mut Context<Self>) {
        if !self.open_diffs.remove(turn_id) {
            self.open_diffs.insert(turn_id.clone());
        }
        self.remeasure_turn_footer(turn_id, cx);
    }

    /// Rebuild rows and tell the virtual list what changed.
    fn sync_rows(&mut self, changed_item: Option<&ItemId>, cx: &mut Context<Self>) {
        let old = self.rebuild_rows();
        self.ensure_ticker(cx);
        self.fetch_turn_diffs(cx);
        let changed_row = changed_item.and_then(|id| self.row_of_item(id));
        self.splice_rows(&old, changed_row, cx);
    }

    /// Tell the virtual list which rows differ from `old`, the rows before
    /// the last rebuild, so the rows that stay keep their heights and the
    /// reader stays where they are.
    fn splice_rows(&mut self, old: &[Row], changed_row: Option<usize>, cx: &mut Context<Self>) {
        let changes = row_changes(old, &self.rows);
        self.scroller.update(cx, |s, cx| {
            if let Some((replaced, added)) = changes.spliced {
                s.splice(replaced, added, cx);
            }
            for row in changes.changed.into_iter().chain(changed_row) {
                s.remeasure_items(row..row + 1, cx);
            }
        });
    }

    fn apply_snapshot(&mut self, snapshot: Snapshot, cx: &mut Context<Self>) {
        let Some(model) = ThreadModel::from_snapshot(snapshot) else {
            return;
        };
        self.markdown.clear();
        // What was fetched besides went with the old model.
        self.steps_asked.clear();
        self.loading_older = false;
        // Markdown documents are built lazily when rows
        // scroll into view (`ensure_markdown_for_row`) so opening long threads
        // never blocks the UI thread parsing hundreds of off-screen replies.
        let pins = self.card_pins();
        let shown = self.model.replace(model);
        let resent = shown.is_some();
        if let Some(shown) = shown {
            self.keep_earlier_turns(shown);
            self.repin_cards(pins);
        }
        if let Some(model) = self.model.as_mut() {
            turns::reconcile(model, true, self.absent_turn.as_ref());
        }
        let old = self.rebuild_rows();
        self.ensure_ticker(cx);
        self.fetch_turn_diffs(cx);
        let wanted = self.reveal.take();
        let reveal = wanted.as_ref().and_then(|id| self.row_of_item(id));
        if let Some(id) = wanted.filter(|_| reveal.is_none() && self.has_older()) {
            // In an earlier turn: bring turns in until it is here.
            self.reveal = Some(id);
            self.load_older(cx);
        }
        // Sent again (the connection came back, or the host fell behind):
        // the reader stays where they were.
        if resent {
            self.splice_rows(&old, None, cx);
        }
        let count = self.rows.len();
        self.scroller.update(cx, |s, cx| {
            if !resent {
                s.reset(count, cx);
            }
            match reveal {
                Some(row) => {
                    s.scroll_to_item(row, cx);
                }
                None if !resent => s.scroll_to_end(cx),
                None => {}
            }
        });
        cx.notify();
    }

    /// Keep the turns brought in before the thread's snapshot came again:
    /// it carries only the latest ones, and the earlier ones don't change.
    fn keep_earlier_turns(&mut self, shown: ThreadModel) {
        let Some(model) = self.model.as_mut() else {
            return;
        };
        let Some(first) = model.first_ordinal() else {
            return;
        };
        if shown
            .first_ordinal()
            .is_none_or(|shown_first| shown_first >= first)
        {
            return;
        }
        let earlier: Vec<loft_protocol::Item> = shown
            .items
            .into_iter()
            .filter(|item| item.ordinal < first)
            .collect();
        model.merge(earlier);
        model.older = shown.older;
    }

    fn apply_event(&mut self, env: &loft_protocol::EventEnvelope, cx: &mut Context<Self>) {
        let Some(model) = self.model.as_mut() else {
            return;
        };
        let queued = model.queue.len();
        if !model.apply_event(env) {
            return;
        }
        match &env.event {
            Event::TurnStarted { .. } | Event::TurnUpdated { .. } => turns::reconcile(model, false, self.absent_turn.as_ref()),
            Event::ThreadUpdated { .. } => turns::reconcile(model, true, self.absent_turn.as_ref()),
            _ => {}
        }
        // A message joined the queue: bring it into view.
        let joined = model.queue.len() > queued;
        let changed = match &env.event {
            Event::ItemUpserted { item } => {
                self.last_activity = Some(web_time::Instant::now());
                if self.markdown.contains_key(&item.id) || item.status == ItemStatus::InProgress {
                    self.sync_markdown(&item.id, &item.body, cx);
                }
                Some(item.id.clone())
            }
            Event::RequestOpened { request } | Event::RequestUpdated { request } => {
                request.item_id.clone()
            }
            _ => None,
        };
        self.sync_rows(changed.as_ref(), cx);
        if joined {
            self.scroller.update(cx, |s, cx| s.scroll_to_end(cx));
        }
        // A turn's changes came in: its card appears under it.
        if let Event::TurnUpdated { turn } = &env.event {
            self.remeasure_turn_footer(&turn.id, cx);
        }
        cx.notify();
    }

    fn apply_delta(&mut self, delta: &Delta, cx: &mut Context<Self>) {
        let Some(model) = self.model.as_mut() else {
            return;
        };
        if !model.apply_delta(delta) {
            return;
        }
        let Some(item) = model.items.iter().find(|i| i.id == delta.item_id) else {
            return;
        };
        // Borrowed where it lies: a copy of the body for every chunk is the
        // whole of a reply (or of a command's output, megabytes of it) over
        // and over as it grows.
        if let ItemBody::AssistantMessage { text } = &item.body {
            // `set_text` appends incrementally when the new text extends the old.
            Self::sync_markdown_text(&mut self.markdown, &item.id, text, cx);
            // A chunk that may close an inline code span, on a daemon
            // elsewhere: what is in it might be a file there.
            if self.elsewhere && delta.text.contains('`') {
                let (id, text) = (item.id.clone(), text.clone());
                self.ask_which_are_files(&id, &text, cx);
            }
        }
        if let Some(row) = self.row_of_item(&delta.item_id) {
            self.scroller.update(cx, |s, cx| {
                s.remeasure_items(row..row + 1, cx);
            });
        }
        cx.notify();
    }

    /// An item's row changed height by itself (a view's page grew):
    /// measure it again.
    pub(crate) fn remeasure(&mut self, id: &ItemId, cx: &mut Context<Self>) {
        if let Some(row) = self.row_of_item(id) {
            self.scroller.update(cx, |s, cx| {
                s.remeasure_items(row..row + 1, cx);
            });
        }
    }

    /// Cheap read-only check before calling [`Self::ensure_markdown_for_row`].
    pub(crate) fn needs_markdown_for_row(&self, row_ix: usize) -> bool {
        let (Some(model), Some(Row::Item(i))) = (self.model.as_ref(), self.rows.get(row_ix)) else {
            return false;
        };
        let Some(item) = model.items.get(*i) else {
            return false;
        };
        matches!(item.body, ItemBody::AssistantMessage { .. })
            && !self.markdown.contains_key(&item.id)
    }

    /// Lazily parse and cache the Markdown `TextViewState` for a visible row.
    pub(crate) fn ensure_markdown_for_row(&mut self, row_ix: usize, cx: &mut Context<Self>) {
        let Some(&Row::Item(i)) = self.rows.get(row_ix) else {
            return;
        };
        let Some((id, text)) = self
            .model
            .as_ref()
            .and_then(|m| m.items.get(i))
            .and_then(|item| match &item.body {
                ItemBody::AssistantMessage { text } if !self.markdown.contains_key(&item.id) => {
                    Some((item.id.clone(), text.clone()))
                }
                _ => None,
            })
        else {
            return;
        };
        Self::sync_markdown_text(&mut self.markdown, &id, &text, cx);
        if text.contains('`') {
            self.ask_which_are_files(&id, &text, cx);
        }
    }

    /// The Markdown document of item `ix`, a reply or a message of yours,
    /// made now if it has none yet (find in the conversation highlights
    /// in it, so it needs one even off screen).
    pub(crate) fn ensure_markdown_for_item(
        &mut self,
        ix: usize,
        cx: &mut Context<Self>,
    ) -> Option<Entity<TextViewState>> {
        let item = self.model.as_ref()?.items.get(ix)?;
        if let Some(md) = self.markdown.get(&item.id) {
            return Some(md.clone());
        }
        let (id, text, reply) = match &item.body {
            ItemBody::AssistantMessage { text } => (item.id.clone(), text.clone(), true),
            ItemBody::UserMessage { text, .. } => {
                let (text, _) = crate::thread_ref::split(text);
                (item.id.clone(), crate::items::user_markdown(&text), false)
            }
            _ => return None,
        };
        Self::sync_markdown_text(&mut self.markdown, &id, &text, cx);
        if reply && text.contains('`') {
            self.ask_which_are_files(&id, &text, cx);
        }
        self.markdown.get(&id).cloned()
    }

    /// Lazily parse Markdown for visible assistant messages of a subagent tab.
    pub(crate) fn ensure_markdown_for_parent(&mut self, parent: &ItemId, cx: &mut Context<Self>) {
        let missing: Vec<(ItemId, String)> = self
            .model
            .as_ref()
            .into_iter()
            .flat_map(|m| &m.items)
            .filter(|i| i.parent_id.as_ref() == Some(parent))
            .filter_map(|item| match &item.body {
                ItemBody::AssistantMessage { text } if !self.markdown.contains_key(&item.id) => {
                    Some((item.id.clone(), text.clone()))
                }
                _ => None,
            })
            .collect();
        for (id, text) in missing {
            Self::sync_markdown_text(&mut self.markdown, &id, &text, cx);
            if text.contains('`') {
                self.ask_which_are_files(&id, &text, cx);
            }
        }
    }

    /// Keep a markdown document per assistant message in sync with its text.
    fn sync_markdown(&mut self, id: &ItemId, body: &ItemBody, cx: &mut Context<Self>) {
        if let ItemBody::AssistantMessage { text } = body {
            Self::sync_markdown_text(&mut self.markdown, id, text, cx);
            self.ask_which_are_files(id, text, cx);
        }
    }

    /// On another computer (a browser, a window on an SSH host): ask its
    /// daemon which paths in the reply are files, so they link to them as
    /// they do on the desktop (`file_links`). The reply is read again once
    /// one is.
    fn ask_which_are_files(&mut self, id: &ItemId, text: &str, cx: &mut Context<Self>) {
        // (Not the store's to say here: it may be mid-update, with this
        // thread inside it.)
        if !self.elsewhere {
            return;
        }
        let Some(cwd) = self.model.as_ref().map(|m| m.thread.cwd.clone()) else {
            return;
        };
        let paths = crate::file_links::paths_to_ask(&self.id, text, &cwd);
        if paths.is_empty() {
            return;
        }
        let body = Request::FilesExist {
            paths: paths
                .iter()
                .map(|p| p.to_string_lossy().into_owned())
                .collect(),
            thread_id: Some(self.id.clone()),
        };
        let item = id.clone();
        self.fetch(body, cx, move |this, result, cx| {
            let files = match result {
                Ok(Response::FilesExist { files }) => Some(files),
                _ => None,
            };
            if crate::file_links::record(&this.id, &paths, files.as_deref()) {
                this.read_again(&item, cx);
            }
        });
    }

    /// Parse a reply's Markdown again (what its paths are has changed).
    fn read_again(&mut self, item: &ItemId, cx: &mut Context<Self>) {
        let Some(text) = self.model.as_ref().and_then(|m| {
            m.items
                .iter()
                .find(|i| &i.id == item)
                .and_then(|i| match &i.body {
                    ItemBody::AssistantMessage { text } => Some(text.clone()),
                    _ => None,
                })
        }) else {
            return;
        };
        if let Some(md) = self.markdown.get(item) {
            let text = crate::items::sized_images(&text).into_owned();
            md.update(cx, |md, cx| {
                // Set to something else first: the same text is no change.
                md.set_text("", cx);
                md.set_text(&text, cx);
            });
        }
        cx.notify();
    }

    /// [`Self::sync_markdown`] for a reply's text, with only the documents
    /// borrowed (the text may be the model's own).
    fn sync_markdown_text(
        markdown: &mut HashMap<ItemId, Entity<TextViewState>>,
        id: &ItemId,
        text: &str,
        cx: &mut Context<Self>,
    ) {
        let text = &*crate::items::sized_images(text);
        match markdown.get(id) {
            Some(md) => md.update(cx, |md, cx| md.set_text(text, cx)),
            None => {
                let md = cx.new(|cx| TextViewState::markdown(text, cx).selectable(true));
                markdown.insert(id.clone(), md);
            }
        }
    }
}

/// A report from the agent shown in the timeline.
pub struct InfoCard {
    pub kind: loft_protocol::AgentInfoKind,
    /// Shown after the first `after` items.
    pub after: usize,
    pub state: CardState,
    /// Details unfolded.
    pub open: bool,
    /// Usage: the last week rather than the last day.
    pub week: bool,
    /// Usage: which kind of source to list (0 = all).
    pub filter: usize,
    /// Usage: the model the breakdown shows.
    pub model: usize,
    /// Context: sections unfolded (MCP tools, memory files, …).
    pub expanded: Vec<&'static str>,
}

pub enum CardState {
    Loading,
    Ready(serde_json::Value),
    Failed(String),
}

/// The operation name when a tool call is one of Agentloft's own MCP tools
/// (e.g. `mcp__agentloft__spawn_thread` → `Some("spawn_thread")`), including
/// legacy Kiro (`Other` / `@agentloft/<op>`) and Antigravity
/// (`Mcp_agentloft_<op>`) items recorded before ACP normalized them.
pub(crate) fn agentloft_mcp_op<'a>(tool: &'a str, title: &'a str) -> Option<&'a str> {
    let valid = |op: &'a str| (!op.is_empty() && !op.contains(' ')).then_some(op);
    if let Some((_, op)) = tool.split_once("agentloft__") {
        return valid(op);
    }
    if let Some(op) = tool
        .strip_prefix("mcp_agentloft_")
        .or_else(|| tool.strip_prefix("Mcp_agentloft_"))
    {
        return valid(op);
    }
    if tool == "Other"
        && let Some(op) = title.strip_prefix("@agentloft/")
    {
        return valid(op);
    }
    None
}

/// Whether a tool call is Agentloft's `spawn_thread` MCP tool.
pub(crate) fn is_spawn_thread(tool: &str, title: &str) -> bool {
    agentloft_mcp_op(tool, title) == Some("spawn_thread")
}

/// A subagent (Task/Agent call) or a thread the agent started
/// (`spawn_thread`): shown as an agent card.
pub(crate) fn is_agent(item: &loft_protocol::Item) -> bool {
    matches!(&item.body, ItemBody::ToolCall { tool_kind, tool, title, .. }
        if *tool_kind == loft_protocol::ToolKind::Subagent
            || is_spawn_thread(tool, title))
}

/// The thread id in a `spawn_thread` result (its JSON, or the text around it).
pub(crate) fn spawned_thread_id(output: &str) -> Option<ThreadId> {
    if let Ok(v) = serde_json::from_str::<serde_json::Value>(output)
        && let Some(id) = v.get("thread_id").and_then(|v| v.as_str())
    {
        return Some(ThreadId(id.to_owned()));
    }
    let at = output.find("\"thread_id\"")?;
    let rest = &output[at + 11..];
    let start = rest.find('"')? + 1;
    let len = rest[start..].find('"')?;
    Some(ThreadId(rest[start..start + len].to_owned()))
}

/// Whether an agent card's agent is still at work.
pub(crate) fn agent_running(
    item: &loft_protocol::Item,
    live_spawned: &std::collections::HashSet<ThreadId>,
) -> bool {
    match &item.body {
        // Not `subagent_status(..).running`: that also works out what the
        // card says (a walk through the thread's items and several copies
        // of the agent's report), and this is asked of every agent of every
        // folded turn each time the rows are rebuilt.
        ItemBody::ToolCall {
            tool_kind: loft_protocol::ToolKind::Subagent,
            ..
        } => crate::items::subagent_running(item),
        ItemBody::ToolCall { output, .. } => {
            item.status == ItemStatus::InProgress
                || output
                    .as_deref()
                    .and_then(spawned_thread_id)
                    .is_some_and(|id| live_spawned.contains(&id))
        }
        _ => false,
    }
}

/// Left out of timelines: Claude's internal deferred-tool loading, and a
/// finished thought with nothing to show (just a blank row).
pub(crate) fn is_noise(item: &loft_protocol::Item) -> bool {
    match &item.body {
        ItemBody::ToolCall { tool, .. } => tool == "ToolSearch",
        ItemBody::Reasoning { text } => {
            text.trim().is_empty() && item.status != ItemStatus::InProgress
        }
        _ => false,
    }
}

/// Recent steps kept visible in the rolling window while a turn runs.
const ROLLING_WINDOW: usize = 3;
/// Minimum older completed steps before folding them into a rollup bar.
const MIN_ROLLUP_STEPS: usize = 2;

enum WorkUnit {
    Step {
        reasoning: Option<usize>,
        tools: Vec<usize>,
    },
    Other(Row),
}

fn is_step_tool(item: &loft_protocol::Item) -> bool {
    matches!(item.body, ItemBody::ToolCall { .. })
        && !is_agent(item)
        && !crate::ask::is_record(item)
        && !crate::view::is_view(item)
        && crate::artifacts::published(item).is_none()
}

fn has_open_approval(model: &ThreadModel, item: &loft_protocol::Item) -> bool {
    model
        .request_for_item(&item.id)
        .is_some_and(|r| r.status == loft_protocol::RequestStatus::Open && !crate::ask::is_form(r))
}

/// Pair each thought with the tool calls it immediately triggers; leave steers,
/// interim notes, subagents, artifacts, views and questions as standalone rows.
fn build_work_units(items: &[loft_protocol::Item], work: &[usize]) -> Vec<WorkUnit> {
    let mut units = Vec::new();
    let mut k = 0;
    while k < work.len() {
        let ix = work[k];
        if matches!(items[ix].body, ItemBody::Reasoning { .. }) {
            k += 1;
            let mut tools = Vec::new();
            while k < work.len() && is_step_tool(&items[work[k]]) {
                tools.push(work[k]);
                k += 1;
            }
            units.push(WorkUnit::Step {
                reasoning: Some(ix),
                tools,
            });
        } else if is_step_tool(&items[ix]) {
            let mut tools = Vec::new();
            while k < work.len() && is_step_tool(&items[work[k]]) {
                tools.push(work[k]);
                k += 1;
            }
            units.push(WorkUnit::Step {
                reasoning: None,
                tools,
            });
        } else if is_agent(&items[ix]) {
            let mut members = Vec::new();
            while k < work.len() && is_agent(&items[work[k]]) {
                members.push(work[k]);
                k += 1;
            }
            units.push(WorkUnit::Other(Row::ToolGroup { members }));
        } else if crate::artifacts::published(&items[ix]).is_some() {
            units.push(WorkUnit::Other(Row::ToolGroup { members: vec![ix] }));
            k += 1;
        } else {
            units.push(WorkUnit::Other(Row::Item(ix)));
            k += 1;
        }
    }
    units
}

fn work_stats(items: &[loft_protocol::Item], work: &[usize], units: &[WorkUnit]) -> WorkStats {
    use loft_protocol::ToolKind;
    let mut stats = WorkStats::default();
    for unit in units {
        match unit {
            WorkUnit::Step { .. } => stats.steps += 1,
            WorkUnit::Other(Row::Item(i))
                if !is_said(&items[*i]) && !crate::view::is_view(&items[*i]) =>
            {
                stats.steps += 1;
            }
            WorkUnit::Other(Row::ToolGroup { .. }) => stats.steps += 1,
            WorkUnit::Other(_) => {}
        }
    }
    for &i in work {
        if crate::ask::is_record(&items[i]) || crate::view::is_view(&items[i]) {
            continue;
        }
        if let ItemBody::ToolCall { tool_kind, .. } = &items[i].body {
            match tool_kind {
                ToolKind::FileRead => stats.reads += 1,
                ToolKind::FileChange => stats.edits += 1,
                ToolKind::Command => stats.commands += 1,
                ToolKind::Search => stats.searches += 1,
                ToolKind::WebFetch => stats.fetches += 1,
                ToolKind::Mcp => stats.mcp += 1,
                ToolKind::Subagent => stats.agents += 1,
                ToolKind::Todo | ToolKind::Other => stats.other += 1,
            }
        }
    }
    stats
}

/// Emit rows for a turn's `work`: paired `WorkStep`s on a timeline rail, with
/// older completed steps folded into a `WorkRollup` while the turn is running.
#[allow(clippy::too_many_arguments)]
fn push_work_rows(
    rows: &mut Vec<Row>,
    items: &[loft_protocol::Item],
    turn_id: &loft_protocol::TurnId,
    units: Vec<WorkUnit>,
    running: bool,
    pending: bool,
    expanded: &HashMap<ItemId, bool>,
    open_approval: impl Fn(usize) -> bool,
) {
    let step_in_progress = |reasoning: Option<usize>, tools: &[usize]| -> bool {
        reasoning.is_some_and(|i| items[i].status == ItemStatus::InProgress)
            || tools
                .iter()
                .any(|&i| items[i].status == ItemStatus::InProgress)
    };
    let step_has_approval = |tools: &[usize]| -> bool { tools.iter().any(|&i| open_approval(i)) };

    let any_in_progress = units.iter().any(|u| match u {
        WorkUnit::Step { reasoning, tools } => step_in_progress(*reasoning, tools),
        WorkUnit::Other(_) => false,
    });
    let last_step_ix = units
        .iter()
        .rposition(|u| matches!(u, WorkUnit::Step { .. }));

    let total_steps = units
        .iter()
        .filter(|u| matches!(u, WorkUnit::Step { .. }))
        .count();
    let keep_from = if running && total_steps >= ROLLING_WINDOW + MIN_ROLLUP_STEPS {
        let mut seen = 0usize;
        let target = total_steps - ROLLING_WINDOW;
        units
            .iter()
            .position(|u| {
                if matches!(u, WorkUnit::Step { .. }) {
                    if seen == target {
                        return true;
                    }
                    seen += 1;
                }
                false
            })
            .unwrap_or(0)
    } else {
        0
    };

    let make_step = |unit_ix: usize, reasoning: Option<usize>, tools: Vec<usize>| -> Row {
        let active = running
            && (step_in_progress(reasoning, &tools)
                || (!any_in_progress && !pending && last_step_ix == Some(unit_ix)));
        Row::WorkStep {
            reasoning,
            tools,
            active,
            first: false,
            last: false,
        }
    };

    let mut work_rows: Vec<Row> = Vec::with_capacity(units.len());
    let mut folded_run: Vec<(usize, Option<usize>, Vec<usize>)> = Vec::new();

    let flush_run = |run: &mut Vec<(usize, Option<usize>, Vec<usize>)>, out: &mut Vec<Row>| {
        if run.is_empty() {
            return;
        }
        if run.len() >= MIN_ROLLUP_STEPS {
            let first_item = run[0]
                .1
                .or_else(|| run[0].2.first().copied())
                .map(|i| items[i].id.0.as_str())
                .unwrap_or("0");
            let key = ItemId(format!("rollup:{}:{first_item}", turn_id.0));
            let is_open = expanded.get(&key).copied().unwrap_or(false);
            let rollup_tools: Vec<usize> = run
                .iter()
                .flat_map(|(_, _, tools)| tools.iter().copied())
                .collect();
            out.push(Row::WorkRollup {
                key,
                steps: run.len(),
                tools: rollup_tools,
                expanded: is_open,
            });
            if is_open {
                for (ix, reasoning, tools) in run.drain(..) {
                    out.push(make_step(ix, reasoning, tools));
                }
            } else {
                run.clear();
            }
        } else {
            for (ix, reasoning, tools) in run.drain(..) {
                out.push(make_step(ix, reasoning, tools));
            }
        }
    };

    for (unit_ix, unit) in units.into_iter().enumerate() {
        match unit {
            WorkUnit::Step { reasoning, tools }
                if unit_ix < keep_from
                    && !step_in_progress(reasoning, &tools)
                    && !step_has_approval(&tools) =>
            {
                folded_run.push((unit_ix, reasoning, tools));
            }
            WorkUnit::Step { reasoning, tools } => {
                flush_run(&mut folded_run, &mut work_rows);
                work_rows.push(make_step(unit_ix, reasoning, tools));
            }
            WorkUnit::Other(row) => {
                flush_run(&mut folded_run, &mut work_rows);
                work_rows.push(row);
            }
        }
    }
    flush_run(&mut folded_run, &mut work_rows);

    for i in 0..work_rows.len() {
        let prev_step = i > 0 && matches!(work_rows[i - 1], Row::WorkStep { .. });
        let next_step = i + 1 < work_rows.len() && matches!(work_rows[i + 1], Row::WorkStep { .. });
        if let Row::WorkStep { first, last, .. } = &mut work_rows[i] {
            *first = !prev_step;
            *last = !next_step;
        }
    }
    rows.extend(work_rows);
}

/// Rows for a list of top-level items: consecutive tool calls fold into
/// one group row; consecutive agents share an agents card.
pub(crate) fn push_runs(rows: &mut Vec<Row>, items: &[loft_protocol::Item], ixs: &[usize]) {
    let is_subagent = |i: usize| is_agent(&items[i]);
    // Questions, plans and views stand on their own, not in a tool group.
    let is_tool = |i: usize| is_step_tool(&items[i]);
    let mut k = 0;
    while k < ixs.len() {
        if is_tool(ixs[k]) {
            let mut members = Vec::new();
            while k < ixs.len() && is_tool(ixs[k]) {
                members.push(ixs[k]);
                k += 1;
            }
            rows.push(Row::ToolGroup { members });
        } else if is_subagent(ixs[k]) {
            let mut members = Vec::new();
            while k < ixs.len() && is_subagent(ixs[k]) {
                members.push(ixs[k]);
                k += 1;
            }
            rows.push(Row::ToolGroup { members });
        } else {
            rows.push(Row::Item(ixs[k]));
            k += 1;
        }
    }
}
