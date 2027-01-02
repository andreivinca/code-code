//! A workspace as it travels: everything frontends read of it ([`WorkspaceData`]),
//! copied out of a workspace where it runs, and the changes of it that go to the
//! machines that show it ([`WorkspaceUpdate`]), which keep a copy up to date with them.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};

use code_code_core::debugger::Breakpoints;
use code_code_core::events::{DocumentId, FrontendId, TerminalId};
use code_code_core::explorer::{Node, NodeKind, kind_of};
use code_code_core::plugin::RunMenu;
use code_code_core::plugin::view::{PluginTree, TextRunner};
use code_code_core::state::AddedTestCommands;
use code_code_core::terminal::TerminalScreen;
use code_code_core::workspace::{DebugView, Document, Focus, PluginWork, ProjectInfo, RowInfo, RunState, Running, ServerWork, TabList, TerminalTab, TestRunSummary, TestSearchStatus, Workspace, WorkspaceState as _};
use serde::{Deserialize, Serialize};

use crate::screen::ScreenDelta;
use crate::text::TextDelta;

/// Defines [`WorkspaceData`], what frontends read of a workspace, and
/// [`WorkspaceUpdate`], the fields of it that changed.
macro_rules! workspace_data {
    ($($(#[$doc:meta])* $field:ident: $ty:ty,)*) => {
        /// Everything frontends read of a workspace, copied out of it.
        #[derive(Clone, Default)]
        pub struct WorkspaceData {
            $($(#[$doc])* pub $field: $ty,)*
            /// What the terminal shown in the panel shows.
            pub screens: Vec<(TerminalId, TerminalScreen)>,
        }

        /// The fields of a workspace's [`WorkspaceData`] that changed, and how its
        /// documents' texts and its terminals' screens changed (they travel apart). A
        /// field that did not change is not on the wire; one that did is, even when its
        /// new value is `null` (a field that became `None`).
        #[derive(Clone, Default, Serialize, Deserialize)]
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
    has_terminals: bool,
    text_runner: Option<TextRunner>,
    running: Option<Running>,
    plugin_work: PluginWork,
    test_runs: Vec<TestRunSummary>,
    test_commands: Vec<String>,
    added_test_commands: AddedTestCommands,
    test_machine: Option<String>,
    test_search: Option<TestSearchStatus>,
}

impl WorkspaceUpdate {
    pub fn is_empty(&self) -> bool {
        !self.changes_fields() && self.texts.is_empty() && self.screens.is_empty()
    }

    /// Whether it changes more than what the terminals shown show: a change of that
    /// alone needs only those terminals drawn again.
    pub fn changes_more_than_the_screens(&self) -> bool {
        self.changes_fields() || !self.texts.is_empty()
    }

    /// Only the screens changed: they went from `old` to `new`.
    pub fn of_screens(old: &[(TerminalId, TerminalScreen)], new: &[(TerminalId, TerminalScreen)]) -> Self {
        Self { screens: ScreenChange::between(old, new), ..Self::default() }
    }

    /// The terminals whose screens it changes.
    pub fn screened_terminals(&self) -> Vec<TerminalId> {
        self.screens.iter().map(ScreenChange::terminal).collect()
    }
}

/// How a document's text changed since it was last sent.
#[derive(Clone, Debug, Serialize, Deserialize)]
struct TextUpdate {
    id: DocumentId,
    change: TextChange,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
enum TextChange {
    /// The whole text: the document is new to the other side, or its copy cannot be trusted.
    Full(String),
    Delta(TextDelta),
}

/// How the screen of one of the terminals shown changed since it was last sent.
#[derive(Clone, Debug, Serialize, Deserialize)]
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
    pub fn capture(workspace: &Workspace, rows: &mut RowInfos, frontend: Option<FrontendId>) -> Self {
        let (docs, focus) = workspace.editor_snapshot(frontend);
        let definitions = docs.iter().filter(|doc| !doc.is_diff() && workspace.has_code_intelligence(&doc.path)).map(Document::id).collect();
        Self {
            project_info: workspace.project_info().cloned(),
            status: workspace.status().to_string(),
            branch: workspace.branch().map(str::to_string),
            explorer: workspace.explorer().cloned(),
            explorer_revision: workspace.explorer_revision(),
            docs,
            definitions,
            references_revision: workspace.references_revision(),
            server_work: workspace.server_work(),
            terminals: workspace.terminal_tabs(),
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
            focus,
            reveal: reveal_request(workspace),
            emphasized_rows: workspace.emphasized_rows(),
            rows: rows.of(workspace).clone(),
            plugin_tree: workspace.plugin_tree().cloned(),
            has_terminals: workspace.has_terminals(),
            text_runner: workspace.text_runner(),
            running: workspace.running().cloned(),
            plugin_work: workspace.plugin_work().clone(),
            test_runs: workspace.test_run_summaries(),
            test_commands: workspace.test_commands(),
            added_test_commands: workspace.added_test_commands(),
            test_machine: workspace.test_machine(),
            test_search: workspace.test_search_status(),
        }
    }

    /// What changed from `old` to `self`: the fields, and the documents' texts; whole
    /// texts for documents `old` did not have, and for those in `resend`.
    pub fn update_from(&self, old: &WorkspaceData, resend: &HashSet<DocumentId>) -> WorkspaceUpdate {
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
    pub fn apply(&mut self, mut update: WorkspaceUpdate) -> anyhow::Result<()> {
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
    pub fn set_text(&mut self, id: DocumentId, new: String) {
        if let Some(text) = self.docs.iter_mut().find(|doc| doc.id() == id).and_then(Document::text_mut) {
            *text = new;
        }
    }

    pub fn text(&self, id: DocumentId) -> Option<&str> {
        self.docs.iter().find(|doc| doc.id() == id)?.text()
    }
}

/// The terminal of `workspace` that shows, the one shown in its panel, and what it shows.
pub fn shown_screens(workspace: &Workspace) -> Vec<(TerminalId, TerminalScreen)> {
    let panel = workspace.terminals().active().map(|terminal| terminal.id());
    panel.into_iter().filter_map(|id| Some((id, workspace.terminal(id)?.screen()))).collect()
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
pub struct RowInfos {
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

#[cfg(test)]
mod tests {
    use std::collections::HashSet;

    use code_code_core::events::TerminalId;
    use code_code_core::terminal::{ScreenLine, TerminalScreen};
    use serde_json::json;

    use super::{WorkspaceData, WorkspaceUpdate};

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

    #[test]
    fn a_field_cleared_there_is_cleared_here() {
        let mut copy = WorkspaceData { branch: Some("main".into()), current_statement: Some(("main.rs".into(), 5)), ..WorkspaceData::default() };
        let update = WorkspaceData::default().update_from(&copy, &HashSet::new());
        let wire = serde_json::to_value(update).unwrap();
        assert_eq!(wire, json!({ "branch": null, "current_statement": null }));
        copy.apply(serde_json::from_value(wire).unwrap()).unwrap();
        assert_eq!((copy.branch, copy.current_statement), (None, None));
    }

    /// A screen of `texts`, a row each.
    fn rows(texts: &[&str]) -> TerminalScreen {
        TerminalScreen { lines: texts.iter().map(|text| ScreenLine { text: text.to_string(), runs: Vec::new() }).collect(), ..TerminalScreen::default() }
    }
}
