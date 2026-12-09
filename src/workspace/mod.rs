//! The main window: toolbar, editor tabs, Solution Explorer, terminal tabs and status bar.
//!
//! `Workspace` is one project's view and state. Each of its concerns lives in its
//! own file here: documents, build and run, terminals, watching the disk, and the
//! parts of the window (title bar, editor area, side panel, status bar).

mod actions;
mod branch;
mod breakpoints;
mod csharp;
mod debug;
mod debug_watches;
mod documents;
mod editor_area;
mod explorer_edit;
mod explorer_view;
mod navigation;
mod overlays;
mod report;
mod run;
mod side_panel;
mod status_bar;
mod tab_list;
mod terminal_control;
mod terminals;
mod title_bar;
mod watch;

use std::path::PathBuf;
use std::rc::Rc;

use gpui_kit::component::{ActiveTheme as _, h_flex, h_resizable, resizable_panel, v_flex, v_resizable};
use gpui_kit::*;
use smol::channel::Sender;

pub use actions::bind_keys;
pub use debug::Step;
pub use run::{BuildScope, RunState};

use crate::debugger::Breakpoints;
use crate::dotnet::Solution;
use crate::panels::changes::{ChangesEvent, ChangesPanel};
use crate::panels::debug::{DebugPanel, DebugPanelEvent};
use crate::panels::search::{SearchEvent, SearchPanel};
use crate::project::Project;
use crate::shell::ProjectsPanel;
use crate::state::SharedState;
use crate::ui::status_bar::PopupAnchor;
use breakpoints::SharedMarks;
use csharp::SharedServer;
use debug::DebugSession;
use documents::Doc;
use explorer_view::ExplorerTree;
use navigation::NavigationHistory;
use overlays::{OpenPalette, StatusPopup};
use run::{RunSession, Startup};
use side_panel::RightTab;
use tab_list::TabList;
use terminals::TermTab;
use watch::{FsChange, IgnoredDirs};

/// What a workspace asks of the shell, which owns the list of projects.
pub enum WorkspaceEvent {
    /// Open the solution at this path, or this folder, as a project.
    OpenProject(PathBuf),
    /// Close this workspace's project.
    CloseProject,
}

pub struct Workspace {
    focus: FocusHandle,
    project: Option<Project>,
    explorer: ExplorerTree,
    docs: TabList<Doc>,
    doc_tabs_scroll: ScrollHandle,
    navigation: NavigationHistory,
    terminals: TabList<TermTab>,
    show_terminal: bool,
    /// The terminal panel shows its Debug tab, rather than a terminal, while debugging.
    debug_tab_active: bool,
    configuration: String,
    startup: Option<Startup>,
    run: RunSession,
    /// The apps F5 started under the debugger.
    debug: DebugSession,
    /// Breakpoints and the current statement, which the editors draw.
    marks: SharedMarks,
    /// Call stack and locals of the paused app.
    debug_panel: Entity<DebugPanel>,
    /// The expressions the Debug tab's Watch section evaluates.
    watches: Vec<String>,
    /// The C# language server, once a C# document has been opened.
    csharp: SharedServer,
    status: SharedString,
    state: SharedState,
    projects_panel: Entity<ProjectsPanel>,
    fs_events: Sender<FsChange>,
    watcher: Option<notify::RecommendedWatcher>,
    /// What the watcher ignores besides build output.
    ignored_dirs: IgnoredDirs,
    /// Git branch of the solution's folder, for the status bar; `None` outside a repository.
    branch: Option<SharedString>,
    branch_poll: Option<Task<()>>,
    /// Where the branch button is, for the picker that opens above it.
    branch_anchor: PopupAnchor,
    status_details_anchor: PopupAnchor,
    /// The palette across the window while one is open (Go to File).
    palette: Option<OpenPalette>,
    /// The popup a status bar button opened, while it is open (the branch picker).
    status_popup: Option<StatusPopup>,
    right_tab: RightTab,
    search: Entity<SearchPanel>,
    /// Git changes of the solution's repository (created with the solution).
    changes: Option<(Entity<ChangesPanel>, Subscription)>,
    _subscriptions: Vec<Subscription>,
}

impl EventEmitter<WorkspaceEvent> for Workspace {}

impl Workspace {
    /// A project's workspace. `project` is `None` only for the start page shown when no project is open.
    pub fn new(
        project: Option<Project>,
        projects_panel: Entity<ProjectsPanel>,
        state: SharedState,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let fs_events = Self::listen_for_fs_changes(window, cx);

        let base = project.as_ref().map(|p| p.dir().to_path_buf()).unwrap_or_default();
        let search = cx.new(|cx| SearchPanel::new(base, window, cx));
        let search_events = cx.subscribe_in(&search, window, |this, _, event: &SearchEvent, window, cx| match event {
            SearchEvent::OpenAt(path, line, column, len) => {
                this.open_at(path, *line, *column, window, cx);
                this.select_from_cursor(*len, cx);
            }
        });

        let debug_panel = cx.new(|cx| DebugPanel::new(window, cx));
        let debug_events = cx.subscribe_in(&debug_panel, window, |this, _, event: &DebugPanelEvent, window, cx| {
            this.on_debug_panel_event(event, window, cx);
        });

        let quit = cx.on_app_quit(|this, cx| {
            this.end_debugging(cx);
            this.kill_all_terminals(cx);
            this.stop_csharp_server();
            this.persist();
            async {}
        });

        let mut this = Self {
            focus: cx.focus_handle(),
            project: None,
            explorer: ExplorerTree::new(cx),
            docs: TabList::default(),
            doc_tabs_scroll: ScrollHandle::new(),
            navigation: NavigationHistory::default(),
            terminals: TabList::default(),
            show_terminal: true,
            debug_tab_active: false,
            configuration: "Debug".into(),
            startup: None,
            run: RunSession::default(),
            debug: DebugSession::default(),
            marks: SharedMarks::default(),
            debug_panel,
            watches: Vec::new(),
            csharp: SharedServer::default(),
            status: "Ready".into(),
            state,
            projects_panel,
            fs_events,
            watcher: None,
            ignored_dirs: IgnoredDirs::default(),
            branch: None,
            branch_poll: None,
            branch_anchor: PopupAnchor::default(),
            status_details_anchor: PopupAnchor::default(),
            palette: None,
            status_popup: None,
            right_tab: RightTab::Explorer,
            search,
            changes: None,
            _subscriptions: vec![quit, search_events, debug_events],
        };
        if let Some(project) = project {
            this.load_project(project, window, cx);
        }
        this.new_shell(cx);
        this
    }

    /// Remember the session and end every process this project started.
    pub fn shutdown(&mut self, cx: &mut Context<Self>) {
        self.persist();
        self.end_debugging(cx);
        self.kill_all_terminals(cx);
        self.stop_csharp_server();
        self.watcher = None;
        self.branch_poll = None;
        self.changes = None;
    }

    /// Focus the active document, or the workspace itself so its key bindings work.
    pub fn focus_default(&self, window: &mut Window, cx: &mut Context<Self>) {
        match self.docs.active_editor() {
            Some(editor) => editor.update(cx, |e, cx| e.focus(window, cx)),
            None => self.focus.focus(window, cx),
        }
    }

    /// Opening and closing projects is the shell's job; it hears about this once
    /// the workspace's own update is over.
    pub(super) fn open_project(&self, path: PathBuf, cx: &mut Context<Self>) {
        cx.emit(WorkspaceEvent::OpenProject(path));
    }

    pub fn set_status(&mut self, status: impl Into<SharedString>, cx: &mut Context<Self>) {
        self.status = status.into();
        cx.notify();
    }

    fn load_project(&mut self, project: Project, window: &mut Window, cx: &mut Context<Self>) {
        let (path, dir) = (project.path().to_path_buf(), project.dir().to_path_buf());
        self.state.borrow_mut().add_recent(path.clone());
        let saved = self.state.borrow().solution(&path).cloned().unwrap_or_default();
        if let Some(solution) = project.solution() {
            self.configuration = saved
                .configuration
                .clone()
                .filter(|c| solution.configurations.contains(c))
                .or_else(|| solution.configurations.first().cloned())
                .unwrap_or_else(|| "Debug".into());
            self.startup = Startup::restore(saved.startup.clone(), solution);
            self.marks.borrow_mut().breakpoints = Breakpoints::from_saved(&saved.breakpoints);
            self.watches = saved.watches.clone();
            self.show_watches(cx);
        }

        self.watch(&project);
        self.project = Some(project);
        self.status = "Ready".into();
        self.watch_branch(dir.clone(), cx);
        let changes = cx.new(|cx| ChangesPanel::new(dir, cx));
        let changes_events = cx.subscribe_in(&changes, window, |this, panel, event: &ChangesEvent, window, cx| match event {
            ChangesEvent::OpenDiff(change) => {
                if let Some(root) = panel.read(cx).root() {
                    this.open_diff(change.clone(), root, window, cx);
                }
            }
        });
        // Its badge and tab follow the panel's state.
        let changes_observer = cx.observe(&changes, |_, _, cx| cx.notify());
        self._subscriptions.push(changes_observer);
        self.changes = Some((changes, changes_events));
        self.rescan_tree(true, cx);

        for file in saved.open_files.iter().filter(|f| f.exists()) {
            self.open_file(file, false, window, cx);
        }
        if let Some(active) = saved.active_file {
            if let Some(ix) = self.docs.position(|d| d.path == active) {
                self.docs.activate(ix);
            }
        }
        self.navigation = NavigationHistory::default();
        self.state.borrow().save();
        cx.notify();
    }

    /// The .NET solution, when the project is one.
    pub(super) fn solution(&self) -> Option<&Rc<Solution>> {
        self.project.as_ref().and_then(Project::solution)
    }

    pub(super) fn persist(&mut self) {
        let Some(project) = &self.project else { return };
        let startup = self.startup.as_ref().zip(project.solution()).map(|(s, solution)| s.to_saved(solution));
        // Diff tabs are views of git state, not files; they are not restored.
        let open_files = self.docs.iter().filter(|d| !d.is_diff()).map(|d| d.path.clone()).collect();
        let active_file = self.docs.active().filter(|d| !d.is_diff()).map(|d| d.path.clone());
        let breakpoints = self.marks.borrow().breakpoints.to_saved();
        let watches = self.watches.clone();
        let mut state = self.state.borrow_mut();
        let entry = state.solution_mut(project.path());
        entry.configuration = Some(self.configuration.clone());
        entry.startup = startup;
        entry.open_files = open_files;
        entry.active_file = active_file;
        entry.breakpoints = breakpoints;
        entry.watches = watches;
        state.save();
    }
}

impl Focusable for Workspace {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl Render for Workspace {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let (background, foreground) = (cx.theme().background, cx.theme().foreground);
        let center = v_resizable("center")
            .child(resizable_panel().child(self.render_editor_area(cx)))
            .child(resizable_panel().size(px(240.)).visible(self.show_terminal).child(self.render_terminal_panel(cx)));
        let root = v_flex().relative().size_full().key_context("Workspace").track_focus(&self.focus).bg(background).text_color(foreground);
        Self::handle_actions(root, cx)
            .child(self.render_title_bar(cx))
            .child(
                h_flex()
                    .flex_1()
                    .min_h_0()
                    .child(self.projects_panel.clone())
                    .child(
                        div().flex_1().min_w_0().h_full().child(
                            h_resizable("main")
                                .child(resizable_panel().child(center))
                                .child(resizable_panel().size(px(340.)).size_range(px(180.)..px(900.)).child(self.render_right_panel(cx))),
                        ),
                    ),
            )
            .child(self.render_status_bar(cx))
            .children(self.render_status_popup(cx))
            .children(self.render_palette(cx))
    }
}
