//! A workspace of another machine as this one keeps it: a copy of everything
//! frontends read ([`WorkspaceData`]), brought up to date by the changes the other
//! machine sends ([`WorkspaceUpdate`]), and read like a workspace of this process.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::rc::Rc;

use code_code_core::debugger::Breakpoints;
use code_code_core::events::{DocumentId, FrontendId, TerminalId, WorkspaceId};
use code_code_core::explorer::{Node, NodeKind, kind_of};
use code_code_core::plugin::RunMenu;
use code_code_core::plugin::view::{PluginTree, TextRunner};
use code_code_core::plugin::remote::Connection;
use code_code_core::terminal::TerminalScreen;
use code_code_core::workspace::{ChatTerminalTab, DebugView, Document, Focus, PanelView, PluginWork, ProjectInfo, RowInfo, RunState, Running, ServerWork, TabList, TerminalTab, Workspace, WorkspaceState};
use serde::{Deserialize, Serialize};

use crate::host::Host;
use crate::screen::ScreenDelta;
use crate::text::TextDelta;

/// Defines [`WorkspaceData`], what frontends read of a workspace, and
/// [`WorkspaceUpdate`], the fields of it that changed.
macro_rules! workspace_data {
    ($($(#[$doc:meta])* $field:ident: $ty:ty,)*) => {
        /// Everything frontends read of a workspace, copied out of it.
        #[derive(Clone, Default)]
        pub(crate) struct WorkspaceData {
            $($(#[$doc])* pub(crate) $field: $ty,)*
            /// What the terminals shown show: the one shown in the panel, then the
            /// shells of the chats' terminal threads.
            pub(crate) screens: Vec<(TerminalId, TerminalScreen)>,
        }

        /// The fields of a workspace's [`WorkspaceData`] that changed, and how its
        /// documents' texts and its terminals' screens changed (they travel apart). A
        /// field that did not change is not on the wire; one that did is, even when its
        /// new value is `null` (a field that became `None`).
        #[derive(Default, Serialize, Deserialize)]
        pub struct WorkspaceUpdate {
            $(#[serde(default, skip_serializing_if = "Option::is_none", deserialize_with = "present")]
            $field: Option<$ty>,)*
            #[serde(default, skip_serializing_if = "Vec::is_empty")]
            texts: Vec<TextUpdate>,
            #[serde(default, skip_serializing_if = "Vec::is_empty")]
            screens: Vec<ScreenChange>,
        }

        impl WorkspaceData {
            /// The fields of `self` that differ from `old`.
            fn fields_changed_from(&self, old: &WorkspaceData) -> WorkspaceUpdate {
                WorkspaceUpdate { $($field: (self.$field != old.$field).then(|| self.$field.clone()),)* texts: Vec::new(), screens: Vec::new() }
            }

            /// Take the fields an update brings.
            fn take_fields(&mut self, update: &mut WorkspaceUpdate) {
                $(if let Some(value) = update.$field.take() {
                    self.$field = value;
                })*
            }
        }

        impl WorkspaceUpdate {
            /// Whether it changes any field, the texts and the screens aside.
            fn changes_fields(&self) -> bool {
                $(self.$field.is_some() ||)* false
            }
        }
    };
}

/// A field of a [`WorkspaceUpdate`] that is on the wire: it changed, to the value
/// there, `null` included.
fn present<'de, D: serde::Deserializer<'de>, T: Deserialize<'de>>(deserializer: D) -> Result<Option<T>, D::Error> {
    T::deserialize(deserializer).map(Some)
}

workspace_data! {
    project_info: Option<ProjectInfo>,
    status: String,
    branch: Option<String>,
    explorer: Option<Node>,
    explorer_revision: u64,
    docs: TabList<Document>,
    /// The documents the project's language server reads.
    definitions: Vec<DocumentId>,
    references_revision: u64,
    server_work: Option<ServerWork>,
    terminals: TabList<TerminalTab>,
    chat_terminals: Vec<ChatTerminalTab>,
    bottom_panel_visible: bool,
    debug_tab_shown: bool,
    run_menu: Option<RunMenu>,
    run_state: RunState,
    build_counts: (usize, usize),
    debugging: bool,
    paused: bool,
    debug_view: DebugView,
    breakpoints: Breakpoints,
    current_statement: Option<(PathBuf, usize)>,
    marks_revision: u64,
    focus: (Focus, u64),
    reveal: (Option<PathBuf>, u64),
    emphasized_rows: Vec<String>,
    /// What the plugin says about the explorer's rows, for those it says something about.
    rows: HashMap<String, RowInfo>,
    plugin_tree: Option<PluginTree>,
    panel_views: TabList<PanelView>,
    view_tab_shown: bool,
    text_runner: Option<TextRunner>,
    running: Option<Running>,
    plugin_work: PluginWork,
}

impl WorkspaceUpdate {
    pub(crate) fn is_empty(&self) -> bool {
        !self.changes_fields() && self.texts.is_empty() && self.screens.is_empty()
    }

    /// Whether it changes more than what the terminals shown show: a change of that
    /// alone needs only those terminals drawn again.
    pub(crate) fn changes_more_than_the_screens(&self) -> bool {
        self.changes_fields() || !self.texts.is_empty()
    }

    /// Only the screens changed: they went from `old` to `new`.
    pub(crate) fn of_screens(old: &[(TerminalId, TerminalScreen)], new: &[(TerminalId, TerminalScreen)]) -> Self {
        Self { screens: ScreenChange::between(old, new), ..Self::default() }
    }

    /// The terminals whose screens it changes.
    pub(crate) fn screened_terminals(&self) -> Vec<TerminalId> {
        self.screens.iter().map(ScreenChange::terminal).collect()
    }
}

/// How a document's text changed since it was last sent.
#[derive(Debug, Serialize, Deserialize)]
pub(crate) struct TextUpdate {
    id: DocumentId,
    change: TextChange,
}

#[derive(Debug, Serialize, Deserialize)]
enum TextChange {
    /// The whole text: the document is new to the other side, or its copy cannot be trusted.
    Full(String),
    Delta(TextDelta),
}

/// How the screen of one of the terminals shown changed since it was last sent.
#[derive(Debug, Serialize, Deserialize)]
enum ScreenChange {
    /// The terminal no longer shows.
    Gone(TerminalId),
    /// The whole screen of a terminal that did not show before.
    Full(TerminalId, TerminalScreen),
    /// Rows of the terminal's screen changed.
    Delta(TerminalId, ScreenDelta),
}

impl ScreenChange {
    /// What makes the screens `old` into `new`: none for a screen that stayed the same.
    fn between(old: &[(TerminalId, TerminalScreen)], new: &[(TerminalId, TerminalScreen)]) -> Vec<Self> {
        let gone = old.iter().filter(|(id, _)| !new.iter().any(|(new_id, _)| new_id == id)).map(|(id, _)| ScreenChange::Gone(*id));
        let changed = new.iter().filter_map(|(id, screen)| match old.iter().find(|(old_id, _)| old_id == id) {
            Some((_, known)) if known == screen => None,
            Some((_, known)) => Some(ScreenChange::Delta(*id, ScreenDelta::between(known, screen))),
            None => Some(ScreenChange::Full(*id, screen.clone())),
        });
        gone.chain(changed).collect()
    }

    /// The terminal whose screen it changes.
    fn terminal(&self) -> TerminalId {
        match self {
            ScreenChange::Gone(id) | ScreenChange::Full(id, _) | ScreenChange::Delta(id, _) => *id,
        }
    }

    /// Make the change to `screens`; fails when it does not fit them.
    fn apply(self, screens: &mut Vec<(TerminalId, TerminalScreen)>) -> anyhow::Result<()> {
        match self {
            ScreenChange::Gone(id) => screens.retain(|(shown, _)| *shown != id),
            ScreenChange::Full(id, full) => match screens.iter_mut().find(|(shown, _)| *shown == id) {
                Some((_, screen)) => *screen = full,
                None => screens.push((id, full)),
            },
            ScreenChange::Delta(id, delta) => {
                let (_, screen) = screens.iter_mut().find(|(shown, _)| *shown == id).ok_or_else(|| anyhow::anyhow!("No screen to change"))?;
                delta.apply(screen)?;
            }
        }
        Ok(())
    }
}

impl WorkspaceData {
    /// What `workspace` shows now; what its plugin says about the explorer's rows
    /// comes from `rows`, read again only when it may have changed.
    pub(crate) fn capture(workspace: &Workspace, rows: &mut RowInfos) -> Self {
        Self {
            project_info: workspace.project_info().cloned(),
            status: workspace.status().to_string(),
            branch: workspace.branch().map(str::to_string),
            explorer: workspace.explorer().cloned(),
            explorer_revision: workspace.explorer_revision(),
            docs: workspace.docs().clone(),
            definitions: workspace.docs().iter().map(Document::id).filter(|id| workspace.goes_to_definitions(*id)).collect(),
            references_revision: workspace.references_revision(),
            server_work: workspace.server_work(),
            terminals: workspace.terminal_tabs(),
            chat_terminals: workspace.chat_terminals(),
            screens: shown_screens(workspace),
            bottom_panel_visible: workspace.bottom_panel_visible(),
            debug_tab_shown: workspace.debug_tab_shown(),
            run_menu: workspace.run_menu(),
            run_state: workspace.run_state(),
            build_counts: workspace.last_build_counts(),
            debugging: workspace.is_debugging(),
            paused: workspace.is_paused(),
            debug_view: workspace.debug_view().clone(),
            breakpoints: workspace.breakpoints().clone(),
            current_statement: workspace.current_statement().map(|(path, row)| (path.to_path_buf(), row)),
            marks_revision: workspace.marks_revision(),
            focus: workspace.focus_request(),
            reveal: reveal_request(workspace),
            emphasized_rows: workspace.emphasized_rows(),
            rows: rows.of(workspace).clone(),
            plugin_tree: workspace.plugin_tree().cloned(),
            panel_views: workspace.panel_views().clone(),
            view_tab_shown: workspace.view_tab_shown(),
            text_runner: workspace.text_runner(),
            running: workspace.running().cloned(),
            plugin_work: workspace.plugin_work().clone(),
        }
    }

    /// What changed from `old` to `self`: the fields, and the documents' texts; whole
    /// texts for documents `old` did not have, and for those in `resend`.
    pub(crate) fn update_from(&self, old: &WorkspaceData, resend: &HashSet<DocumentId>) -> WorkspaceUpdate {
        let mut update = self.fields_changed_from(old);
        update.screens = ScreenChange::between(&old.screens, &self.screens);
        for doc in self.docs.iter() {
            let Some(text) = doc.text() else {
                continue;
            };
            let known = old.docs.iter().find(|d| d.id() == doc.id()).and_then(Document::text).filter(|_| !resend.contains(&doc.id()));
            let change = match known {
                Some(known) if known == text => continue,
                Some(known) => TextChange::Delta(TextDelta::between(known, text)),
                None => TextChange::Full(text.to_string()),
            };
            update.texts.push(TextUpdate { id: doc.id(), change });
        }
        update
    }

    /// Take what changed. Fails when a text or screen change does not fit what is here.
    pub(crate) fn apply(&mut self, mut update: WorkspaceUpdate) -> anyhow::Result<()> {
        if let Some(incoming) = &mut update.docs {
            // Document metadata travels without text. Move each buffer to its new tab before applying deltas.
            let mut texts: HashMap<DocumentId, String> = self
                .docs
                .iter_mut()
                .filter_map(|doc| Some((doc.id(), std::mem::take(doc.text_mut()?))))
                .collect();
            for doc in incoming.iter_mut() {
                let known = texts.remove(&doc.id());
                if let (Some(text), Some(known)) = (doc.text_mut(), known) {
                    *text = known;
                }
            }
        }
        self.take_fields(&mut update);
        for TextUpdate { id, change } in update.texts {
            let Some(text) = self.docs.iter_mut().find(|doc| doc.id() == id).and_then(Document::text_mut) else {
                continue;
            };
            match change {
                TextChange::Full(full) => *text = full,
                TextChange::Delta(delta) => delta.apply(text)?,
            }
        }
        for change in update.screens {
            change.apply(&mut self.screens)?;
        }
        Ok(())
    }

    /// The text of document `id` became `new` here (an editor of this side changed it).
    pub(crate) fn set_text(&mut self, id: DocumentId, new: String) {
        if let Some(text) = self.docs.iter_mut().find(|doc| doc.id() == id).and_then(Document::text_mut) {
            *text = new;
        }
    }

    pub(crate) fn text(&self, id: DocumentId) -> Option<&str> {
        self.docs.iter().find(|doc| doc.id() == id)?.text()
    }
}

/// The terminals of `workspace` that show, and what they show: the one shown in its
/// panel, then the shells of the chats' terminal threads.
pub(crate) fn shown_screens(workspace: &Workspace) -> Vec<(TerminalId, TerminalScreen)> {
    let panel = workspace.terminals().active().map(|terminal| terminal.id());
    let chats = workspace.chat_terminals().into_iter().map(|chat| chat.tab.id);
    panel.into_iter().chain(chats).filter_map(|id| Some((id, workspace.terminal(id)?.screen()))).collect()
}

/// The file `workspace` asked its frontends to show in the explorer, and how many times it asked.
fn reveal_request(workspace: &Workspace) -> (Option<PathBuf>, u64) {
    let (path, serial) = workspace.reveal_request();
    (path.map(Path::to_path_buf), serial)
}

/// What a workspace's plugin says about the explorer's rows, as it was last read:
/// reading it asks the plugin about every row, so it is read again only when the
/// workspace says it may have changed ([`Workspace::rows_revision`]).
#[derive(Default)]
pub(crate) struct RowInfos {
    /// The revision it was read at; `None` before it was.
    revision: Option<u64>,
    rows: HashMap<String, RowInfo>,
}

impl RowInfos {
    /// What `workspace`'s plugin says about each explorer row that is not a file.
    fn of(&mut self, workspace: &Workspace) -> &HashMap<String, RowInfo> {
        let revision = workspace.rows_revision();
        if self.revision != Some(revision) {
            self.rows = row_infos(workspace);
            self.revision = Some(revision);
        }
        &self.rows
    }
}

/// What the plugin says about each explorer row that is not a file.
fn row_infos(workspace: &Workspace) -> HashMap<String, RowInfo> {
    fn walk(node: &Node, workspace: &Workspace, rows: &mut HashMap<String, RowInfo>) {
        if kind_of(&node.id) == NodeKind::File {
            return;
        }
        let info = workspace.row_info(&node.id);
        if !info.is_empty() {
            rows.insert(node.id.clone(), info);
        }
        for child in &node.children {
            walk(child, workspace, rows);
        }
    }
    let mut rows = HashMap::new();
    if let Some(root) = workspace.explorer() {
        walk(root, workspace, &mut rows);
    }
    rows
}

/// A workspace of another machine, as this machine keeps it.
pub struct Replica {
    /// Its id among this engine's workspaces (the other machine has its own).
    id: WorkspaceId,
    /// The machine's name here: as `ssh` names it, after the machines it is reached through.
    machine: String,
    /// The path there of the project it is the workspace of.
    path: PathBuf,
    /// The connection to the other machine, once there is one.
    host: Option<Rc<Host>>,
    /// The id the other machine gave the workspace, once attached.
    remote_id: Option<WorkspaceId>,
    /// Who this machine is to the other one, for the changes it makes there.
    frontend: Option<FrontendId>,
    connection: Connection,
    data: WorkspaceData,
    /// What the terminals showed last, so a tab shows its text again at once.
    screens: HashMap<TerminalId, TerminalScreen>,
    /// How many edits of each document's text this side sent that the other machine
    /// has not answered yet: the document shows unsaved changes meanwhile, whatever
    /// the last update said.
    unanswered_edits: HashMap<DocumentId, usize>,
}

/// A change an editor of this side made to a document's text, as it travels.
pub(crate) struct TextEdit {
    /// The version of the text the editor changed.
    pub(crate) base: u64,
    pub(crate) delta: TextDelta,
}

impl Replica {
    pub(crate) fn new(machine: &str, path: PathBuf) -> Self {
        let data = WorkspaceData { status: format!("Connecting to {machine}..."), ..WorkspaceData::default() };
        Self {
            id: WorkspaceId::next(),
            machine: machine.to_string(),
            path,
            host: None,
            remote_id: None,
            frontend: None,
            connection: Connection::Idle,
            data,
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

    /// `host` is the connection to the other machine from now on.
    pub(crate) fn set_host(&mut self, host: Rc<Host>) {
        self.host = Some(host);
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

    /// Take what changed there; fails when the copy can no longer be trusted.
    pub(crate) fn apply(&mut self, update: WorkspaceUpdate) -> anyhow::Result<()> {
        self.data.apply(update)?;
        self.mark_unanswered_edits();
        for (id, screen) in &self.data.screens {
            self.screens.insert(*id, screen.clone());
        }
        let open: Vec<TerminalId> = self.data.terminals.iter().map(|tab| tab.id).chain(self.data.chat_terminals.iter().map(|chat| chat.tab.id)).collect();
        self.screens.retain(|id, _| open.contains(id));
        Ok(())
    }

    /// Whether it has to connect (again) to be shown: it never did, or the connection ended.
    pub(crate) fn needs_connection(&self) -> bool {
        self.host().is_none() || matches!(self.connection, Connection::Offline(_))
    }

    /// Connecting again: say so where the status shows.
    pub(crate) fn reconnect(&mut self) {
        self.data.status = format!("Connecting to {}...", self.machine);
        self.connection = Connection::Connecting;
    }

    /// The connection is gone: say so where the status shows.
    pub(crate) fn go_offline(&mut self, reason: String) {
        self.data.status = format!("Disconnected from {}: {reason}", self.machine);
        self.connection = Connection::Offline(reason);
    }
}

impl WorkspaceState for Replica {
    fn project_info(&self) -> Option<&ProjectInfo> {
        self.data.project_info.as_ref()
    }

    fn status(&self) -> &str {
        &self.data.status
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

    fn chat_terminals(&self) -> Vec<ChatTerminalTab> {
        self.data.chat_terminals.clone()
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
        self.data.focus
    }

    fn reveal_request(&self) -> (Option<&Path>, u64) {
        (self.data.reveal.0.as_deref(), self.data.reveal.1)
    }

    fn emphasized_rows(&self) -> Vec<String> {
        self.data.emphasized_rows.clone()
    }

    fn row_info(&self, row: &str) -> RowInfo {
        self.data.rows.get(row).cloned().unwrap_or_default()
    }

    fn plugin_tree(&self) -> Option<&PluginTree> {
        self.data.plugin_tree.as_ref()
    }

    fn panel_views(&self) -> &TabList<PanelView> {
        &self.data.panel_views
    }

    fn view_tab_shown(&self) -> bool {
        self.data.view_tab_shown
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

    use code_code_core::events::{FrontendId, TerminalId, WorkspaceId};
    use code_code_core::terminal::{ScreenLine, TerminalScreen};
    use code_code_core::workspace::WorkspaceState as _;
    use serde_json::json;

    use super::{Replica, WorkspaceData, WorkspaceUpdate};

    #[test]
    fn an_update_from_equal_data_is_empty() {
        let data = WorkspaceData::default();
        assert!(data.update_from(&data, &HashSet::new()).is_empty());
    }

    #[test]
    fn only_changed_fields_travel() {
        let old = WorkspaceData::default();
        let new = WorkspaceData { status: "Building...".into(), ..WorkspaceData::default() };
        let update = new.update_from(&old, &HashSet::new());
        let json = serde_json::to_value(&update).unwrap();
        assert_eq!(json, serde_json::json!({ "status": "Building..." }));
        let mut copy = WorkspaceData::default();
        copy.apply(update).unwrap();
        assert_eq!(copy.status, "Building...");
    }

    #[test]
    fn new_screens_alone_change_no_more_than_the_screens() {
        let old = WorkspaceData::default();
        let terminal: TerminalId = serde_json::from_value(serde_json::json!(1)).unwrap();
        let screens = WorkspaceData { screens: vec![(terminal, TerminalScreen::default())], ..WorkspaceData::default() };
        assert!(!screens.update_from(&old, &HashSet::new()).changes_more_than_the_screens());
        let status = WorkspaceData { status: "Building...".into(), ..screens.clone() };
        assert!(status.update_from(&old, &HashSet::new()).changes_more_than_the_screens());
    }

    #[test]
    fn a_screen_travels_whole_then_as_its_changed_rows() {
        let terminal: TerminalId = serde_json::from_value(serde_json::json!(1)).unwrap();
        let mut copy = WorkspaceData::default();
        let mut sent = WorkspaceData::default();
        for screen in [Some(rows(&["$ ", ""])), Some(rows(&["$ l", ""])), None] {
            let now = WorkspaceData { screens: screen.map(|screen| (terminal, screen)).into_iter().collect(), ..WorkspaceData::default() };
            let update = WorkspaceUpdate::of_screens(&sent.screens, &now.screens);
            copy.apply(update).unwrap();
            assert_eq!(copy.screens, now.screens);
            sent = now;
        }
        let json = serde_json::to_value(WorkspaceUpdate::of_screens(&[(terminal, rows(&["$ l", ""]))], &[(terminal, rows(&["$ ls", ""]))])).unwrap();
        assert_eq!(json["screens"][0]["Delta"][1]["rows"].as_array().map(Vec::len), Some(1));
    }

    #[test]
    fn several_screens_travel_each_as_it_changed() {
        let panel: TerminalId = serde_json::from_value(serde_json::json!(1)).unwrap();
        let chat: TerminalId = serde_json::from_value(serde_json::json!(2)).unwrap();
        let mut copy = WorkspaceData::default();
        let steps = [
            vec![(panel, rows(&["$ "]))],
            vec![(panel, rows(&["$ "])), (chat, rows(&["> "]))],
            vec![(panel, rows(&["$ "])), (chat, rows(&["> claude"]))],
            vec![(chat, rows(&["> claude"]))],
        ];
        let mut sent: Vec<(TerminalId, TerminalScreen)> = Vec::new();
        for now in steps {
            let update = WorkspaceUpdate::of_screens(&sent, &now);
            let changed = update.screened_terminals();
            copy.apply(update).unwrap();
            assert_eq!(copy.screens, now);
            assert_eq!(changed.len(), 1);
            sent = now;
        }
    }

    /// A copy of a workspace of another machine with one file open, attached.
    fn one_open_file() -> Replica {
        let mut copy = Replica::new("remote", "/project".into());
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
    fn a_field_cleared_there_is_cleared_here() {
        let mut copy = WorkspaceData { branch: Some("main".into()), current_statement: Some(("main.rs".into(), 5)), ..WorkspaceData::default() };
        let update = WorkspaceData::default().update_from(&copy, &HashSet::new());
        let wire = serde_json::to_value(update).unwrap();
        assert_eq!(wire, json!({ "branch": null, "current_statement": null }));
        copy.apply(serde_json::from_value(wire).unwrap()).unwrap();
        assert_eq!((copy.branch, copy.current_statement), (None, None));
    }

    #[test]
    fn attaching_again_drops_what_closed_while_away() {
        let mut copy = one_open_file();
        copy.go_offline("connection ended".into());
        let now = WorkspaceData { status: "Ready".into(), ..WorkspaceData::default() };
        copy.attached(WorkspaceId::next(), Some(FrontendId::next()));
        copy.apply(now.update_from(&WorkspaceData::default(), &HashSet::new())).unwrap();
        assert_eq!(copy.status(), "Ready");
        assert!(copy.docs().is_empty(), "the document closed there is still shown");
    }

    /// A screen of `texts`, a row each.
    fn rows(texts: &[&str]) -> TerminalScreen {
        TerminalScreen { lines: texts.iter().map(|text| ScreenLine { text: text.to_string(), runs: Vec::new() }).collect(), ..TerminalScreen::default() }
    }
}
