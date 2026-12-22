//! A workspace of another machine as this one keeps it: a copy of everything
//! frontends read ([`WorkspaceData`]), brought up to date by the changes the other
//! machine sends ([`WorkspaceUpdate`]), and read like a workspace of this process.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::rc::Rc;

use code_code_core::debugger::Breakpoints;
use code_code_core::events::{DocumentId, FrontendId, TerminalId, WorkspaceId};
use code_code_core::explorer::Node;
use code_code_core::plugin::RunMenu;
use code_code_core::plugin::view::{PluginTree, TextRunner};
use code_code_core::plugin::remote::{Connection, ThreadTarget};
use code_code_core::terminal::TerminalScreen;
use code_code_core::workspace::{Command, DebugView, Document, Focus, PluginWork, ProjectInfo, RowInfo, RunState, Running, ServerWork, TabList, TerminalTab, WorkspaceState};
use code_code_remote_protocol::text::TextDelta;
use code_code_remote_protocol::{WorkspaceData, WorkspaceUpdate};

use crate::host::Host;

/// A workspace of another machine, as this machine keeps it.
pub struct Replica {
    /// Its id among this engine's workspaces (the other machine has its own).
    id: WorkspaceId,
    /// The machine's name here: as `ssh` names it, after the machines it is reached through.
    machine: String,
    /// The path there of the project it is the workspace of.
    path: PathBuf,
    of: CopyOf,
    /// The connection to the other machine, once there is one.
    host: Option<Rc<Host>>,
    /// Changes when the copy lets go of its attachment. Replies for an earlier
    /// attachment cannot update the copy, even on the same connection.
    generation: u64,
    /// The id the other machine gave the workspace, once attached.
    remote_id: Option<WorkspaceId>,
    /// Who this machine is to the other one, for the changes it makes there.
    frontend: Option<FrontendId>,
    connection: Connection,
    /// File and terminal requests still waiting after the initial grace period.
    slow_opens: usize,
    data: WorkspaceData,
    pub(crate) restore: SavedTabs,
    // Preserve the wire baseline for text deltas even when a tab closes
    // locally before the next update. Only pending gestures need a projection.
    pending_tabs: Vec<(u64, Command)>,
    next_tab: u64,
    baseline: Option<TabList<DocumentId>>,
    closing: Vec<Document>,
    focus: (Focus, u64),
    /// What the terminals showed last, so a tab shows its text again at once.
    screens: HashMap<TerminalId, TerminalScreen>,
    /// How many edits of each document's text this side sent that the other machine
    /// has not answered yet: the document shows unsaved changes meanwhile, whatever
    /// the last update said.
    unanswered_edits: HashMap<DocumentId, usize>,
}

/// Only filenames are persisted here. The serving workspace owns all text.
#[derive(Clone, Default, serde::Serialize, serde::Deserialize)]
pub(crate) struct SavedTabs {
    pub paths: Vec<PathBuf>,
    pub active: Option<PathBuf>,
}

/// Which of its project's workspaces a copy is.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum CopyOf {
    /// The project's own.
    Project,
    /// The one threads of the project's chat work in there, attached as the thread of
    /// the target, one of them; `None` once none works there, so it does not attach again.
    Thread(Option<ThreadTarget>),
}

/// A change an editor of this side made to a document's text, as it travels.
pub(crate) struct TextEdit {
    /// The version of the text the editor changed.
    pub(crate) base: u64,
    pub(crate) delta: TextDelta,
}

impl Replica {
    /// The copy of the workspace `of` the project at `path` on `machine`.
    pub(crate) fn new(machine: &str, path: PathBuf, of: CopyOf) -> Self {
        let data = WorkspaceData { status: format!("Connecting to {machine}..."), ..WorkspaceData::default() };
        Self {
            id: WorkspaceId::next(),
            machine: machine.to_string(),
            path,
            of,
            host: None,
            generation: 0,
            remote_id: None,
            frontend: None,
            connection: Connection::Idle,
            slow_opens: 0,
            pending_tabs: Vec::new(),
            next_tab: 0,
            baseline: None,
            closing: Vec::new(),
            focus: (Focus::Default, 0),
            data,
            restore: SavedTabs::default(),
            screens: HashMap::new(),
            unanswered_edits: HashMap::new(),
        }
    }

    pub fn id(&self) -> WorkspaceId {
        self.id
    }

    /// The path there of the project it is the workspace of.
    pub(crate) fn path(&self) -> &Path {
        &self.path
    }

    /// Which of its project's workspaces it is.
    pub(crate) fn of(&self) -> &CopyOf {
        &self.of
    }

    /// For a thread's workspace: the thread it attaches as from now on.
    pub(crate) fn retarget(&mut self, target: Option<ThreadTarget>) {
        if let CopyOf::Thread(kept) = &mut self.of {
            *kept = target;
        }
    }

    pub fn connection(&self) -> &Connection {
        &self.connection
    }

    /// The connection to the other machine, while it lasts.
    pub fn host(&self) -> Option<&Rc<Host>> {
        self.host.as_ref().filter(|host| !host.has_ended())
    }

    /// The id the other machine gave the workspace, once attached.
    pub(crate) fn remote_id(&self) -> Option<WorkspaceId> {
        self.remote_id
    }

    /// Who this machine's frontends are to the other machine, once connected.
    pub fn frontend(&self) -> Option<FrontendId> {
        self.frontend
    }

    pub(crate) fn generation(&self) -> u64 {
        self.generation
    }

    pub(crate) fn saved_tabs(&self) -> SavedTabs {
        if self.remote_id.is_none() {
            return self.restore.clone();
        }
        self.shown_tabs()
    }

    fn shown_tabs(&self) -> SavedTabs {
        let docs = self.docs();
        SavedTabs {
            paths: docs.iter().filter(|doc| doc.is_on_disk()).map(|doc| doc.path.clone()).collect(),
            active: docs.active().filter(|doc| doc.is_on_disk()).map(|doc| doc.path.clone()),
        }
    }

    /// Keep the last contents visible, but stop routing input through the old attachment.
    pub(crate) fn disconnect(&mut self) {
        self.restore = self.saved_tabs();
        self.generation += 1;
        self.remote_id = None;
        self.frontend = None;
        self.slow_opens = 0;
        self.unanswered_edits.clear();
        self.pending_tabs.clear();
        self.baseline = None;
        self.closing.clear();
        self.host = None;
        self.connection = Connection::Idle;
    }

    /// Keep the remote status intact while the client shows that it is waiting.
    pub(crate) fn open_delayed(&mut self) {
        self.slow_opens += 1;
    }

    pub(crate) fn delayed_open_answered(&mut self) {
        self.slow_opens -= 1;
    }

    /// The other machine attached the workspace, which it knows as `remote_id`;
    /// `frontend` is who this machine is to it. What it sends next is all of the
    /// workspace, as it is now: the copy starts again from nothing, so what closed
    /// while it was away goes. The status stays until the workspace sends its own.
    pub(crate) fn attached(&mut self, remote_id: WorkspaceId, frontend: Option<FrontendId>) {
        self.remote_id = Some(remote_id);
        self.frontend = frontend;
        self.connection = Connection::Online;
        let status = std::mem::take(&mut self.data.status);
        self.data = WorkspaceData { status, ..WorkspaceData::default() };
    }

    /// An editor of this side made the text of document `id` into `text`: the copy
    /// takes it at once, shown unsaved until the other machine answers, and the change
    /// it made is what travels.
    pub(crate) fn edit(&mut self, id: DocumentId, text: String) -> TextEdit {
        let base = self.document(id).map_or(0, |doc| doc.changes().version());
        let delta = TextDelta::between(self.data.text(id).unwrap_or_default(), &text);
        self.data.set_text(id, text);
        *self.unanswered_edits.entry(id).or_default() += 1;
        self.mark_unanswered_edits();
        TextEdit { base, delta }
    }

    /// The other machine answered an edit of document `id`'s text: it took it, or
    /// refused it and sends the whole text again.
    pub(crate) fn edit_answered(&mut self, id: DocumentId) {
        if let Some(count) = self.unanswered_edits.get_mut(&id) {
            *count -= 1;
            if *count == 0 {
                self.unanswered_edits.remove(&id);
            }
        }
    }

    /// Show the documents with unanswered edits unsaved.
    fn mark_unanswered_edits(&mut self) {
        for doc in self.data.docs.iter_mut().filter(|doc| self.unanswered_edits.contains_key(&doc.id())) {
            doc.mark_edited();
        }
    }

    /// While disconnected, keep browsing cached documents. Never discard an
    /// edit without the host's version check. Reconnect uses the resulting list.
    pub(crate) fn offline_gesture(&mut self, command: &mut Command) -> bool {
        if self.remote_id.is_some() || self.docs().is_empty() || self.tab_gesture(command).is_none() {
            return false;
        }
        self.restore = self.shown_tabs();
        self.pending_tabs.clear();
        self.baseline = None;
        self.closing.clear();
        true
    }

    /// Apply a tab gesture before returning to the UI. Use stable IDs both
    /// here and on the wire, including during rapid successive closes.
    pub(crate) fn tab_gesture(&mut self, command: &mut Command) -> Option<u64> {
        let focus = match *command {
            Command::ActivateDocument { ix, focus } => {
                *command = Command::ActivateById { id: self.docs().get(ix)?.id(), focus };
                focus
            }
            Command::OpenFile { ref path, focus } => {
                let id = self.docs().iter().find(|doc| doc.is_on_disk() && doc.path == *path)?.id();
                *command = Command::ActivateById { id, focus };
                focus
            }
            Command::MoveDocument { from, to } => {
                *command = Command::MoveById { id: self.docs().get(from)?.id(), to };
                false
            }
            Command::CloseDocument { id, unsaved } => {
                let doc = self.document(id)?;
                if doc.is_dirty() {
                    doc.check_close(unsaved, self.frontend?).ok()?;
                }
                true
            }
            Command::CloseOthers { .. } => true,
            _ => return None,
        };
        self.next_tab += 1;
        self.restore_baseline();
        self.pending_tabs.push((self.next_tab, command.clone()));
        self.project_tabs();
        if focus {
            let target = self.docs().active().map_or(Focus::Workspace, |doc| Focus::Document(doc.id()));
            self.focus = (target, self.focus.1 + 1);
        }
        Some(self.next_tab)
    }

    pub(crate) fn tab_answered(&mut self, serial: u64, failed: bool) {
        self.restore_baseline();
        self.pending_tabs.retain(|(n, _)| *n != serial);
        self.project_tabs();
        if failed && self.pending_tabs.is_empty() && let Some(doc) = self.docs().active() {
            self.focus = (Focus::Document(doc.id()), self.focus.1 + 1);
        }
    }

    /// Move the buffers back into wire order to take an update. This keeps
    /// switching and closing cheap even when the editors contain large files.
    fn restore_baseline(&mut self) {
        let Some(order) = self.baseline.take() else {
            return;
        };
        let mut pool: HashMap<_, _> = std::mem::take(&mut self.data.docs).into_items()
            .chain(self.closing.drain(..)).map(|doc| (doc.id(), doc)).collect();
        self.data.docs = order.map(|id| pool.remove(id).expect("pending tab buffer"));
    }

    fn project_tabs(&mut self) {
        if self.pending_tabs.is_empty() {
            return;
        }
        let tabs = &mut self.data.docs;
        self.baseline = Some(tabs.map(Document::id));
        for (_, gesture) in &self.pending_tabs {
            match *gesture {
                Command::CloseDocument { id, unsaved } => {
                    if let Some(ix) = tabs.position(|doc| doc.id() == id
                        && (!doc.is_dirty() || self.frontend.is_some_and(|origin| doc.check_close(unsaved, origin).is_ok()))) {
                        self.closing.push(tabs.remove(ix).unwrap());
                    }
                }
                Command::CloseOthers { id } => {
                    for ix in (0..tabs.len()).rev() {
                        if tabs[ix].id() != id && !tabs[ix].is_dirty() {
                            self.closing.push(tabs.remove(ix).unwrap());
                        }
                    }
                    if let Some(ix) = tabs.position(|doc| doc.id() == id) {
                        tabs.activate(ix);
                    }
                }
                Command::ActivateById { id, .. } => {
                    if let Some(ix) = tabs.position(|doc| doc.id() == id) {
                        tabs.activate(ix);
                    }
                }
                Command::MoveById { id, to } => {
                    if let Some(ix) = tabs.position(|doc| doc.id() == id) {
                        tabs.move_item(ix, to);
                    }
                }
                _ => unreachable!(),
            }
        }
    }

    /// Take what changed there; fails when the copy can no longer be trusted.
    pub(crate) fn apply(&mut self, update: WorkspaceUpdate) -> anyhow::Result<()> {
        self.restore_baseline();
        let previous = self.data.focus;
        self.data.apply(update)?;
        self.mark_unanswered_edits();
        self.project_tabs();
        if previous != self.data.focus {
            let focus = self.data.focus.0;
            if !matches!(focus, Focus::Document(_)) || self.pending_tabs.is_empty() {
                self.focus = (focus, self.focus.1 + 1);
            }
        }
        for (id, screen) in &self.data.screens {
            self.screens.insert(*id, screen.clone());
        }
        let open: Vec<TerminalId> = self.data.terminals.iter().map(|tab| tab.id).collect();
        self.screens.retain(|id, _| open.contains(id));
        Ok(())
    }

    /// Whether it has to connect (again) to be shown: it never did, or the connection ended.
    pub(crate) fn needs_connection(&self) -> bool {
        self.host().is_none() || matches!(self.connection, Connection::Offline(_))
    }

    /// Connecting again: say so where the status shows.
    pub(crate) fn reconnect(&mut self, host: Rc<Host>) {
        self.disconnect();
        self.host = Some(host);
        self.data.status = format!("Connecting to {}...", self.machine);
        self.connection = Connection::Connecting;
    }

    /// The connection is gone: say so where the status shows.
    pub(crate) fn go_offline(&mut self, reason: String) {
        self.disconnect();
        self.data.status = format!("Disconnected from {}: {reason}", self.machine);
        self.connection = Connection::Offline(reason);
    }
}

impl WorkspaceState for Replica {
    fn project_info(&self) -> Option<&ProjectInfo> {
        self.data.project_info.as_ref()
    }

    fn status(&self) -> &str {
        if self.slow_opens > 0 {
            "Waiting for the remote workspace..."
        } else {
            &self.data.status
        }
    }

    fn branch(&self) -> Option<&str> {
        self.data.branch.as_deref()
    }

    fn explorer(&self) -> Option<&Node> {
        self.data.explorer.as_ref()
    }

    fn explorer_revision(&self) -> u64 {
        self.data.explorer_revision
    }

    fn docs(&self) -> &TabList<Document> {
        &self.data.docs
    }

    fn goes_to_definitions(&self, id: DocumentId) -> bool {
        self.data.definitions.contains(&id)
    }

    fn references_revision(&self) -> u64 {
        self.data.references_revision
    }

    fn server_work(&self) -> Option<ServerWork> {
        self.data.server_work.clone()
    }

    fn terminal_tabs(&self) -> TabList<TerminalTab> {
        self.data.terminals.clone()
    }

    fn terminal_screen(&self, id: TerminalId) -> Option<TerminalScreen> {
        self.screens.get(&id).cloned()
    }

    fn bottom_panel_visible(&self) -> bool {
        self.data.bottom_panel_visible
    }

    fn debug_tab_shown(&self) -> bool {
        self.data.debug_tab_shown
    }

    fn run_menu(&self) -> Option<RunMenu> {
        self.data.run_menu.clone()
    }

    fn run_state(&self) -> RunState {
        self.data.run_state
    }

    fn last_build_counts(&self) -> (usize, usize) {
        self.data.build_counts
    }

    fn is_debugging(&self) -> bool {
        self.data.debugging
    }

    fn is_paused(&self) -> bool {
        self.data.paused
    }

    fn debug_view(&self) -> &DebugView {
        &self.data.debug_view
    }

    fn breakpoints(&self) -> &Breakpoints {
        &self.data.breakpoints
    }

    fn current_statement(&self) -> Option<(&Path, usize)> {
        self.data.current_statement.as_ref().map(|(path, row)| (path.as_path(), *row))
    }

    fn marks_revision(&self) -> u64 {
        self.data.marks_revision
    }

    fn focus_request(&self) -> (Focus, u64) {
        self.focus
    }

    fn reveal_request(&self) -> (Option<&Path>, u64) {
        (self.data.reveal.0.as_deref(), self.data.reveal.1)
    }

    fn emphasized_rows(&self) -> Vec<String> {
        self.data.emphasized_rows.clone()
    }

    fn discovered(&self, row: &str) -> &[code_code_core::plugin::DiscoveredProject] {
        self.data.rows.get(row).map(|info| info.projects.as_slice()).unwrap_or_default()
    }

    fn row_info(&self, row: &str) -> RowInfo {
        self.data.rows.get(row).cloned().unwrap_or_default()
    }

    fn plugin_tree(&self) -> Option<&PluginTree> {
        self.data.plugin_tree.as_ref()
    }

    fn has_terminals(&self) -> bool {
        self.data.has_terminals
    }

    fn text_runner(&self) -> Option<TextRunner> {
        self.data.text_runner.clone()
    }

    fn running(&self) -> Option<&Running> {
        self.data.running.as_ref()
    }

    fn plugin_work(&self) -> &PluginWork {
        &self.data.plugin_work
    }
}

#[cfg(test)]
mod tests {
    use std::collections::HashSet;

    use code_code_core::events::{FrontendId, WorkspaceId};
    use code_code_core::workspace::WorkspaceState as _;
    use code_code_remote_protocol::WorkspaceData;
    use serde_json::json;

    use super::{CopyOf, Replica};

    /// A copy of a workspace of another machine with one file open, attached.
    fn one_open_file() -> Replica {
        let mut copy = Replica::new("remote", "/project".into(), CopyOf::Project);
        copy.attached(WorkspaceId::next(), Some(FrontendId::next()));
        let docs = json!({
            "items": [{
                "id": 42, "path": "/project/main.rs", "title": "main.rs",
                "content": { "Text": { "format": { "bom": false, "crlf": false } } },
                "dirty": false, "cursor": { "line": 0, "character": 0 },
                "changes": { "last": [0, "Engine"], "previous_other": null },
                "cursor_revision": 0
            }],
            "active": 0
        });
        copy.data.docs = serde_json::from_value(docs).unwrap();
        copy
    }

    #[test]
    fn an_edit_shows_unsaved_until_the_other_machine_answers_it() {
        let mut copy = one_open_file();
        let id = copy.docs()[0].id();
        copy.edit(id, "first edit".to_string());
        assert_eq!(copy.docs()[0].text(), Some("first edit"));
        assert!(copy.docs()[0].is_dirty(), "closing would not ask to save");
        let saved_there = WorkspaceData { docs: one_open_file().data.docs, ..WorkspaceData::default() };
        let update = || saved_there.update_from(&WorkspaceData::default(), &HashSet::new());
        copy.apply(update()).unwrap();
        assert!(copy.docs()[0].is_dirty(), "an update sent before the edit arrived made it look saved");
        copy.edit_answered(id);
        copy.apply(update()).unwrap();
        assert!(!copy.docs()[0].is_dirty());
    }

    #[test]
    fn closing_offline_changes_the_restore_list_and_protects_unsaved_text() {
        use code_code_core::workspace::{Command, Unsaved};
        let mut copy = one_open_file();
        let id = copy.docs()[0].id();
        copy.go_offline("offline".into());
        assert!(copy.offline_gesture(&mut Command::CloseDocument { id, unsaved: Unsaved::Keep }));
        assert!(copy.saved_tabs().paths.is_empty());
        assert!(copy.docs().is_empty());

        let mut dirty = one_open_file();
        dirty.edit(id, "local".into());
        dirty.go_offline("offline".into());
        assert!(!dirty.offline_gesture(&mut Command::CloseDocument { id, unsaved: Unsaved::Discard { version: 0 } }));
        assert_eq!(dirty.document(id).unwrap().text(), Some("local"));
    }

    #[test]
    fn attaching_again_drops_what_closed_while_away() {
        let mut copy = one_open_file();
        copy.open_delayed();
        copy.go_offline("connection ended".into());
        assert!(copy.status().contains("connection ended"));
        assert_eq!(copy.remote_id(), None);
        assert_eq!(copy.frontend(), None);
        let now = WorkspaceData { status: "Ready".into(), ..WorkspaceData::default() };
        copy.attached(WorkspaceId::next(), Some(FrontendId::next()));
        copy.apply(now.update_from(&WorkspaceData::default(), &HashSet::new())).unwrap();
        assert_eq!(copy.status(), "Ready");
        assert!(copy.docs().is_empty(), "the document closed there is still shown");
    }
}
