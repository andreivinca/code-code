//! A workspace of this machine that a client shows: what the client has of it, and
//! what it is sent as the workspace changes.

use std::collections::HashSet;

use code_code_core::events::{DocumentId, FrontendId, TerminalId};
use code_code_core::runtime::{Model, WeakModel};
use code_code_core::terminal::TerminalScreen;
use code_code_core::workspace::{Reply, TextSource, Workspace};
use code_code_remote_protocol::text::TextDelta;
use code_code_remote_protocol::{RowInfos, WorkspaceData, WorkspaceUpdate, shown_screens};

/// A workspace a client shows, and what it was sent of it.
pub(super) struct Attached {
    workspace: WeakModel<Workspace>,
    frontend: Option<FrontendId>,
    /// How many times the client attached it and has not detached it since: it is sent
    /// once, whichever of the client's copies take it.
    references: usize,
    /// What the client has: what it was sent, and its own edits.
    sent: WorkspaceData,
    /// Documents whose whole text goes with the next update.
    resend: HashSet<DocumentId>,
    /// Whether anything changed since the last update.
    changed: bool,
    /// Whether a terminal's screen changed since the last update.
    screen_changed: bool,
    /// Whether the last update could not be sent, so the client shows the workspace
    /// as it was before.
    behind: bool,
    /// What the plugin says about the explorer's rows, read again only when it may
    /// have changed.
    rows: RowInfos,
}

/// What changed in a workspace since its client was last sent it, not sent yet.
pub(super) struct Unsent {
    pub update: WorkspaceUpdate,
    /// What the client has once the update is sent.
    pub now: Captured,
}

/// What was copied out of a workspace for an update.
pub(super) enum Captured {
    /// All of it.
    Workspace(Box<WorkspaceData>),
    /// Only the screens of the terminals shown: nothing else changed.
    Screens(Vec<(TerminalId, TerminalScreen)>),
}

/// Why a request fails when its workspace is not attached, or its project was closed.
pub(super) fn project_closed() -> anyhow::Error {
    anyhow::anyhow!("The project was closed")
}

impl Attached {
    /// `workspace`, of which the client has nothing yet.
    pub(super) fn new(workspace: &Model<Workspace>, frontend: Option<FrontendId>) -> Self {
        if let Some(id) = frontend {
            workspace.update(|w| w.attach_editors(id));
        }
        Self { frontend, workspace: workspace.downgrade(), references: 1, sent: WorkspaceData::default(), resend: HashSet::new(), changed: true, screen_changed: false, behind: false, rows: RowInfos::default() }
    }

    /// The client attached it once more, for a copy of its own that has nothing of it
    /// yet: the next update is all of it, which every copy can take.
    pub(super) fn attach_again(&mut self) {
        self.references += 1;
        self.sent = WorkspaceData::default();
        self.resend.clear();
        self.changed = true;
    }

    /// The client detached it once: whether it still shows it.
    pub(super) fn detach(&mut self) -> bool {
        self.references = self.references.saturating_sub(1);
        self.references > 0
    }

    /// The workspace, while its project is open.
    pub(super) fn workspace(&self) -> Option<Model<Workspace>> {
        self.workspace.upgrade()
    }

    /// Something changed in the workspace: the next update says what.
    pub(super) fn mark_changed(&mut self) {
        self.changed = true;
    }

    /// Only a terminal's screen changed: the next update copies no more than that.
    pub(super) fn mark_screen_changed(&mut self) {
        self.screen_changed = true;
    }

    /// What changed in the workspace since the client was last sent it, if anything
    /// did. The client has it once it is sent: [`Self::sent`] says so.
    pub(super) fn take_update(&mut self) -> Option<Unsent> {
        if !self.changed && !self.screen_changed {
            return None;
        }
        let workspace = self.workspace.upgrade()?;
        let whole = std::mem::take(&mut self.changed);
        self.screen_changed = false;
        let (update, now) = if whole {
            let now = WorkspaceData::capture(&workspace.read(), &mut self.rows, self.frontend);
            (now.update_from(&self.sent, &self.resend), Captured::Workspace(Box::new(now)))
        } else {
            let screens = shown_screens(&workspace.read());
            (WorkspaceUpdate::of_screens(&self.sent.screens, &screens), Captured::Screens(screens))
        };
        if update.is_empty() {
            self.sent(now);
            return None;
        }
        Some(Unsent { update, now })
    }

    /// The client was sent the update that brings it to `now`.
    pub(super) fn sent(&mut self, now: Captured) {
        match now {
            Captured::Workspace(data) => {
                self.resend.clear();
                self.sent = *data;
            }
            Captured::Screens(screens) => self.sent.screens = screens,
        }
        self.behind = false;
    }

    /// An update could not be sent, so the client keeps what it has until one can.
    /// Whether that is new: the client is told once, not with every change.
    pub(super) fn fell_behind(&mut self) -> bool {
        !std::mem::replace(&mut self.behind, true)
    }

    /// Change a document's text as the client's editor did, unless someone else
    /// changed it since the version the client changed: then the client gets the
    /// whole text again.
    pub(super) fn edit(&mut self, frontend: FrontendId, id: DocumentId, base: u64, delta: TextDelta) -> anyhow::Result<Reply> {
        let model = self.workspace.upgrade().ok_or_else(project_closed)?;
        let source = TextSource::Frontend(frontend);
        let edited = model.read().editor_buffer(self.frontend, id).map(|doc| {
            anyhow::ensure!(!doc.changes().changed_by_others_since(base, source), "The text changed there meanwhile; the change was not made");
            let mut text = doc.text().ok_or_else(|| anyhow::anyhow!("Not a text document"))?.to_string();
            delta.apply(&mut text)?;
            Ok(text)
        });
        match edited {
            Some(Ok(text)) => {
                self.sent.set_text(id, text.clone());
                model.update(|w| w.set_document_text(id, text, frontend));
                Ok(Reply::Done)
            }
            Some(Err(error)) => {
                self.resend.insert(id);
                self.changed = true;
                Err(error)
            }
            None => anyhow::bail!("The document was closed"),
        }
    }
}

impl Drop for Attached {
    fn drop(&mut self) {
        if let Some(id) = self.frontend {
            let _ = self.workspace.update(|w| w.detach_editors(id));
        }
    }
}
