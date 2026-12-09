//! The engine's root: the projects open in code-code and one live workspace per
//! loaded project. Every frontend drives the same `Ide`: the desktop window, the
//! MCP server, and any other way of showing it.
//!
//! A project keeps its documents, terminals (and the processes in them) and
//! explorer state while another project is shown. Projects load the first time
//! they are shown or a caller names them.

mod dependencies;
mod project_paths;
mod worktrees;

use std::cell::RefCell;
use std::path::{Path, PathBuf};
use std::rc::Rc;

use anyhow::Context as _;

pub use worktrees::WorktreeSwitch;

use crate::events::{Event, Events};
use crate::git;
use crate::paths::{self, same_path};
use crate::plugin::{FOLDER_KIND, Plugins};
use crate::project;
use crate::runtime::{Model, WeakModel};
use crate::state::{AppState, SavedProject, SharedState};
use crate::workspace::{Focus, Workspace};

/// A project of the list, and its workspace once loaded.
pub struct ProjectEntry {
    path: PathBuf,
    /// The kind of project: a plugin's, or `folder`.
    kind: String,
    name: String,
    /// Git branch, or the parent folder, to tell worktrees of one solution apart.
    detail: String,
    workspace: Option<Model<Workspace>>,
}

impl ProjectEntry {
    fn new(path: PathBuf, kind: &str) -> Self {
        let path = paths::canonical_or_normalized(&path);
        // A folder by its name, a project file by its name without the extension.
        let name = if path.is_dir() { path.file_name() } else { path.file_stem() };
        let name = name.map(|n| n.to_string_lossy().into_owned()).unwrap_or_else(|| path.display().to_string());
        Self { detail: describe(&path), name, path, kind: kind.to_string(), workspace: None }
    }

    /// What was opened: a project file, or the folder.
    pub fn path(&self) -> &Path {
        &self.path
    }

    /// The kind of project: a plugin's, or `folder`.
    pub fn kind(&self) -> &str {
        &self.kind
    }

    pub fn name(&self) -> &str {
        &self.name
    }

    /// The git branch of the project's folder.
    pub fn detail(&self) -> &str {
        &self.detail
    }

    /// The project's workspace, once loaded.
    pub fn workspace(&self) -> Option<&Model<Workspace>> {
        self.workspace.as_ref()
    }

    /// The folder holding the project's files: the folder opened, or the project file's.
    pub fn dir(&self) -> &Path {
        if self.path.is_dir() {
            &self.path
        } else {
            self.path.parent().unwrap_or(&self.path)
        }
    }

    /// Save the project's session and end its processes, when it was loaded.
    fn shutdown(self) {
        if let Some(workspace) = self.workspace {
            workspace.update(Workspace::shutdown);
        }
    }
}

pub struct Ide {
    /// This engine, for the tasks it starts.
    this: WeakModel<Ide>,
    events: Events,
    state: SharedState,
    /// The kinds of project the app knows, registered when it started.
    plugins: Plugins,
    projects: Vec<ProjectEntry>,
    active: Option<usize>,
    /// The start page's workspace, while a frontend shows it (no project is open).
    start: Option<Model<Workspace>>,
    /// The kinds of project whose tools have been checked for (and installed) this session.
    tools_checked: Vec<String>,
}

impl Ide {
    /// The engine, knowing the kinds of project `plugins` open, with the projects of
    /// the last session listed (none loaded yet).
    pub fn new(plugins: Plugins) -> Model<Ide> {
        let state: SharedState = Rc::new(RefCell::new(AppState::load()));
        let mut saved = {
            let s = state.borrow();
            let mut saved = s.projects.clone();
            // First run with projects: start from the last solution.
            if saved.is_empty() {
                saved.extend(s.recent.first().map(|path| SavedProject { path: path.clone(), kind: plugins.kind_of(path).to_string() }));
            }
            saved
        };
        saved.retain(|p| p.path.exists());
        // A plain folder opens with the plugin that claims it now, if one has come since.
        let kind_now = |p: &SavedProject| match p.kind.as_str() {
            FOLDER_KIND => plugins.kind_of(&p.path).to_string(),
            kind => kind.to_string(),
        };
        let projects = saved.iter().map(|p| ProjectEntry::new(p.path.clone(), &kind_now(p))).collect();
        Model::new_cyclic(|this| Self { this, events: Events::default(), state, plugins, projects, active: None, start: None, tools_checked: Vec::new() })
    }

    /// Show `open` (a project file or folder), else the project shown last, else the
    /// first one; and install the tools the listed projects' plugins need.
    pub fn restore(&mut self, open: Option<PathBuf>) -> anyhow::Result<()> {
        let restored = match open {
            Some(path) => self.open_project(path.clone()).map(|_| ()).with_context(|| format!("Could not open {}", path.display())),
            None => {
                let last_active = self.state.borrow().active_project.clone();
                let ix = last_active
                    .and_then(|a| self.projects.iter().position(|p| same_path(&p.path, &a)))
                    .or((!self.projects.is_empty()).then_some(0));
                match ix {
                    Some(ix) => {
                        let path = self.projects[ix].path.clone();
                        self.activate(ix).with_context(|| format!("Could not open {}", path.display()))
                    }
                    None => Ok(()),
                }
            }
        };
        self.install_missing_tools();
        restored
    }

    /// The kinds of project the app knows.
    pub fn plugins(&self) -> &Plugins {
        &self.plugins
    }

    /// Where the engine says what changed.
    pub fn events(&self) -> &Events {
        &self.events
    }

    /// The settings remembered between sessions.
    pub fn state(&self) -> &SharedState {
        &self.state
    }

    pub fn projects(&self) -> &[ProjectEntry] {
        &self.projects
    }

    /// The index of the project shown; `None` shows the start page.
    pub fn active(&self) -> Option<usize> {
        self.active
    }

    /// The workspace shown: the active project's, else the start page's while it exists.
    pub fn current(&self) -> Option<Model<Workspace>> {
        match self.active {
            Some(ix) => self.projects[ix].workspace.clone(),
            None => self.start.clone(),
        }
    }

    /// Every loaded workspace, the start page's included.
    pub fn loaded(&self) -> Vec<Model<Workspace>> {
        self.projects.iter().filter_map(|p| p.workspace.clone()).chain(self.start.clone()).collect()
    }

    /// The start page's workspace (a shell, no project), made the first time a frontend
    /// shows it; it ends when a project is shown.
    pub fn start_workspace(&mut self) -> Model<Workspace> {
        if let Some(start) = &self.start {
            return start.clone();
        }
        let start = self.new_workspace(None);
        start.update(|w| w.request_focus(Focus::Default));
        self.start = Some(start.clone());
        start
    }

    fn new_workspace(&self, project: Option<project::Project>) -> Model<Workspace> {
        let (events, state) = (self.events.clone(), self.state.clone());
        Model::new_cyclic(|this| Workspace::new(this, project, events, state))
    }

    /// The workspace of the project at `ix`, loading it the first time.
    pub fn loaded_workspace(&mut self, ix: usize) -> anyhow::Result<Model<Workspace>> {
        anyhow::ensure!(ix < self.projects.len(), "No project {ix}");
        if self.projects[ix].workspace.is_none() {
            let opened = self.plugins.open(&self.projects[ix].path, &self.projects[ix].kind)?;
            self.attach(ix, opened);
            self.changed();
        }
        Ok(self.projects[ix].workspace.clone().expect("attached above"))
    }

    fn attach(&mut self, ix: usize, opened: project::Project) {
        let (path, name) = (opened.path().to_path_buf(), opened.name().to_string());
        let workspace = self.new_workspace(Some(opened));
        let project = &mut self.projects[ix];
        project.path = path;
        project.name = name;
        project.workspace = Some(workspace);
    }

    /// Show the project at `ix`, loading it the first time.
    pub fn activate(&mut self, ix: usize) -> anyhow::Result<()> {
        let workspace = self.loaded_workspace(ix)?;
        if let Some(start) = self.start.take() {
            start.update(Workspace::shutdown);
        }
        self.active = Some(ix);
        let project = &mut self.projects[ix];
        project.detail = describe(&project.path);
        workspace.update(|w| w.request_focus(Focus::Default));
        self.persist();
        self.changed();
        Ok(())
    }

    /// Open (or show, if open) the project at `path` and return its index: as the
    /// project of the plugin that claims it, else as a folder.
    pub fn open_project(&mut self, path: PathBuf) -> anyhow::Result<usize> {
        let path = paths::canonical_or_normalized(&path);
        if let Some(ix) = self.projects.iter().position(|p| same_path(&p.path, &path)) {
            self.activate(ix)?;
            return Ok(ix);
        }
        let opened = self.plugins.open(&path, self.plugins.kind_of(&path))?;
        // Opening spells the path canonically, which may name a project open already.
        if let Some(ix) = self.projects.iter().position(|p| same_path(&p.path, opened.path())) {
            self.activate(ix)?;
            return Ok(ix);
        }
        self.projects.push(ProjectEntry::new(opened.path().to_path_buf(), opened.kind()));
        let ix = self.projects.len() - 1;
        self.attach(ix, opened);
        self.activate(ix)?;
        self.install_missing_tools();
        Ok(ix)
    }

    /// Close the project at `ix`, unsaved changes or not (frontends ask first), and
    /// show its neighbour when it was shown. Fails when the neighbour cannot load.
    pub fn close_project(&mut self, ix: usize) -> anyhow::Result<()> {
        if ix >= self.projects.len() {
            return Ok(());
        }
        let was_active = self.active == Some(ix);
        self.detach_project(ix);
        let shown = match was_active && !self.projects.is_empty() {
            true => self.activate(ix.min(self.projects.len() - 1)),
            false => Ok(()),
        };
        self.persist();
        self.changed();
        shown
    }

    /// Take the project at `ix` out of the list and shut its workspace down. `active`
    /// keeps naming the same project, or `None` when it was this one.
    fn detach_project(&mut self, ix: usize) {
        self.projects.remove(ix).shutdown();
        self.active = match self.active {
            Some(a) if a == ix => None,
            Some(a) if a > ix => Some(a - 1),
            other => other,
        };
    }

    /// Save which projects are listed and which one is shown.
    pub fn persist(&self) {
        let mut state = self.state.borrow_mut();
        state.projects = self.projects.iter().map(|p| SavedProject { path: p.path.clone(), kind: p.kind.clone() }).collect();
        state.active_project = self.active.map(|ix| self.projects[ix].path.clone());
        state.save();
    }

    /// Remember the session and end every process of every project: the app is quitting.
    pub fn shutdown(&mut self) {
        self.persist();
        for workspace in self.loaded() {
            workspace.update(Workspace::shutdown);
        }
    }

    /// Show `status` in the status bar of the workspace shown.
    pub fn show_status(&self, status: impl Into<String>) {
        if let Some(workspace) = self.current() {
            workspace.update(|w| w.set_status(status));
        }
    }

    fn changed(&self) {
        self.events.emit(Event::ProjectsChanged);
    }
}

/// How callers name projects: by path, name or branch.
impl Ide {
    /// The index of the project `query` names, or of the active one when it names none.
    pub fn project_index(&self, query: Option<&str>) -> anyhow::Result<usize> {
        match query {
            Some(query) => self.find_project(query),
            None => self.active.ok_or_else(|| anyhow::anyhow!("No project is open in code-code")),
        }
    }

    /// The workspace of the project `query` names (the active one when it names none), loaded if needed.
    pub fn resolve(&mut self, query: Option<&str>) -> anyhow::Result<Model<Workspace>> {
        let ix = self.project_index(query)?;
        self.loaded_workspace(ix)
    }

    pub fn find_project(&self, query: &str) -> anyhow::Result<usize> {
        project_paths::find(&self.projects, query)
    }

    /// The project named by `query`, else the one whose folder holds `path` (the innermost
    /// one if several do), else the active one.
    pub fn project_for_path(&self, path: &Path, query: Option<&str>) -> anyhow::Result<usize> {
        if let Some(query) = query {
            return self.find_project(query);
        }
        self.projects
            .iter()
            .enumerate()
            .filter_map(|(ix, p)| Some(p.dir()).filter(|dir| paths::relative_to(path, dir).is_some()).map(|dir| (ix, dir.as_os_str().len())))
            .max_by_key(|(_, len)| *len)
            .map(|(ix, _)| ix)
            .or(self.active)
            .ok_or_else(|| anyhow::anyhow!("No project is open"))
    }
}

/// The git branch of the folder holding `path` (worktrees included), else that folder's parent name.
fn describe(path: &Path) -> String {
    let dir = if path.is_dir() { path } else { path.parent().unwrap_or(path) };
    git::current_branch(dir).unwrap_or_default()
}
