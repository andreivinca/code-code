//! What the engine tells its frontends. Events are queued, never delivered while
//! the engine is changing: a frontend reads them from its [`Events::subscribe`]
//! receiver and then reads the state they name again.

use std::cell::RefCell;
use std::fmt;
use std::rc::Rc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, LazyLock};
use std::time::{SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};
use smol::channel::{Receiver, Sender, bounded, unbounded};

use crate::plugin::remote::Dismissal;

/// Turns clipboard text into the bytes a terminal program asked for.
pub type ClipboardFormat = Arc<dyn Fn(&str) -> String + Send + Sync>;

/// A new id, unique among all ids the engine hands out. The first is the second the
/// engine started in: a client that outlives the engine of another machine must not take
/// a document of the one started after it for one it has open.
fn next_id() -> u64 {
    static NEXT: LazyLock<AtomicU64> = LazyLock::new(|| {
        let started = SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default();
        AtomicU64::new(started.as_secs().max(1))
    });
    NEXT.fetch_add(1, Ordering::Relaxed)
}

/// Identifies a workspace for as long as it is loaded.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct WorkspaceId(u64);

/// Identifies an open document for as long as it is open, whatever tabs move or close.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub struct DocumentId(u64);

/// Identifies a terminal for as long as it is open.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct TerminalId(u64);

/// Identifies a test run, also once it ended; one asked for later is greater.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub struct TestRunId(u64);

/// Identifies a frontend of the engine: a window, or a window of another machine
/// connected to it. Changes it makes say it was the one.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct FrontendId(u64);

impl FrontendId {
    pub fn next() -> Self {
        Self(next_id())
    }
}

impl WorkspaceId {
    pub fn next() -> Self {
        Self(next_id())
    }
}

impl DocumentId {
    pub(crate) fn next() -> Self {
        Self(next_id())
    }

    pub fn as_u64(self) -> u64 {
        self.0
    }
}

impl TerminalId {
    pub(crate) fn next() -> Self {
        Self(next_id())
    }

    pub fn as_u64(self) -> u64 {
        self.0
    }
}

impl TestRunId {
    pub fn next() -> Self {
        Self(next_id())
    }
}

/// As people and agents name it.
impl fmt::Display for TestRunId {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        self.0.fmt(f)
    }
}

#[derive(Clone)]
pub enum Event {
    /// The list of projects, the one shown, or what the list says about one changed.
    ProjectsChanged,
    /// Another machine said how busy it is now, or a refresh of that started or ended ([`RemoteMachine::load`](crate::plugin::remote::RemoteMachine::load)).
    MachineLoadChanged,
    /// Who connects to this machine, or to another one that says it, changed
    /// ([`Ide::callers`](crate::Ide::callers), [`RemoteMachine::callers`](crate::plugin::remote::RemoteMachine::callers)).
    CallersChanged,
    /// This machine, or another one that says it, became a test machine, or no longer is one
    /// ([`Ide::is_test_machine`](crate::Ide::is_test_machine)).
    TestMachinesChanged,
    /// The connection of client `frontend` is to end, for what `dismissal` says.
    ClientDismissed { frontend: FrontendId, dismissal: Dismissal },
    /// Something a workspace holds changed; its frontends read it again.
    WorkspaceChanged(WorkspaceId),
    /// Files of a workspace's project changed on disk; `structure` says files were
    /// created, removed or renamed (a new scan follows).
    DiskChanged { workspace: WorkspaceId, structure: bool },
    /// A terminal has new output, or its process ended.
    TerminalChanged { workspace: WorkspaceId, terminal: TerminalId },
    /// An app that started asks for this page to be opened in the browser.
    OpenUrl(String),
    /// A program in a terminal put this text on the clipboard.
    CopyToClipboard(String),
    /// A program in a terminal asks for the clipboard's text, in `format`.
    PasteRequested { workspace: WorkspaceId, terminal: TerminalId, format: ClipboardFormat },
    /// A plugin asks the user something only they can answer (a password).
    Ask(Question),
    /// Something failed that the user should know of; a window shows it until it is
    /// dismissed. `workspace` is the one it failed in, if any.
    Error { workspace: Option<WorkspaceId>, title: String, message: String },
    /// Someone asked this code-code to end (`code-code stop`), nothing being unsaved or
    /// to be thrown away: whoever runs the engine shuts it down.
    StopRequested,
}

/// A question only the user can answer, asked by a plugin. A frontend that can
/// ask shows it and answers; one that cannot answers `None`. Only the first
/// answer counts.
#[derive(Clone)]
pub struct Question {
    /// Who asks ("ssh me@machine").
    pub title: String,
    /// What it asks, as the asker put it ("me@machine's password:").
    pub prompt: String,
    /// Whether the answer is a secret: typed hidden, never shown or kept.
    pub secret: bool,
    answer: Sender<Option<String>>,
}

impl Question {
    /// The question, and where its answer arrives.
    pub fn new(title: impl Into<String>, prompt: impl Into<String>, secret: bool) -> (Self, Receiver<Option<String>>) {
        let (answer, answered) = bounded(1);
        (Self { title: title.into(), prompt: prompt.into(), secret, answer }, answered)
    }

    /// Answer the question; `None` declines it.
    pub fn answer(&self, answer: Option<String>) {
        let _ = self.answer.try_send(answer);
        self.answer.close();
    }
}

/// Where the engine sends its events: every frontend subscribed.
#[derive(Clone, Default)]
pub struct Events(Rc<RefCell<Vec<Sender<Event>>>>);

impl Events {
    /// A receiver of every event from now on.
    pub fn subscribe(&self) -> Receiver<Event> {
        let (sender, receiver) = unbounded();
        self.0.borrow_mut().push(sender);
        receiver
    }

    pub fn emit(&self, event: Event) {
        self.0.borrow_mut().retain(|subscriber| subscriber.try_send(event.clone()).is_ok());
    }
}
