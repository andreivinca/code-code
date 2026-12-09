//! The window root: the Projects panel on the left and one live workspace per open project.
//!
//! A project keeps its documents, terminals (and the processes in them) and explorer state
//! while another project is shown. Projects load the first time they are selected.

mod dependencies;
mod project_paths;
mod projects_panel;
mod terminal_tools;
mod tools;
mod worktrees;

use std::cell::RefCell;
use std::path::{Path, PathBuf};
use std::rc::Rc;

use gpui_kit::*;

pub use projects_panel::ProjectsPanel;

use crate::git;
use crate::paths::same_path;
use crate::project::{self, ProjectKind};
use crate::state::{AppState, SavedProject, SharedState};
use crate::ui::prompts::{self, SaveChoice};
use crate::workspace::{Workspace, WorkspaceEvent};

struct Project {
    path: PathBuf,
    kind: ProjectKind,
    name: SharedString,
    /// Git branch, or the parent folder, to tell worktrees of one solution apart.
    detail: SharedString,
    workspace: Option<Entity<Workspace>>,
    _observe: Option<Subscription>,
}

impl Project {
    fn new(path: PathBuf, kind: ProjectKind) -> Self {
        let path = crate::paths::canonical_or_normalized(&path);
        let name = match kind {
            ProjectKind::Folder => path.file_name(),
            ProjectKind::DotNet => path.file_stem(),
        };
        let name = name.map(|n| n.to_string_lossy().into_owned()).unwrap_or_else(|| path.display().to_string());
        Self { detail: describe(&path), name: name.into(), path, kind, workspace: None, _observe: None }
    }

    /// The folder holding the project's files.
    fn dir(&self) -> &Path {
        match self.kind {
            ProjectKind::Folder => &self.path,
            ProjectKind::DotNet => self.path.parent().unwrap_or(&self.path),
        }
    }

    /// Save the project's session and end its processes, when it was loaded.
    fn shutdown(self, cx: &mut App) {
        if let Some(workspace) = self.workspace {
            workspace.update(cx, |w, cx| w.shutdown(cx));
        }
    }
}

pub struct Shell {
    state: SharedState,
    panel: Entity<ProjectsPanel>,
    projects: Vec<Project>,
    active: Option<usize>,
    /// The start page, shown while no project is open.
    start: Option<Entity<Workspace>>,
    /// Whether the .NET tools have been checked for (and installed) this session.
    dotnet_tools_checked: bool,
}

impl Shell {
    pub fn new(open: Option<PathBuf>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let state: SharedState = Rc::new(RefCell::new(AppState::load()));
        let weak = cx.weak_entity();
        let panel = cx.new(|_| ProjectsPanel::new(weak, state.clone()));

        let (mut saved, last_active) = {
            let s = state.borrow();
            let mut saved = s.projects.clone();
            // First run with projects: start from the last solution.
            if saved.is_empty() {
                saved.extend(s.recent.first().map(|path| SavedProject { path: path.clone(), kind: ProjectKind::of(path) }));
            }
            (saved, s.active_project.clone())
        };
        saved.retain(|p| p.path.exists());

        let projects = saved.into_iter().map(|p| Project::new(p.path, p.kind)).collect();
        let mut this = Self { state, panel, projects, active: None, start: None, dotnet_tools_checked: false };
        this.install_close_guard(window, cx);
        let mcp_error = this.start_mcp(window, cx).err();
        match open {
            Some(path) => this.open_project(path, window, cx),
            None => {
                let ix = last_active
                    .and_then(|a| this.projects.iter().position(|p| same_path(&p.path, &a)))
                    .or((!this.projects.is_empty()).then_some(0));
                match ix {
                    Some(ix) => this.activate(ix, window, cx),
                    None => this.show_start(window, cx),
                }
            }
        }
        if let (Some(error), Some(workspace)) = (mcp_error, this.current()) {
            workspace.update(cx, |w, cx| w.set_status(error, cx));
        }
        this.install_missing_tools(cx);
        this
    }

    fn loaded_workspace(&mut self, ix: usize, window: &mut Window, cx: &mut Context<Self>) -> anyhow::Result<Entity<Workspace>> {
        if self.projects[ix].workspace.is_none() {
            let opened = project::Project::open(&self.projects[ix].path, self.projects[ix].kind)?;
            self.attach(ix, opened, window, cx);
            cx.notify();
        }
        Ok(self.projects[ix].workspace.clone().expect("attached above"))
    }

    fn current(&self) -> Option<Entity<Workspace>> {
        match self.active {
            Some(ix) => self.projects[ix].workspace.clone(),
            None => self.start.clone(),
        }
    }

    fn loaded(&self) -> Vec<Entity<Workspace>> {
        self.projects.iter().filter_map(|p| p.workspace.clone()).chain(self.start.clone()).collect()
    }

    /// A workspace whose requests to open and close projects come back to the shell.
    fn new_workspace(&self, project: Option<project::Project>, window: &mut Window, cx: &mut Context<Self>) -> Entity<Workspace> {
        let (panel, state) = (self.panel.clone(), self.state.clone());
        let workspace = cx.new(|cx| Workspace::new(project, panel, state, window, cx));
        cx.subscribe_in(&workspace, window, Self::on_workspace_event).detach();
        workspace
    }

    fn on_workspace_event(&mut self, workspace: &Entity<Workspace>, event: &WorkspaceEvent, window: &mut Window, cx: &mut Context<Self>) {
        match event {
            WorkspaceEvent::OpenProject(path) => self.open_project(path.clone(), window, cx),
            WorkspaceEvent::CloseProject => self.close_project(workspace, window, cx),
        }
    }

    /// Show the project at `ix`, loading it the first time.
    pub fn activate(&mut self, ix: usize, window: &mut Window, cx: &mut Context<Self>) {
        if let Err(e) = self.loaded_workspace(ix, window, cx) {
            let path = self.projects[ix].path.clone();
            self.report_open_error(&path, &e, window, cx);
            return;
        }
        if let Some(start) = self.start.take() {
            start.update(cx, |w, cx| w.shutdown(cx));
        }
        self.active = Some(ix);
        let project = &mut self.projects[ix];
        project.detail = describe(&project.path);
        window.set_window_title(&format!("{} - code-code", project.name));
        if let Some(workspace) = project.workspace.clone() {
            workspace.update(cx, |w, cx| w.focus_default(window, cx));
        }
        self.persist();
        cx.notify();
    }

    fn attach(&mut self, ix: usize, opened: project::Project, window: &mut Window, cx: &mut Context<Self>) {
        let (path, name) = (opened.path().to_path_buf(), opened.name().to_string());
        let workspace = self.new_workspace(Some(opened), window, cx);
        let project = &mut self.projects[ix];
        project.path = path;
        project.name = name.into();
        // Redraw the Projects panel when a background project starts or stops running.
        project._observe = Some(cx.observe(&workspace, |_, _, cx| cx.notify()));
        project.workspace = Some(workspace);
    }

    /// Switch to `path` if it is already a project, otherwise add it.
    pub fn open_project(&mut self, path: PathBuf, window: &mut Window, cx: &mut Context<Self>) {
        if let Err(e) = self.try_open_project(path.clone(), window, cx) {
            self.report_open_error(&path, &e, window, cx);
        }
    }

    /// Tell the user a project did not open, and leave something on screen.
    fn report_open_error(&mut self, path: &Path, error: &anyhow::Error, window: &mut Window, cx: &mut Context<Self>) {
        let message = format!("Could not open {}", path.display());
        let _ = window.prompt(PromptLevel::Critical, &message, Some(&format!("{error:#}")), &["OK"], cx);
        if self.current().is_none() {
            self.show_start(window, cx);
        }
    }

    /// Open (or show, if open) the project at `path` and return its index: a folder
    /// opens as a folder, a `.sln`, `.slnx` or project file as a .NET solution.
    fn try_open_project(&mut self, path: PathBuf, window: &mut Window, cx: &mut Context<Self>) -> anyhow::Result<usize> {
        let path = crate::paths::canonical_or_normalized(&path);
        if let Some(ix) = self.projects.iter().position(|p| same_path(&p.path, &path)) {
            self.activate(ix, window, cx);
            return Ok(ix);
        }
        let kind = ProjectKind::of(&path);
        let opened = project::Project::open(&path, kind)?;
        // Opening spells the path canonically, which may name a project open already.
        if let Some(ix) = self.projects.iter().position(|p| same_path(&p.path, opened.path())) {
            self.activate(ix, window, cx);
            return Ok(ix);
        }
        self.projects.push(Project::new(opened.path().to_path_buf(), kind));
        let ix = self.projects.len() - 1;
        self.attach(ix, opened, window, cx);
        self.activate(ix, window, cx);
        self.install_missing_tools(cx);
        Ok(ix)
    }

    /// Close a project, asking first if it has unsaved changes.
    pub fn close_project(&mut self, workspace: &Entity<Workspace>, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(ix) = self.projects.iter().position(|p| p.workspace.as_ref() == Some(workspace)) {
            self.close_project_at(ix, window, cx);
        }
    }

    pub fn close_project_at(&mut self, ix: usize, window: &mut Window, cx: &mut Context<Self>) {
        let Some(project) = self.projects.get(ix) else { return };
        let dirty = project.workspace.as_ref().map_or(0, |w| w.read(cx).dirty_count());
        if dirty == 0 {
            self.remove_project(ix, window, cx);
            return;
        }
        let message = format!("Save changes to {dirty} file(s) in {} before closing it?", project.name);
        let answer = prompts::ask_to_save(&message, "Save All", window, cx);
        let path = project.path.clone();
        cx.spawn_in(window, async move |this, cx| {
            let choice = answer.await;
            if choice == SaveChoice::Cancel {
                return;
            }
            let _ = this.update_in(cx, |this, window, cx| {
                let Some(ix) = this.projects.iter().position(|p| p.path == path) else { return };
                if let (SaveChoice::Save, Some(workspace)) = (choice, this.projects[ix].workspace.clone()) {
                    workspace.update(cx, |w, cx| w.save_all(cx));
                }
                this.remove_project(ix, window, cx);
            });
        })
        .detach();
    }

    fn remove_project(&mut self, ix: usize, window: &mut Window, cx: &mut Context<Self>) {
        let was_active = self.active == Some(ix);
        self.detach_project(ix, cx);
        if was_active {
            if self.projects.is_empty() {
                self.show_start(window, cx);
            } else {
                self.activate(ix.min(self.projects.len() - 1), window, cx);
            }
        }
        self.persist();
        cx.notify();
    }

    /// Take the project at `ix` out of the list and shut its workspace down. `active`
    /// keeps naming the same project, or `None` when it was this one.
    fn detach_project(&mut self, ix: usize, cx: &mut Context<Self>) {
        self.projects.remove(ix).shutdown(cx);
        self.active = match self.active {
            Some(a) if a == ix => None,
            Some(a) if a > ix => Some(a - 1),
            other => other,
        };
    }

    fn show_start(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.active = None;
        if self.start.is_none() {
            self.start = Some(self.new_workspace(None, window, cx));
        }
        window.set_window_title("code-code");
        if let Some(start) = self.start.clone() {
            start.update(cx, |w, cx| w.focus_default(window, cx));
        }
        cx.notify();
    }

    fn persist(&self) {
        let mut state = self.state.borrow_mut();
        state.projects = self.projects.iter().map(|p| SavedProject { path: p.path.clone(), kind: p.kind }).collect();
        state.active_project = self.active.map(|ix| self.projects[ix].path.clone());
        state.save();
    }

    /// Ask before closing the window when any project has unsaved changes.
    fn install_close_guard(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let weak = cx.weak_entity();
        window.on_window_should_close(cx, move |window, cx| {
            let Some(this) = weak.upgrade() else { return true };
            this.read(cx).persist();
            let workspaces = this.read(cx).loaded();
            let dirty: usize = workspaces.iter().map(|w| w.read(cx).dirty_count()).sum();
            if dirty == 0 {
                for w in &workspaces {
                    w.update(cx, |w, cx| w.shutdown(cx));
                }
                return true;
            }
            let answer = prompts::ask_to_save(&format!("Save changes to {dirty} file(s) before closing?"), "Save All", window, cx);
            window
                .spawn(cx, async move |cx| {
                    let choice = answer.await;
                    if choice == SaveChoice::Cancel {
                        return;
                    }
                    let _ = cx.update(|window, cx| {
                        for w in &workspaces {
                            w.update(cx, |w, cx| {
                                if choice == SaveChoice::Save {
                                    w.save_all(cx);
                                }
                                w.shutdown(cx);
                            });
                        }
                        window.remove_window();
                    });
                })
                .detach();
            false
        });
    }
}

impl Render for Shell {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div().size_full().children(self.current())
    }
}

/// The git branch of the folder holding `path` (worktrees included), else that folder's parent name.
fn describe(path: &Path) -> SharedString {
    let dir = if path.is_dir() { path } else { path.parent().unwrap_or(path) };
    git::current_branch(dir)
        .unwrap_or_default()
        .into()
}
