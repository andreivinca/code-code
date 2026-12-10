//! What the engine tells its frontends. Events are queued, never delivered while
//! the engine is changing: a frontend reads them from its [`Events::subscribe`]
//! receiver and then reads the state they name again.

use std::cell::RefCell;
use std::rc::Rc;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

use serde::{Deserialize, Serialize};
use smol::channel::{Receiver, Sender, unbounded};

/// Turns clipboard text into the bytes a terminal program asked for.
pub type ClipboardFormat = Arc<dyn Fn(&str) -> String + Send + Sync>;

/// A new id, unique among all ids the engine hands out.
fn next_id() -> u64 {
    static NEXT: AtomicU64 = AtomicU64::new(1);
    NEXT.fetch_add(1, Ordering::Relaxed)
}

/// Identifies a workspace for as long as it is loaded.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct WorkspaceId(u64);

/// Identifies an open document for as long as it is open, whatever tabs move or close.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct DocumentId(u64);

/// Identifies a terminal for as long as it is open.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct TerminalId(u64);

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
}

impl TerminalId {
    pub(crate) fn next() -> Self {
        Self(next_id())
    }

    pub fn as_u64(self) -> u64 {
        self.0
    }
}

#[derive(Clone)]
pub enum Event {
    /// The list of projects, the one shown, or what the list says about one changed.
    ProjectsChanged,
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
