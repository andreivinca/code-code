//! A workspace: one project's documents, terminals, build and run, debugging
//! and code intelligence, the same whichever frontend shows it or drives it.
//!
//! Each concern lives in its own file here: documents, build and run, the
//! debugger, breakpoints, the language server, terminals and the bottom panel,
//! changing files, watching the disk and the git branch. Frontends read a
//! workspace and call its methods; it says when it changed through
//! [`Event::WorkspaceChanged`] and keeps counters (revisions) of what they
//! must apply to their own views: replaced document text, caret moves, focus.

mod bottom_panel;
mod branch;
mod breakpoints;
mod code_intelligence;
mod command;
mod debug;
mod debug_control;
mod debug_view;
mod debug_watches;
mod documents;
mod files;
mod folder_changes;
mod frontends;
mod live_diagnostics;
mod navigation;
mod plugin_views;
mod project_actions;
mod refactoring;
mod run;
mod state;
mod symbol_edits;
mod symbols;
mod tab_list;
mod terminals;
#[cfg(test)]
mod test_support;
mod watch;

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use smol::channel::Sender;

pub use bottom_panel::{DEBUG_TAB_ID, PanelTab, PanelTabInfo, TabSelector, terminal_tab_id};
pub use code_intelligence::{Definition, Reference, ServerWork, SymbolReferences};
pub use command::{Command, Pending, RepoBranches, RepoChanges, Reply, SearchResults, TerminalAction};
pub use debug_control::{DebugApp, DebugState, DebugStatus, FrameValues, PausedApp, Step};
pub use debug_view::{DebugSection, DebugView, VariableRow, VariableTree};
pub use debug_watches::{WatchValue, WatchesReport};
pub use frontends::Navigate;
pub use documents::{Content, Document, FileView, ResultView, SaveError, SaveFailure, TextChanges, TextSource, Unsaved};
pub use live_diagnostics::{LiveDiagnostic, LiveDiagnostics, LiveSeverity};
pub use navigation::NavigationStatus;
pub use plugin_views::{GridEdit, PluginWork, Running, ViewTarget, result_view_id};
pub use refactoring::EditedFile;
pub use run::{BuildReport, BuildState, RunState};
pub use state::{ProjectInfo, RowInfo, TerminalTab, WorkspaceState};
pub use symbol_edits::{SymbolEdit, SymbolSpan, find_symbol};
pub use symbols::{FoundSymbol, OutlineSymbol};
pub use tab_list::TabList;

use crate::debugger::Breakpoints;
use crate::events::{Event, Events, FrontendId, WorkspaceId};
use crate::explorer::{self, Node};
use crate::plugin::ProjectModel;
use crate::plugin::view::PluginTree;
use crate::project::Project;
use crate::runtime::{Task, WeakModel};
use crate::state::SharedState;
use crate::terminal::Terminal;
use breakpoints::DebugMarks;
use code_intelligence::ServerState;
use debug::DebugSession;
use debug_view::DebugViewSource;
use navigation::NavigationHistory;
use run::RunSession;
use watch::{FsChange, IgnoredDirs, PendingFsChanges};

/// What should have the keyboard, as the engine last asked for it.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum Focus {
    /// The active document, else the workspace itself.
    #[default]
    Default,
    Document(crate::events::DocumentId),
    Terminal(crate::events::TerminalId),
    /// The workspace itself, so its key bindings work.
    Workspace,
}

/// Whose session a workspace keeps between runs of code-code: the open files, the
/// breakpoints, what its plugin remembers.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Session {
    /// A project of the list: its path's session. Opening it counts as opening it recently.
    Project,
    /// A chat thread's checkout of a project: the session of its path in the checkout.
    Checkout,
    /// A chat thread's own instance of a project, at the original's path: the thread's
    /// session, apart from the original's.
    Instance { thread: String },
}

pub struct Workspace {
    id: WorkspaceId,
    /// This workspace, for the tasks it starts.
    this: WeakModel<Workspace>,
    events: Events,
    state: SharedState,
    session: Session,
    project: Option<Project>,
    /// What frontends show of the project.
    project_info: Option<ProjectInfo>,
    /// The last scan of the project's files, and how many scans there have been.
    catalog: crate::plugin::discovery::Catalog,
    ignored_files: std::collections::HashSet<PathBuf>,
    explorer: Option<Node>,
    explorer_revision: u64,
    /// How many scans were asked for: only the last one asked shows, however late the
    /// earlier ones arrive.
    scanning: bool,
    scans_asked: u64,
    /// How many refreshes of the project's model were asked for: only the last one's
    /// result is taken.
    refreshes_asked: u64,
    /// Grows whenever what the project's plugin says about the explorer's rows may
    /// have changed: a scan arrived, or its model changed.
    rows_revision: u64,
    docs: frontends::Documents,
    clients: std::collections::HashMap<FrontendId, frontends::Editors>,
    local_editors: Option<(FrontendId, frontends::Editors)>,
    recent_editors: Vec<FrontendId>,
    debug_owner: Option<FrontendId>,
    viewers: std::collections::HashMap<FrontendId, std::rc::Weak<Navigate>>,
    navigation: NavigationHistory,
    terminals: TabList<Terminal>,
    bottom_panel_visible: bool,
    /// The terminal panel shows its Debug tab, rather than a terminal, while debugging.
    debug_tab_active: bool,
    /// The plugin's tree, for a project that shows one in place of its files.
    plugin_tree: Option<PluginTree>,
    /// The id the next result of a document's run gets.
    next_result_view: u64,
    /// The text of the plugin that runs now (a query).
    running: Option<Running>,
    plugin_work: PluginWork,
    run: RunSession,
    /// The apps F5 started under the debugger.
    debug: DebugSession,
    /// Breakpoints and the current statement, which the editors draw.
    marks: DebugMarks,
    /// Call stack, locals and watch values of the paused app.
    debug_view: DebugView,
    /// The debugger the Debug tab's rows are read from.
    debug_source: DebugViewSource,
    /// The expressions the Debug tab's Watch section evaluates.
    watches: Vec<String>,
    /// The project's language server, once a document it reads has been opened.
    code_intelligence: ServerState,
    /// Grows whenever the references the language server finds may have changed.
    references_revision: u64,
    /// Grows whenever the language server is to be asked what problems it finds.
    diagnostics_asked: u64,
    status: String,
    fs_events: Sender<FsChange>,
    /// The file system changes the watcher saw that the workspace has not taken yet.
    fs_pending: PendingFsChanges,
    watcher: Option<notify::RecommendedWatcher>,
    /// What the watcher ignores besides build output.
    ignored_dirs: IgnoredDirs,
    /// Git branch of the solution's folder, for the status bar; `None` outside a repository.
    branch: Option<String>,
    branch_poll: Option<Task<()>>,
    /// What should have the keyboard, and how many times focus was asked for.
    focus: (Focus, u64),
    /// The file to show in the explorer, and how many times one was asked for.
    reveal: (Option<PathBuf>, u64),
    _tasks: Vec<Task<()>>,
}

impl Workspace {
    /// A project's workspace, keeping `session`, with a shell in its terminal panel.
    /// `project` is `None` only for the start page a frontend shows while no project is open.
    pub(crate) fn new(this: WeakModel<Workspace>, project: Option<Project>, session: Session, events: Events, state: SharedState) -> Self {
        let (fs_events, fs_task) = Self::listen_for_fs_changes(this.clone());
        let mut workspace = Self {
            id: WorkspaceId::next(),
            this,
            events,
            state,
            session,
            project: None,
            project_info: None,
            catalog: Default::default(),
            ignored_files: Default::default(),
            explorer: None,
            explorer_revision: 0,
            scanning: false,
            scans_asked: 0,
            refreshes_asked: 0,
            rows_revision: 0,
            docs: frontends::Documents::default(),
            clients: Default::default(),
            local_editors: None,
            recent_editors: Vec::new(),
            debug_owner: None,
            viewers: Default::default(),
            navigation: NavigationHistory::default(),
            terminals: TabList::default(),
            bottom_panel_visible: true,
            debug_tab_active: false,
            plugin_tree: None,
            next_result_view: 0,
            running: None,
            plugin_work: PluginWork::default(),
            run: RunSession::default(),
            debug: DebugSession::default(),
            marks: DebugMarks::default(),
            debug_view: DebugView::default(),
            debug_source: DebugViewSource::default(),
            watches: Vec::new(),
            code_intelligence: ServerState::default(),
            references_revision: 0,
            diagnostics_asked: 0,
            status: "Ready".into(),
            fs_events,
            fs_pending: PendingFsChanges::default(),
            watcher: None,
            ignored_dirs: IgnoredDirs::default(),
            branch: None,
            branch_poll: None,
            focus: (Focus::Default, 0),
            reveal: (None, 0),
            _tasks: vec![fs_task],
        };
        if let Some(project) = project {
            workspace.load_project(project);
        }
        // The first shell is there to use; the bottom panel stays as the session left it.
        let _ = workspace.new_shell();
        workspace
    }

    pub fn id(&self) -> WorkspaceId {
        self.id
    }

    /// Remember the session and end every process this project started.
    pub(crate) fn shutdown(&mut self) {
        self.persist();
        self.end_debugging();
        self.kill_all_terminals();
        self.stop_language_server();
        self.watcher = None;
        self.branch_poll = None;
    }

    /// Tell the frontends to read this workspace again.
    fn changed(&self) {
        self.events.emit(Event::WorkspaceChanged(self.id));
    }

    /// Ask the frontends to give `target` the keyboard.
    pub fn request_focus(&mut self, target: Focus) {
        self.focus = (target, self.focus.1 + 1);
        self.changed();
    }

    /// Ask the frontends to show `path` in the explorer, selected; the active
    /// document when `None`. Returns the file shown.
    pub fn reveal_in_explorer(&mut self, path: Option<&Path>) -> anyhow::Result<PathBuf> {
        let path = match path {
            Some(path) => path.to_path_buf(),
            None => self.docs.tabs.active().map(|doc| doc.path.clone()).ok_or_else(|| anyhow::anyhow!("No file is open; give a `path`"))?,
        };
        let root = self.explorer.as_ref().ok_or_else(|| anyhow::anyhow!("The explorer has not listed the project's files yet"))?;
        anyhow::ensure!(explorer::ancestors_of(root, &explorer::file_id(&path), &mut Vec::new()), "The explorer does not list {}", path.display());
        self.reveal = (Some(path.clone()), self.reveal.1 + 1);
        self.changed();
        Ok(path)
    }

    pub fn set_status(&mut self, status: impl Into<String>) {
        self.status = status.into();
        self.changed();
    }

    /// Tell the user something failed: in the status bar, and as an error the
    /// frontends show until it is dismissed, titled with the project's name.
    pub fn report_error(&mut self, message: impl Into<String>) {
        let message = message.into();
        let title = self.project_info().map_or_else(|| "code-code".to_string(), |project| project.name.clone());
        self.events.emit(Event::Error { workspace: Some(self.id), title, message: message.clone() });
        self.set_status(message);
    }

    /// Tell the user `message` as [`Self::report_error`] does, and make it the error to return.
    fn reported(&mut self, message: impl Into<String>) -> anyhow::Error {
        let message = message.into();
        self.report_error(message.clone());
        anyhow::anyhow!(message)
    }

    pub fn project(&self) -> Option<&Project> {
        self.project.as_ref()
    }

    /// The project's model, to change it; what it says about the explorer's rows
    /// may change with it.
    fn project_model_mut(&mut self) -> Option<&mut dyn ProjectModel> {
        self.rows_revision += 1;
        self.project.as_mut().map(Project::model_mut)
    }

    /// Grows whenever what the project's plugin says about the explorer's rows
    /// ([`WorkspaceState::row_info`]) may have changed.
    pub fn rows_revision(&self) -> u64 {
        self.rows_revision
    }

    fn load_project(&mut self, mut project: Project) {
        let (path, dir) = (project.path().to_path_buf(), project.dir().to_path_buf());
        if self.session == Session::Project {
            self.state.borrow_mut().add_recent(path.clone());
        }
        let saved = {
            let state = self.state.borrow();
            let saved = match &self.session {
                Session::Instance { thread } => state.thread_project(&path, thread),
                Session::Project | Session::Checkout => state.project(&path),
            };
            saved.cloned().unwrap_or_default()
        };
        project.model_mut().restore(&saved.settings);
        project.make.restore(&saved.settings);
        self.bottom_panel_visible = !saved.bottom_panel_hidden;
        self.marks.breakpoints = Breakpoints::from_saved(&saved.breakpoints);
        self.watches = saved.watches.clone();
        self.refresh_watches();

        self.watch(&project);
        self.project_info = Some(ProjectInfo::of(&project));
        self.project = Some(project);
        self.refresh_make();
        self.status = "Ready".into();
        self.watch_branch(dir);
        self.rescan_tree();
        self.start_plugin_tree();

        for file in saved.open_files.iter().filter(|f| f.exists()) {
            self.open_file(file, false);
        }
        if let Some(active) = saved.active_file && let Some(ix) = self.docs.tabs.position(|d| d.path == active) {
            self.docs.tabs.activate(ix);
        }
        self.navigation = NavigationHistory::default();
        self.state.borrow().save_or_report(&self.events);
        self.changed();
    }

    pub(crate) fn persist(&mut self) {
        let Some(project) = &self.project else {
            return;
        };
        // Diff tabs, views and scratch texts are not files; they are not restored.
        let (open_files, active_file) = self.local_files();
        let breakpoints = self.marks.breakpoints.to_saved();
        let watches = self.watches.clone();
        let mut state = self.state.borrow_mut();
        let entry = match &self.session {
            Session::Instance { thread } => state.thread_project_mut(project.path(), thread),
            Session::Project | Session::Checkout => state.project_mut(project.path()),
        };
        project.model().save(&mut entry.settings);
        project.make.save(&mut entry.settings);
        entry.open_files = open_files;
        entry.active_file = active_file;
        entry.breakpoints = breakpoints;
        entry.watches = watches;
        entry.bottom_panel_hidden = !self.bottom_panel_visible;
        state.save_or_report(&self.events);
    }

    /// The folder holding the project's files, else the home folder.
    fn base_dir(&self) -> PathBuf {
        self.project
            .as_ref()
            .map(|p| p.dir().to_path_buf())
            .or_else(dirs::home_dir)
            .unwrap_or_else(|| PathBuf::from("."))
    }
}
