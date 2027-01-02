//! A workspace of another machine as this one keeps it: a copy of everything
//! frontends read ([`WorkspaceData`]), brought up to date by the changes the other
//! machine sends ([`WorkspaceUpdate`]), and read like a workspace of this process.

mod tabs;

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::rc::Rc;

use code_code_core::debugger::Breakpoints;
use code_code_core::events::{DocumentId, FrontendId, TerminalId, WorkspaceId};
use code_code_core::explorer::Node;
use code_code_core::machine_name::label;
use code_code_core::plugin::RunMenu;
use code_code_core::plugin::view::{PluginTree, TextRunner};
use code_code_core::plugin::remote::{Connection, ThreadTarget};
use code_code_core::state::AddedTestCommands;
use code_code_core::terminal::TerminalScreen;
use code_code_core::workspace::{Command, Content, DebugView, Document, FileView, Focus, PluginWork, ProjectInfo, RowInfo, RunState, Running, ServerWork, TabList, TerminalTab, TestRunSummary, TestSearchStatus, TextSource, WorkspaceState};
use code_code_remote_protocol::text::TextDelta;
use code_code_remote_protocol::{WorkspaceData, WorkspaceUpdate};
use smol::channel::{Receiver, Sender, bounded};

use crate::host::Host;
use tabs::TabGestures;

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
    /// Who it was when the copy was last attached.
    last_frontend: Option<FrontendId>,
    connection: Connection,
    /// Whether the connection ended under the copy, so that it is to attach again.
    lost: bool,
    /// File, save and terminal requests still waiting after the initial grace period.
    slow_requests: usize,
    data: WorkspaceData,
    /// The workspace of a new attachment, until the copy shows it.
    arriving: Option<Arriving>,
    pub(crate) restore: SavedTabs,
    tabs: TabGestures,
    focus: (Focus, u64),
    /// What the terminals showed last, so a tab shows its text again at once.
    screens: HashMap<TerminalId, TerminalScreen>,
    /// How many edits of each document's text this side sent that the other machine
    /// has not answered yet: the document shows unsaved changes meanwhile, whatever
    /// the last update said.
    unanswered_edits: HashMap<DocumentId, usize>,
    /// The text each document this side changed had before it got unsaved changes.
    saved_texts: HashMap<DocumentId, String>,
    /// Closed once the other machine closed the workspace for good: what waits for that
    /// ([`Self::over`]) waits on it.
    ending: Sender<()>,
    over: Receiver<()>,
}

/// A workspace the other machine attached the copy to, as it sends it. The copy goes on
/// showing what it had until what was open in it is open there again.
struct Arriving {
    remote_id: WorkspaceId,
    frontend: Option<FrontendId>,
    data: WorkspaceData,
    /// Closed once the copy shows the workspace, or lets go of it.
    _arrives: Sender<()>,
    arrived: Receiver<()>,
}

/// What a copy had unsaved that the other machine does not have when it attaches again.
#[derive(Default)]
pub(crate) struct Unsaved {
    /// The texts its documents are to have there.
    pub(crate) texts: Vec<(DocumentId, String)>,
    /// The titles of the documents that changed there meanwhile, whose text stays as it
    /// is there.
    pub(crate) refused: Vec<String>,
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
        let data = WorkspaceData { status: format!("Connecting to {}...", label(machine)), ..WorkspaceData::default() };
        let (ending, over) = bounded(1);
        Self {
            id: WorkspaceId::next(),
            machine: machine.to_string(),
            path,
            of,
            host: None,
            generation: 0,
            remote_id: None,
            frontend: None,
            last_frontend: None,
            connection: Connection::Idle,
            lost: false,
            slow_requests: 0,
            tabs: TabGestures::default(),
            focus: (Focus::Default, 0),
            data,
            arriving: None,
            restore: SavedTabs::default(),
            screens: HashMap::new(),
            unanswered_edits: HashMap::new(),
            saved_texts: HashMap::new(),
            ending,
            over,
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

    /// The id the other machine gave the workspace the copy shows, while attached.
    pub(crate) fn remote_id(&self) -> Option<WorkspaceId> {
        self.remote_id
    }

    /// The id of the workspace the copy is attached to there, shown yet or not.
    pub(crate) fn attached_to(&self) -> Option<WorkspaceId> {
        self.arriving.as_ref().map(|arriving| arriving.remote_id).or(self.remote_id)
    }

    /// Closed once the copy shows the workspace it was attached to, or lets go of it;
    /// `None` when it waits for none.
    pub(crate) fn arrival(&self) -> Option<Receiver<()>> {
        self.arriving.as_ref().map(|arriving| arriving.arrived.clone())
    }

    /// The generation the copy is in since the connection ended under it; `None` when it
    /// did not, or something else was done with the copy since.
    pub(crate) fn lost_in(&self) -> Option<u64> {
        self.lost.then_some(self.generation)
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
        self.arriving = None;
        self.last_frontend = self.frontend.take().or(self.last_frontend);
        self.lost = false;
        self.slow_requests = 0;
        self.unanswered_edits.clear();
        self.tabs.clear();
        self.host = None;
        self.connection = Connection::Idle;
    }

    /// Keep the remote status intact while the client shows that it is waiting.
    pub(crate) fn request_delayed(&mut self) {
        self.slow_requests += 1;
    }

    pub(crate) fn delayed_request_answered(&mut self) {
        self.slow_requests -= 1;
    }

    /// The other machine attached the workspace, which it knows as `remote_id`;
    /// `frontend` is who this machine is to it. What it sends next is all of the
    /// workspace, as it is now, which the copy shows from [`Self::show_arrived`] on.
    /// The status stays until the workspace sends its own.
    pub(crate) fn attached(&mut self, remote_id: WorkspaceId, frontend: Option<FrontendId>) {
        let data = WorkspaceData { status: self.data.status.clone(), ..WorkspaceData::default() };
        let (arrives, arrived) = bounded(1);
        self.arriving = Some(Arriving { remote_id, frontend, data, _arrives: arrives, arrived });
    }

    /// What opens there again what is open in the copy: its files, their git changes, and
    /// its texts that are never saved, which the other machine dropped when the connection
    /// ended. The tab shown opens last, which shows it there too.
    pub(crate) fn reopening(&self) -> Vec<Command> {
        let SavedTabs { paths, active } = self.restore.clone();
        let files = (!paths.is_empty()).then_some(Command::RestoreFiles { paths, active });
        let docs = self.docs();
        let shown = docs.active().map(Document::id);
        let (shown, others): (Vec<_>, Vec<_>) = docs.iter().partition(|doc| Some(doc.id()) == shown);
        let tabs = others.into_iter().chain(shown).filter_map(|doc| match doc.content() {
            Content::Diff { change, root, .. } => Some(Command::OpenDiff { change: change.clone(), root: root.clone() }),
            Content::Text { text, .. } if doc.is_scratch() => {
                Some(Command::NewText { text: text.clone(), context: doc.context().map(str::to_string), run: false })
            }
            Content::Text { .. } | Content::View(_) | Content::Image | Content::Test(_) | Content::TestOutput(_) => None,
        });
        files.into_iter().chain(tabs).collect()
    }

    /// What shows the files of the workspace that arrives, open there again, as the copy
    /// shows them: rendered, or their source.
    pub(crate) fn views_there(&self) -> Vec<Command> {
        let Some(arriving) = &self.arriving else {
            return Vec::new();
        };
        let files = arriving.data.docs.iter().filter(|doc| doc.is_on_disk());
        files
            .filter_map(|now| {
                let shown: FileView = self.docs().iter().find(|doc| doc.is_on_disk() && doc.path == now.path)?.file_view()?;
                (now.file_view() != Some(shown)).then(|| Command::SetFileView { id: now.id(), view: shown })
            })
            .collect()
    }

    /// Show the workspace the copy was attached to in place of what it had, so what
    /// closed while it was away goes. What it had unsaved is for the caller to send.
    pub(crate) fn show_arrived(&mut self) -> Unsaved {
        let Some(Arriving { remote_id, frontend, data, .. }) = self.arriving.take() else {
            return Unsaved::default();
        };
        let before = std::mem::replace(&mut self.data, data);
        self.remote_id = Some(remote_id);
        self.frontend = frontend;
        self.connection = Connection::Online;
        self.restore = SavedTabs::default();
        self.keep_screens();
        let unsaved = self.unsaved_in(&before);
        self.forget_saved_texts();
        unsaved
    }

    /// What was unsaved in the files of `before`, what the copy showed until now, that
    /// the other machine does not have.
    fn unsaved_in(&self, before: &WorkspaceData) -> Unsaved {
        let mut unsaved = Unsaved::default();
        for doc in before.docs.iter().filter(|doc| doc.is_on_disk() && doc.is_dirty()) {
            let Some(text) = doc.text() else {
                continue;
            };
            match self.docs().iter().find(|now| now.is_on_disk() && now.path == doc.path) {
                Some(now) if now.text() == Some(text) => {}
                Some(now) if self.is_as_left(doc, now) => unsaved.texts.push((now.id(), text.to_string())),
                _ => unsaved.refused.push(doc.title.clone()),
            }
        }
        unsaved
    }

    /// Whether nobody else changed the text of the document `before` while the copy was
    /// away: `now`, as the other machine has it, is as it last said, or as this side last
    /// changed it; or it was opened again since, by a code-code started again, with the
    /// text it had before this side changed it.
    fn is_as_left(&self, before: &Document, now: &Document) -> bool {
        let untouched = now.id() == before.id() && now.changes() == before.changes();
        let ours = self.last_frontend.is_some_and(|frontend| now.changes().source() == TextSource::Frontend(frontend));
        untouched || ours || now.text() == self.saved_texts.get(&before.id()).map(String::as_str)
    }

    /// The documents of the copy can no longer be trusted: the next attachment starts
    /// from what the other machine has of them.
    pub(crate) fn discard_documents(&mut self) {
        self.data.docs = TabList::default();
    }

    /// An editor of this side made the text of document `id` into `text`: the copy
    /// takes it at once, shown unsaved until the other machine answers, and the change
    /// it made is what travels.
    pub(crate) fn edit(&mut self, id: DocumentId, text: String) -> TextEdit {
        let base = self.document(id).map_or(0, |doc| doc.changes().version());
        let delta = TextDelta::between(self.data.text(id).unwrap_or_default(), &text);
        self.take_text(id, text);
        *self.unanswered_edits.entry(id).or_default() += 1;
        TextEdit { base, delta }
    }

    /// Give document `id` the `text` an editor of this side made, shown unsaved.
    fn take_text(&mut self, id: DocumentId, text: String) {
        let Some(doc) = self.data.docs.iter_mut().find(|doc| doc.id() == id) else {
            return;
        };
        let was_dirty = doc.is_dirty();
        let Some(shown) = doc.text_mut() else {
            return;
        };
        let before = std::mem::replace(shown, text);
        doc.mark_edited();
        if !was_dirty {
            self.saved_texts.insert(id, before);
        }
    }

    /// Forget what the documents without unsaved changes had before.
    fn forget_saved_texts(&mut self) {
        let docs = &self.data.docs;
        self.saved_texts.retain(|id, _| docs.iter().any(|doc| doc.id() == *id && doc.is_dirty()));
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

    /// While disconnected, keep browsing and editing cached documents. Never discard an
    /// edit without the host's version check. Reconnect uses the resulting list and texts.
    pub(crate) fn offline_gesture(&mut self, command: &mut Command) -> bool {
        if self.remote_id.is_some() || self.docs().is_empty() {
            return false;
        }
        if let Command::SetDocumentText { id, text } = command {
            self.take_text(*id, std::mem::take(text));
            return true;
        }
        if self.tab_gesture(command).is_none() {
            return false;
        }
        self.restore = self.shown_tabs();
        self.tabs.clear();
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
        let serial = self.in_wire_order(|copy| copy.tabs.add(command.clone()));
        if focus {
            let target = self.docs().active().map_or(Focus::Workspace, |doc| Focus::Document(doc.id()));
            self.focus = (target, self.focus.1 + 1);
        }
        Some(serial)
    }

    pub(crate) fn tab_answered(&mut self, serial: u64, failed: bool) {
        self.in_wire_order(|copy| copy.tabs.answered(serial));
        if failed && self.tabs.is_empty() && let Some(doc) = self.docs().active() {
            self.focus = (Focus::Document(doc.id()), self.focus.1 + 1);
        }
    }

    /// Do `change` to the documents as the other machine sent them, and show this side's
    /// unanswered gestures on them again after, also when it failed.
    fn in_wire_order<T>(&mut self, change: impl FnOnce(&mut Self) -> T) -> T {
        self.tabs.take_back(&mut self.data.docs);
        let done = change(self);
        self.tabs.show(&mut self.data.docs, self.frontend);
        done
    }

    /// Take what changed there; fails when the copy can no longer be trusted.
    pub(crate) fn apply(&mut self, update: WorkspaceUpdate) -> anyhow::Result<()> {
        if let Some(arriving) = &mut self.arriving {
            return arriving.data.apply(update);
        }
        let previous = self.data.focus;
        self.in_wire_order(|copy| {
            copy.data.apply(update)?;
            copy.mark_unanswered_edits();
            copy.forget_saved_texts();
            anyhow::Ok(())
        })?;
        if previous != self.data.focus {
            let focus = self.data.focus.0;
            if !matches!(focus, Focus::Document(_)) || self.tabs.is_empty() {
                self.focus = (focus, self.focus.1 + 1);
            }
        }
        self.keep_screens();
        Ok(())
    }

    /// Keep what the terminals show now, and nothing of those that closed.
    fn keep_screens(&mut self) {
        for (id, screen) in &self.data.screens {
            self.screens.insert(*id, screen.clone());
        }
        let open: Vec<TerminalId> = self.data.terminals.iter().map(|tab| tab.id).collect();
        self.screens.retain(|id, _| open.contains(id));
    }

    /// Whether it has to connect (again) to be shown: it never did, or the connection ended.
    pub(crate) fn needs_connection(&self) -> bool {
        self.host().is_none() || matches!(self.connection, Connection::Offline(_))
    }

    /// Connecting again: say so where the status shows.
    pub(crate) fn reconnect(&mut self, host: Rc<Host>) {
        self.disconnect();
        self.host = Some(host);
        self.data.status = format!("Connecting to {}...", label(&self.machine));
        self.connection = Connection::Connecting;
    }

    /// The connection is gone: say so where the status shows.
    pub(crate) fn go_offline(&mut self, reason: String) {
        self.disconnect();
        self.data.status = format!("Disconnected from {}: {reason}", label(&self.machine));
        self.connection = Connection::Offline(reason);
    }

    /// The other machine closed the workspace for good.
    pub(crate) fn end(&mut self) {
        self.ending.close();
    }

    /// Closed once the other machine closed the workspace for good; it says nothing.
    pub(crate) fn over(&self) -> Receiver<()> {
        self.over.clone()
    }

    /// The connection ended under the copy, which attaches again once the machine can be
    /// reached: say so where the status shows.
    pub(crate) fn lose_connection(&mut self, reason: String) {
        self.disconnect();
        self.data.status = format!("Reconnecting to {}: {reason}", label(&self.machine));
        self.connection = Connection::Offline(reason);
        self.lost = true;
    }
}

impl WorkspaceState for Replica {
    fn project_info(&self) -> Option<&ProjectInfo> {
        self.data.project_info.as_ref()
    }

    fn status(&self) -> &str {
        if self.slow_requests > 0 {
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

    fn test_runs_shown(&self) -> Vec<TestRunSummary> {
        self.data.test_runs.clone()
    }

    fn test_commands_shown(&self) -> Vec<String> {
        self.data.test_commands.clone()
    }

    fn added_test_commands_shown(&self) -> AddedTestCommands {
        self.data.added_test_commands.clone()
    }

    fn test_machine_shown(&self) -> Option<String> {
        self.data.test_machine.clone()
    }

    fn test_search_shown(&self) -> Option<TestSearchStatus> {
        self.data.test_search.clone()
    }
}

#[cfg(test)]
mod tests {
    use std::collections::HashSet;

    use code_code_core::events::{FrontendId, WorkspaceId};
    use code_code_core::workspace::{Command, Document, TabList, TextSource, WorkspaceState as _};
    use code_code_remote_protocol::WorkspaceData;
    use serde_json::json;

    use super::{CopyOf, Replica, Unsaved};

    /// A copy of a workspace of another machine with one file open, attached.
    fn one_open_file() -> Replica {
        let mut copy = Replica::new("remote", "/project".into(), CopyOf::Project);
        copy.attached(WorkspaceId::next(), Some(FrontendId::next()));
        copy.show_arrived();
        copy.data.docs = main_file(42, 0, TextSource::Engine);
        copy
    }

    /// The file `main.rs` open as document `id`, its text changed `changes` times, last by `source`.
    fn main_file(id: u64, changes: u64, source: TextSource) -> TabList<Document> {
        let docs = json!({
            "items": [{
                "id": id, "path": "/project/main.rs", "title": "main.rs",
                "content": { "Text": { "format": { "bom": false, "crlf": false } } },
                "dirty": false, "cursor": { "line": 0, "character": 0 },
                "changes": { "last": [changes, source], "previous_other": null },
                "cursor_revision": 0
            }],
            "active": 0
        });
        serde_json::from_value(docs).unwrap()
    }

    /// What `copy`, disconnected, has unsaved once it attached again to a machine with
    /// `docs` open, the first with `text`.
    fn unsaved_on(copy: &mut Replica, docs: TabList<Document>, text: &str) -> Unsaved {
        let mut there = WorkspaceData { docs, ..WorkspaceData::default() };
        let id = there.docs[0].id();
        there.set_text(id, text.into());
        copy.attached(WorkspaceId::next(), Some(FrontendId::next()));
        copy.apply(there.update_from(&WorkspaceData::default(), &HashSet::new())).unwrap();
        copy.show_arrived()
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
        use code_code_core::workspace::Unsaved;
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
    fn an_update_that_does_not_fit_keeps_a_closed_tab_closed() {
        use code_code_core::workspace::Unsaved;
        let mut copy = one_open_file();
        let id = copy.docs()[0].id();
        copy.tab_gesture(&mut Command::CloseDocument { id, unsaved: Unsaved::Keep }).unwrap();
        let there = |text: &str| {
            let mut data = one_open_file().data;
            data.set_text(id, text.into());
            data
        };
        let unfit = there("a text").update_from(&there("a longer text"), &HashSet::new());
        assert!(copy.apply(unfit).is_err());
        assert!(copy.docs().is_empty(), "the closed tab came back");
    }

    #[test]
    fn attaching_again_drops_what_closed_while_away() {
        let mut copy = one_open_file();
        copy.request_delayed();
        copy.go_offline("connection ended".into());
        assert!(copy.status().contains("connection ended"));
        assert_eq!(copy.remote_id(), None);
        assert_eq!(copy.frontend(), None);
        let now = WorkspaceData { status: "Ready".into(), ..WorkspaceData::default() };
        copy.attached(WorkspaceId::next(), Some(FrontendId::next()));
        copy.apply(now.update_from(&WorkspaceData::default(), &HashSet::new())).unwrap();
        assert_eq!(copy.docs().len(), 1, "the editors closed before the files were open there again");
        assert_eq!(copy.remote_id(), None);
        copy.show_arrived();
        assert_eq!(copy.status(), "Ready");
        assert!(copy.docs().is_empty(), "the document closed there is still shown");
    }

    #[test]
    fn files_and_queries_open_again_with_the_text_of_the_queries() {
        let mut copy = one_open_file();
        let mut docs = serde_json::to_value(copy.docs()).unwrap();
        let mut query = docs["items"][0].clone();
        query["id"] = json!(7);
        query["scratch"] = json!(true);
        query["context"] = json!("shop");
        docs["items"].as_array_mut().unwrap().push(query);
        copy.data.docs = serde_json::from_value(docs).unwrap();
        let id = copy.docs()[1].id();
        copy.edit(id, "select 1".into());
        copy.lose_connection("the connection closed".into());
        let reopening = copy.reopening();
        assert!(
            matches!(reopening.as_slice(), [
                Command::RestoreFiles { paths, .. },
                Command::NewText { text, context: Some(context), run: false },
            ] if paths == &[std::path::PathBuf::from("/project/main.rs")] && text == "select 1" && context == "shop"),
            "{reopening:?}"
        );
    }

    #[test]
    fn what_was_typed_while_disconnected_is_sent_unless_the_text_changed_there() {
        let typed_offline = || {
            let mut copy = one_open_file();
            let id = copy.docs()[0].id();
            copy.data.set_text(id, "saved".into());
            copy.lose_connection("the connection closed".into());
            assert!(copy.offline_gesture(&mut Command::SetDocumentText { id, text: "typed".into() }));
            assert_eq!(copy.docs()[0].text(), Some("typed"));
            assert!(copy.docs()[0].is_dirty());
            copy
        };
        let unchanged = unsaved_on(&mut typed_offline(), main_file(42, 0, TextSource::Engine), "saved");
        assert!(matches!(unchanged.texts.as_slice(), [(_, text)] if text == "typed"));
        assert!(unchanged.refused.is_empty());

        let other = TextSource::Frontend(FrontendId::next());
        let changed = unsaved_on(&mut typed_offline(), main_file(42, 1, other), "of another client");
        assert!(changed.texts.is_empty());
        assert_eq!(changed.refused, ["main.rs"]);
    }

    #[test]
    fn unsaved_text_outlives_a_machine_that_lost_the_answers_or_started_again() {
        let edited = || {
            let mut copy = one_open_file();
            let id = copy.docs()[0].id();
            copy.data.set_text(id, "saved".into());
            copy.edit(id, "first".into());
            copy.edit(id, "second".into());
            let ours = TextSource::Frontend(copy.frontend().unwrap());
            copy.lose_connection("the connection closed".into());
            (copy, ours)
        };
        let (mut copy, ours) = edited();
        let took_one = unsaved_on(&mut copy, main_file(42, 1, ours), "first");
        assert!(matches!(took_one.texts.as_slice(), [(_, text)] if text == "second"));

        let (mut copy, ours) = edited();
        let took_both = unsaved_on(&mut copy, main_file(42, 2, ours), "second");
        assert!(took_both.texts.is_empty() && took_both.refused.is_empty());

        let (mut copy, _) = edited();
        let started_again = unsaved_on(&mut copy, main_file(7, 0, TextSource::Engine), "saved");
        assert_eq!(started_again.texts, [(copy.docs()[0].id(), "second".to_string())]);

        let (mut copy, _) = edited();
        let rewritten_since = unsaved_on(&mut copy, main_file(7, 0, TextSource::Engine), "of an agent");
        assert_eq!(rewritten_since.refused, ["main.rs"]);
    }
}
