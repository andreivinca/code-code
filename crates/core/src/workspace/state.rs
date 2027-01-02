//! What frontends read of a workspace. [`WorkspaceState`] is the same whether the
//! workspace runs in this process ([`Workspace`]) or on another machine, where a
//! copy of it is kept up to date (by a remote plugin): a frontend draws either one
//! without knowing which it is.

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use super::{Document, DebugView, Focus, PluginWork, RunState, Running, ServerWork, TabList, TestRunSummary, TestSearchStatus, ViewTarget, Workspace};
use crate::debugger::Breakpoints;
use crate::events::{DocumentId, TerminalId, TestRunId};
use crate::explorer::{self, Node, NodeKind};
use crate::plugin::view::{PluginTree, TextRunner, View};
use crate::plugin::{RowAction, RunMenu};
use crate::project::Project;
use crate::state::AddedTestCommands;
use crate::terminal::{Exit, Terminal, TerminalKind, TerminalScreen, TerminalSize};

/// What a frontend shows of the project a workspace has open.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ProjectInfo {
    pub name: String,
    /// What was opened: a project file, or the folder.
    pub path: PathBuf,
    /// The folder holding the project's files.
    pub dir: PathBuf,
    /// The kind of project: a plugin's, or `folder`.
    pub kind: String,
    /// What the project is called in menus ("Solution").
    pub noun: String,
    /// The explorer's name ("Solution Explorer").
    pub explorer_title: String,
}

impl ProjectInfo {
    pub(super) fn of(project: &Project) -> Self {
        Self {
            name: project.name().to_string(),
            path: project.path().to_path_buf(),
            dir: project.dir().to_path_buf(),
            kind: project.kind().to_string(),
            noun: project.model().noun().to_string(),
            explorer_title: project.model().explorer_title().to_string(),
        }
    }
}

/// What the project's plugin says about an explorer row.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct RowInfo {
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub projects: Vec<crate::plugin::DiscoveredProject>,
    /// The entries of its context menu.
    pub actions: Vec<RowAction>,
    /// The file it stands for (a project's project file).
    pub file: Option<PathBuf>,
    /// The folder it stands for, where new and pasted files go (a project's folder).
    pub folder: Option<PathBuf>,
}

impl RowInfo {
    pub fn is_empty(&self) -> bool {
        self.projects.is_empty() && self.actions.is_empty() && self.file.is_none() && self.folder.is_none()
    }
}

/// A tab of the terminal panel.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct TerminalTab {
    pub id: TerminalId,
    pub kind: TerminalKind,
    pub title: String,
    /// How its process ended; `None` while it runs.
    pub exit: Option<Exit>,
    /// Its grid, as the frontend that fitted it last made it.
    pub size: TerminalSize,
}

/// A workspace as frontends read it.
pub trait WorkspaceState {
    /// The project open; `None` for the start page.
    fn project_info(&self) -> Option<&ProjectInfo>;

    /// The last status message.
    fn status(&self) -> &str;

    /// The git branch of the project's folder; `None` outside a repository.
    fn branch(&self) -> Option<&str>;

    /// The last scan of the project's files, when there has been one.
    fn explorer(&self) -> Option<&Node>;

    /// How many scans of the project's files have arrived.
    fn explorer_revision(&self) -> u64;

    /// The open documents, as tabs.
    fn docs(&self) -> &TabList<Document>;

    /// Whether the project's language server reads document `id`: Go to Definition works there.
    fn goes_to_definitions(&self, id: DocumentId) -> bool;

    /// Grows whenever the references the language server finds may have changed: it
    /// loaded the project, or a document it reads changed.
    fn references_revision(&self) -> u64;

    /// What the project's language server is doing before its answers are complete
    /// (starting, loading the project, indexing); `None` once it has settled.
    fn server_work(&self) -> Option<ServerWork>;

    /// The terminal panel's terminals, as tabs.
    fn terminal_tabs(&self) -> TabList<TerminalTab>;

    /// What terminal `id` shows now.
    fn terminal_screen(&self, id: TerminalId) -> Option<TerminalScreen>;

    /// Whether the terminal panel is shown.
    fn bottom_panel_visible(&self) -> bool;

    /// Whether the terminal panel shows its Debug tab rather than a terminal.
    fn debug_tab_shown(&self) -> bool;

    /// What F5 starts and how; `None` when the project cannot be built or run.
    fn run_menu(&self) -> Option<RunMenu>;

    fn run_state(&self) -> RunState;

    /// Errors and warnings of the last build.
    fn last_build_counts(&self) -> (usize, usize);

    /// Whether apps run (or are about to) under the debugger.
    fn is_debugging(&self) -> bool;

    /// Whether the debugger has paused the app it acts on.
    fn is_paused(&self) -> bool;

    /// The Debug tab: call stack, locals and watches of the paused app.
    fn debug_view(&self) -> &DebugView;

    fn breakpoints(&self) -> &Breakpoints;

    /// The file and zero-based row of the statement the debugger stopped at.
    fn current_statement(&self) -> Option<(&Path, usize)>;

    /// Grows whenever the breakpoints or the current statement change.
    fn marks_revision(&self) -> u64;

    /// What should have the keyboard, with a count that grows each time it is asked for.
    fn focus_request(&self) -> (Focus, u64);

    /// The file to show in the explorer, with a count that grows each time it is asked for.
    fn reveal_request(&self) -> (Option<&Path>, u64);

    /// The explorer rows drawn in bold: what F5 starts.
    fn emphasized_rows(&self) -> Vec<String>;

    /// Borrow the matches for painting, without building any row actions.
    fn discovered(&self, row: &str) -> &[crate::plugin::DiscoveredProject];

    /// What the project's plugin says about explorer row `row`.
    fn row_info(&self, row: &str) -> RowInfo;

    /// The plugin's tree the right panel shows in place of the files; `None` for a
    /// project of files.
    fn plugin_tree(&self) -> Option<&PluginTree>;

    /// Whether the project has terminals: a SQL server's has none.
    fn has_terminals(&self) -> bool;

    /// How the project's plugin runs the text of its documents; `None` when it does not.
    fn text_runner(&self) -> Option<TextRunner>;

    /// The plugin's text that runs now (a query).
    fn running(&self) -> Option<&Running>;

    /// The plugin's work that still runs, and how the last of it ended.
    fn plugin_work(&self) -> &PluginWork;

    /// The test runs asked for, the oldest first; only the last of those that ended.
    fn test_runs_shown(&self) -> Vec<TestRunSummary>;

    /// The commands known to run the project's tests, the usual one first.
    fn test_commands_shown(&self) -> Vec<String>;

    /// The commands the user added to those, and the one that runs unless a run names another.
    fn added_test_commands_shown(&self) -> AddedTestCommands;

    /// The test machine the project's tests run on, by its name from the machine the project is
    /// on; `None` for that one itself.
    fn test_machine_shown(&self) -> Option<String>;

    /// What is known of the project's tests before they run; `None` when only running them
    /// finds them.
    fn test_search_shown(&self) -> Option<TestSearchStatus>;

    /// The run or the search for the tests asked for last of those that printed something.
    fn last_test_output(&self) -> Option<TestRunId> {
        let runs = self.test_runs_shown().into_iter().filter(|run| run.has_output).map(|run| run.id);
        runs.chain(self.test_search_shown().and_then(|search| search.output)).max()
    }

    fn document(&self, id: DocumentId) -> Option<&Document> {
        self.docs().iter().find(|doc| doc.id() == id)
    }

    /// The view `target` names: a document's, or a result of a document's run.
    fn view_at(&self, target: ViewTarget) -> Option<&View> {
        match target {
            ViewTarget::Document(id) => self.document(id).and_then(Document::view),
            ViewTarget::Result(id) => self.docs().iter().flat_map(|doc| doc.results().iter()).find(|result| result.id == id).map(|result| &result.view),
        }
    }

    /// How many documents have unsaved changes.
    fn dirty_count(&self) -> usize {
        self.docs().iter().filter(|doc| doc.is_dirty()).count()
    }

    /// The folder an explorer row stands for, where new and pasted files go: a folder, or a project's.
    fn folder_of_row(&self, id: &str) -> Option<PathBuf> {
        match explorer::kind_of(id) {
            NodeKind::Folder => explorer::path_of(id),
            NodeKind::Project => self.row_info(id).folder,
            _ => None,
        }
    }

    /// Where pasting or dropping on a row puts things: into the folder or project
    /// the row is, or into the folder of the file it is.
    fn folder_at_row(&self, id: &str) -> Option<PathBuf> {
        match explorer::kind_of(id) {
            NodeKind::File => explorer::path_of(id).and_then(|p| p.parent().map(Path::to_path_buf)),
            _ => self.folder_of_row(id),
        }
    }

    /// The project's own folder (or one holding it) is not renamed, moved or deleted from inside it.
    fn check_not_project_folder(&self, path: &Path) -> anyhow::Result<()> {
        let inside = self.project_info().is_some_and(|p| p.dir.starts_with(path));
        anyhow::ensure!(!inside, "{} holds the project; close the project to change it", path.display());
        Ok(())
    }
}

impl WorkspaceState for Workspace {
    fn project_info(&self) -> Option<&ProjectInfo> {
        self.project_info.as_ref()
    }

    fn status(&self) -> &str {
        &self.status
    }

    fn branch(&self) -> Option<&str> {
        self.branch.as_deref()
    }

    fn explorer(&self) -> Option<&Node> {
        self.listing.tree.as_ref()
    }

    fn explorer_revision(&self) -> u64 {
        self.listing.revision
    }

    fn docs(&self) -> &TabList<Document> {
        &self.docs.tabs
    }

    fn dirty_count(&self) -> usize {
        self.buffers().filter(|doc| doc.is_dirty()).count()
    }

    fn goes_to_definitions(&self, id: DocumentId) -> bool {
        self.document(id).is_some_and(|doc| !doc.is_diff() && self.has_code_intelligence(&doc.path))
    }

    fn references_revision(&self) -> u64 {
        self.references_revision
    }

    fn server_work(&self) -> Option<ServerWork> {
        Workspace::server_work(self)
    }

    fn terminal_tabs(&self) -> TabList<TerminalTab> {
        self.terminals.map(terminal_tab)
    }


    fn terminal_screen(&self, id: TerminalId) -> Option<TerminalScreen> {
        self.terminal(id).map(|terminal| terminal.screen())
    }

    fn bottom_panel_visible(&self) -> bool {
        self.bottom_panel_visible && self.has_terminals()
    }

    fn debug_tab_shown(&self) -> bool {
        self.debug.is_active() && self.debug_tab_active
    }

    fn run_menu(&self) -> Option<RunMenu> {
        let project = self.project.as_ref()?;
        project.run_menu().or_else(|| {
            // Keep Stop accessible if the running task removes its Makefile.
            (self.run.state == RunState::Running).then(|| RunMenu {
                label: self.running_apps().next().map(|t| t.title.clone()).unwrap_or_default(),
                detail: "Running".into(),
                sections: Vec::new(),
            })
        })
    }

    fn run_state(&self) -> RunState {
        self.run.state
    }

    fn last_build_counts(&self) -> (usize, usize) {
        (self.run.errors, self.run.warnings)
    }

    fn is_debugging(&self) -> bool {
        self.debug.is_active()
    }

    fn is_paused(&self) -> bool {
        self.debug.is_paused()
    }

    fn debug_view(&self) -> &DebugView {
        &self.debug_view
    }

    fn breakpoints(&self) -> &Breakpoints {
        &self.marks.breakpoints
    }

    fn current_statement(&self) -> Option<(&Path, usize)> {
        self.marks.current.as_ref().map(|(path, row)| (path.as_path(), *row))
    }

    fn marks_revision(&self) -> u64 {
        self.marks.revision
    }

    fn focus_request(&self) -> (Focus, u64) {
        self.focus
    }

    fn reveal_request(&self) -> (Option<&Path>, u64) {
        (self.reveal.0.as_deref(), self.reveal.1)
    }

    fn emphasized_rows(&self) -> Vec<String> {
        self.project.as_ref().map(|p| p.model().emphasized_rows()).unwrap_or_default()
    }

    fn discovered(&self, row: &str) -> &[crate::plugin::DiscoveredProject] {
        self.listing.catalog.get(row).map(Vec::as_slice).unwrap_or_default()
    }

    fn row_info(&self, row: &str) -> RowInfo {
        let Some(model) = self.project.as_ref().map(Project::model) else {
            return RowInfo::default();
        };
        let folder = match explorer::kind_of(row) {
            NodeKind::Project => model.folder_of_row(row),
            _ => None,
        };
        let projects = self.discovered(row).to_vec();
        let mut actions = model.row_actions(row);
        if !projects.is_empty() && let Some(dir) = explorer::folder_of(row) {
            for project in &projects {
                let path = dir.join(&project.manifest);
                actions.push(RowAction::new(&format!("Open {}", project.manifest), crate::plugin::RowCommand::OpenFile(path)));
            }
        }
        RowInfo { projects, actions, file: model.file_of_row(row), folder }
    }

    fn plugin_tree(&self) -> Option<&PluginTree> {
        self.plugin_tree.as_ref()
    }

    fn has_terminals(&self) -> bool {
        self.project.as_ref().is_none_or(|project| project.model().has_terminals())
    }

    fn text_runner(&self) -> Option<TextRunner> {
        Some(self.project.as_ref()?.model().data()?.text_runner())
    }

    fn running(&self) -> Option<&Running> {
        self.running.as_ref()
    }

    fn plugin_work(&self) -> &PluginWork {
        &self.plugin_work
    }

    fn test_runs_shown(&self) -> Vec<TestRunSummary> {
        self.test_run_summaries()
    }

    fn test_commands_shown(&self) -> Vec<String> {
        self.test_commands()
    }

    fn added_test_commands_shown(&self) -> AddedTestCommands {
        self.added_test_commands()
    }

    fn test_machine_shown(&self) -> Option<String> {
        self.test_machine()
    }

    fn test_search_shown(&self) -> Option<TestSearchStatus> {
        self.test_search_status()
    }
}

/// What frontends read of `terminal`.
fn terminal_tab(terminal: &Terminal) -> TerminalTab {
    TerminalTab { id: terminal.id(), kind: terminal.kind.clone(), title: terminal.title.clone(), exit: terminal.exit(), size: terminal.size() }
}
