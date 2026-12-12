//! The engine's root: the projects open in code-code and one live workspace per
//! loaded project. Every frontend drives the same `Ide`: the desktop window, the
//! MCP server, and any other way of showing it.
//!
//! A project keeps its documents, terminals (and the processes in them) and
//! explorer state while another project is shown. Projects load the first time
//! they are shown or a caller names them. A remote project runs on another machine
//! added here: its remote plugin connects to it the first time it is shown, and the
//! list follows the projects that machine has open (see [`crate::plugin::remote`]).

mod activity;
mod dependencies;
mod project_paths;
mod worktrees;

use std::cell::RefCell;
use std::path::{Path, PathBuf};
use std::rc::Rc;

use anyhow::Context as _;

pub use activity::{Activity, Happening, What};
pub use worktrees::WorktreeSwitch;

use crate::events::{Event, Events, FrontendId};
use crate::git;
use crate::handle::WorkspaceHandle;
use crate::paths::{self, same_path};
use crate::plugin::remote::{AgentTools, Found, RemoteMachine, RemoteProject, RemoteWorkspace, THROUGH, reached_through};
use crate::plugin::{FOLDER_KIND, Plugins};
use crate::project;
use crate::runtime::{self, Model, WeakModel};
use crate::state::{AppState, ChangesLayout, ProjectsFilter, ProjectsView, RightPanelTab, SavedProject, SavedRemote, SharedState};
use crate::workspace::{Focus, Workspace};

/// A project of the list, and its workspace once loaded.
pub struct ProjectEntry {
    /// What was opened: a project file, or the folder (where it runs, for a remote project).
    path: PathBuf,
    /// The folder holding the project's files.
    dir: PathBuf,
    /// The kind of project: a plugin's, or `folder`.
    kind: String,
    name: String,
    /// Git branch, or the parent folder, to tell worktrees of one solution apart.
    detail: String,
    workspace: Option<Model<Workspace>>,
    /// The workspace of a remote project, and the kind of its remote plugin.
    remote: Option<(String, Rc<dyn RemoteWorkspace>)>,
}

impl ProjectEntry {
    fn new(path: PathBuf, kind: &str) -> Self {
        let path = paths::canonical_or_normalized(&path);
        // A folder by its name, a project file by its name without the extension.
        let is_dir = path.is_dir();
        let name = if is_dir { path.file_name() } else { path.file_stem() };
        let name = name.map(|n| n.to_string_lossy().into_owned()).unwrap_or_else(|| path.display().to_string());
        let dir = if is_dir { path.clone() } else { path.parent().map_or_else(|| path.clone(), Path::to_path_buf) };
        Self { detail: describe(&path), name, dir, path, kind: kind.to_string(), workspace: None, remote: None }
    }

    /// A project that remote plugin `plugin` found or restored.
    fn from_remote(plugin: &str, project: RemoteProject) -> Self {
        let RemoteProject { info, workspace } = project;
        let remote = Some((plugin.to_string(), workspace));
        Self { path: info.path, dir: info.dir, kind: info.kind, name: info.name, detail: info.detail, workspace: None, remote }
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

    /// The project's workspace, once loaded; `None` for a remote project.
    pub fn workspace(&self) -> Option<&Model<Workspace>> {
        self.workspace.as_ref()
    }

    /// The workspace of a remote project.
    pub fn remote(&self) -> Option<&Rc<dyn RemoteWorkspace>> {
        self.remote.as_ref().map(|(_, workspace)| workspace)
    }

    /// The kind of the plugin a remote project comes from.
    pub fn remote_plugin(&self) -> Option<&str> {
        self.remote.as_ref().map(|(plugin, _)| plugin.as_str())
    }

    pub fn is_remote(&self) -> bool {
        self.remote.is_some()
    }

    /// The folder holding the project's files: the folder opened, or the project file's.
    pub fn dir(&self) -> &Path {
        &self.dir
    }

    /// The workspace as frontends hold it: once loaded, or always for a remote
    /// project; `frontend` is the frontend that will hold it.
    pub fn handle(&self, frontend: FrontendId) -> Option<WorkspaceHandle> {
        match (&self.workspace, self.remote()) {
            (Some(workspace), _) => Some(WorkspaceHandle::Local { workspace: workspace.clone(), frontend }),
            (None, Some(remote)) => Some(WorkspaceHandle::Remote(remote.clone())),
            (None, None) => None,
        }
    }

    /// What the state file keeps of the project.
    fn saved(&self) -> SavedProject {
        let remote = self.remote.as_ref().map(|(plugin, workspace)| SavedRemote { plugin: plugin.clone(), data: workspace.saved() });
        SavedProject { path: self.path.clone(), kind: self.kind.clone(), remote }
    }

    /// Save the project's session and end its processes, when it was loaded. A remote
    /// project goes on where it runs; this engine only stops showing it.
    fn shutdown(self) {
        if let Some(workspace) = self.workspace {
            workspace.update(Workspace::shutdown);
        }
        if let Some((_, remote)) = self.remote {
            remote.disconnect();
        }
    }
}

/// Another machine added here, and the kind of its remote plugin.
pub struct MachineEntry {
    plugin: String,
    machine: Rc<dyn RemoteMachine>,
}

impl MachineEntry {
    /// The kind of its remote plugin.
    pub fn plugin(&self) -> &str {
        &self.plugin
    }

    pub fn machine(&self) -> &Rc<dyn RemoteMachine> {
        &self.machine
    }

    pub fn name(&self) -> String {
        self.machine.name()
    }

    /// What people call it: the computer it said it is, else its own name, without
    /// the machines it is reached through.
    pub fn label(&self) -> String {
        self.machine.computer().unwrap_or_else(|| {
            let name = self.name();
            name.rsplit(THROUGH).next().unwrap_or(&name).to_string()
        })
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
    /// The other machines: those added here, then those they added, as they say; the
    /// list follows the projects of each.
    machines: Vec<MachineEntry>,
    /// The start page's workspace, while a frontend shows it (no project is open).
    start: Option<Model<Workspace>>,
    /// This machine's Lead: the one terminal, in no project, where the agent leading
    /// the work on this machine runs. Made, with its shell, the first time one asks for it.
    lead: Option<Model<Workspace>>,
    /// The kinds of project whose tools have been checked for (and installed) this session.
    tools_checked: Vec<String>,
    /// Who the frontend of this process (the window) is to its workspaces.
    frontend: FrontendId,
    /// What happened in the projects, for agents that wait for it.
    activity: Model<Activity>,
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
                saved.extend(s.recent.first().map(|path| SavedProject { path: path.clone(), kind: plugins.kind_of(path).to_string(), remote: None }));
            }
            saved
        };
        saved.retain(|p| p.remote.is_some() || p.path.exists());
        let events = Events::default();
        let machines: Vec<MachineEntry> = state.borrow().machines.iter().filter_map(|saved| restore_machine(&plugins, saved, &events)).collect();
        let on_machine = |entry: &ProjectEntry| entry.remote().is_none_or(|remote| machines.iter().any(|m| m.name() == remote.location()));
        // A plain folder opens with the plugin that claims it now, if one has come since.
        let kind_now = |p: &SavedProject| match p.kind.as_str() {
            FOLDER_KIND => plugins.kind_of(&p.path).to_string(),
            kind => kind.to_string(),
        };
        let projects = saved
            .iter()
            .filter_map(|p| match &p.remote {
                Some(remote) => restore_remote(&plugins, remote, &events),
                None => Some(ProjectEntry::new(p.path.clone(), &kind_now(p))),
            })
            .filter(on_machine)
            .collect();
        let activity = Model::new(Activity::default());
        let ide = Model::new_cyclic(|this| Self {
            this,
            events,
            state,
            plugins,
            projects,
            active: None,
            machines,
            start: None,
            lead: None,
            tools_checked: Vec::new(),
            frontend: FrontendId::next(),
            activity: activity.clone(),
        });
        activity::watch(&ide, &activity);
        let machines: Vec<_> = ide.read().machines.iter().map(|entry| entry.machine.clone()).collect();
        for machine in machines {
            follow_projects(ide.downgrade(), &machine);
            follow_machines(ide.downgrade(), &machine);
        }
        ide
    }

    /// Show `open` (a project file or folder), else the project shown last, else the
    /// first one; and install the tools the listed projects' plugins need. Projects of
    /// other machines are passed over: each connects when the user first shows it.
    pub fn restore(&mut self, open: Option<PathBuf>) -> anyhow::Result<()> {
        let restored = match open {
            Some(path) => self.open_project(path.clone()).map(|_| ()).with_context(|| format!("Could not open {}", path.display())),
            None => {
                let last_active = self.state.borrow().active_project.clone();
                let ix = last_active
                    .and_then(|a| self.projects.iter().position(|p| same_path(&p.path, &a) && !p.is_remote()))
                    .or_else(|| self.projects.iter().position(|p| !p.is_remote()));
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
        self.connect_shown();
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

    /// How the Projects panel shows the list.
    pub fn projects_view(&self) -> ProjectsView {
        let state = self.state.borrow();
        ProjectsView { filter: state.projects_filter.clone(), search: state.projects_search.clone() }
    }

    /// Show the list in the Projects panel as `view` says; remembered, but for the search.
    /// Showing the projects of another machine connects to it.
    pub fn set_projects_view(&mut self, view: ProjectsView) {
        let machine_changed = {
            let mut state = self.state.borrow_mut();
            let machine_changed = state.projects_filter != view.filter;
            state.projects_filter = view.filter;
            state.projects_search = view.search;
            if machine_changed {
                state.save();
            }
            machine_changed
        };
        if machine_changed {
            self.connect_shown();
        }
        self.changed();
    }

    /// Show the Lead of the machine added as `machine` in the Lead panel (this
    /// machine's for `None`), connecting to it; remembered. A Projects panel that
    /// follows the Lead shows that machine's projects from then on.
    pub fn show_lead(&mut self, machine: Option<&str>) -> anyhow::Result<()> {
        if let Some(name) = machine {
            anyhow::ensure!(self.machine(name).is_some(), "No machine {name} is added");
        }
        self.set_lead_machine(machine.map(str::to_string));
        Ok(())
    }

    /// Show the Lead of `machine`, one added (this machine's for `None`), and remember it.
    fn set_lead_machine(&mut self, machine: Option<String>) {
        {
            let mut state = self.state.borrow_mut();
            state.lead_machine = machine;
            state.save();
        }
        self.connect_shown();
        self.changed();
    }

    /// The other machines added, in the order they were added.
    pub fn machines(&self) -> &[MachineEntry] {
        &self.machines
    }

    /// The machine added as `name`.
    pub fn machine(&self, name: &str) -> Option<&Rc<dyn RemoteMachine>> {
        self.machines.iter().find(|entry| entry.name() == name).map(|entry| &entry.machine)
    }

    /// The machine whose projects the Projects panel shows; `None` for this one, or
    /// for all of them.
    pub fn machine_shown(&self) -> Option<&Rc<dyn RemoteMachine>> {
        match &self.state.borrow().projects_filter {
            Some(ProjectsFilter::Machine(name)) => self.machine(name),
            Some(ProjectsFilter::Lead) => self.lead_machine(),
            _ => None,
        }
    }

    /// The machine whose Lead the Lead panel shows; `None` for this one.
    pub fn lead_machine(&self) -> Option<&Rc<dyn RemoteMachine>> {
        self.state.borrow().lead_machine.as_deref().and_then(|name| self.machine(name))
    }

    /// Connect to the machine whose projects show, and to the one whose Lead shows: to
    /// the machine it is reached through while it is not known yet, which then says
    /// which machines it added. Following the Lead, connect to the machines the Lead's
    /// machine added too, whose projects show.
    fn connect_shown(&self) {
        if let Some(machine) = self.machine_shown() {
            machine.connect();
        }
        let Some(lead) = self.state.borrow().lead_machine.clone() else { return };
        let Some(machine) = self.machine(&lead) else {
            let known = std::iter::successors(reached_through(&lead), |name| reached_through(name)).find_map(|name| self.machine(name));
            if let Some(machine) = known {
                machine.connect();
            }
            return;
        };
        machine.connect();
        machine.lead().connect();
        if self.state.borrow().projects_filter == Some(ProjectsFilter::Lead) {
            let added = self.machines.iter().filter(|entry| reached_through(&entry.name()) == Some(lead.as_str()));
            for entry in added {
                entry.machine.connect();
            }
        }
    }

    /// The Lead to show: that of the machine [`Self::show_lead`] chose, else this machine's.
    pub fn lead_shown(&mut self) -> WorkspaceHandle {
        if let Some(machine) = self.lead_machine() {
            return WorkspaceHandle::Remote(machine.lead());
        }
        WorkspaceHandle::Local { workspace: self.lead_workspace(), frontend: self.frontend }
    }

    /// Whether the window shows its right panel (Explorer, Search, Changes).
    pub fn right_panel_visible(&self) -> bool {
        !self.state.borrow().right_panel_hidden
    }

    /// Show the window's right panel, or hide it; remembered.
    pub fn set_right_panel_visible(&mut self, visible: bool) {
        {
            let mut state = self.state.borrow_mut();
            if state.right_panel_hidden != visible {
                return;
            }
            state.right_panel_hidden = !visible;
            state.save();
        }
        self.changed();
    }

    /// The tab the window's right panel shows.
    pub fn right_panel_tab(&self) -> RightPanelTab {
        self.state.borrow().right_panel_tab.unwrap_or_default()
    }

    /// Show `tab` in the window's right panel, showing the panel too; remembered.
    pub fn set_right_panel_tab(&mut self, tab: RightPanelTab) {
        {
            let mut state = self.state.borrow_mut();
            if state.right_panel_tab == Some(tab) && !state.right_panel_hidden {
                return;
            }
            state.right_panel_tab = Some(tab);
            state.right_panel_hidden = false;
            state.save();
        }
        self.changed();
    }

    /// Whether the window shows its Projects panel.
    pub fn projects_panel_visible(&self) -> bool {
        !self.state.borrow().projects_hidden
    }

    /// Show the window's Projects panel, or hide it; remembered.
    pub fn set_projects_panel_visible(&mut self, visible: bool) {
        {
            let mut state = self.state.borrow_mut();
            if state.projects_hidden != visible {
                return;
            }
            state.projects_hidden = !visible;
            state.save();
        }
        self.changed();
    }

    /// Whether the window shows its Lead panel.
    pub fn lead_panel_visible(&self) -> bool {
        !self.state.borrow().lead_hidden
    }

    /// Show the window's Lead panel, or hide it; remembered.
    pub fn set_lead_panel_visible(&mut self, visible: bool) {
        {
            let mut state = self.state.borrow_mut();
            if state.lead_hidden != visible {
                return;
            }
            state.lead_hidden = !visible;
            state.save();
        }
        self.changed();
    }

    /// How the window's Changes panel lays out the changed files.
    pub fn changes_layout(&self) -> ChangesLayout {
        self.state.borrow().changes_layout
    }

    /// Lay out the changed files in the window's Changes panel as `layout` says; remembered.
    pub fn set_changes_layout(&mut self, layout: ChangesLayout) {
        {
            let mut state = self.state.borrow_mut();
            if state.changes_layout == layout {
                return;
            }
            state.changes_layout = layout;
            state.save();
        }
        self.changed();
    }

    /// What happened in this engine's projects.
    pub fn activity(&self) -> &Model<Activity> {
        &self.activity
    }

    /// Who the frontend of this process (the window) is to its workspaces.
    pub fn frontend(&self) -> FrontendId {
        self.frontend
    }

    /// The workspace shown: the active project's, else the start page's while it exists.
    pub fn current(&self) -> Option<WorkspaceHandle> {
        match self.active {
            Some(ix) => self.projects[ix].handle(self.frontend),
            None => self.start.clone().map(|workspace| WorkspaceHandle::Local { workspace, frontend: self.frontend }),
        }
    }

    /// Every workspace frontends can show: those loaded here (the start page's
    /// included), and those of the remote projects.
    pub fn loaded(&self) -> Vec<WorkspaceHandle> {
        let start = self.start.clone().map(|workspace| WorkspaceHandle::Local { workspace, frontend: self.frontend });
        self.projects.iter().filter_map(|p| p.handle(self.frontend)).chain(start).collect()
    }

    /// The workspaces loaded in this process, the start page's and the Lead's included.
    pub fn loaded_here(&self) -> Vec<Model<Workspace>> {
        self.projects.iter().filter_map(|p| p.workspace.clone()).chain(self.start.clone()).chain(self.lead.clone()).collect()
    }

    /// The workspace of this machine's Lead, in no project and running here whichever
    /// project is shown; made, with its shell, the first time.
    pub fn lead_workspace(&mut self) -> Model<Workspace> {
        if let Some(lead) = &self.lead {
            return lead.clone();
        }
        let lead = self.new_workspace(None);
        lead.update(Workspace::new_terminal_tab);
        self.lead = Some(lead.clone());
        lead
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

    /// The workspace of the project at `ix`, loading it the first time. A remote
    /// project has its workspace where it runs.
    pub fn loaded_workspace(&mut self, ix: usize) -> anyhow::Result<Model<Workspace>> {
        anyhow::ensure!(ix < self.projects.len(), "No project {ix}");
        if let Some(remote) = self.projects[ix].remote() {
            anyhow::bail!("{} runs on {}", self.projects[ix].name, remote.location());
        }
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

    /// Show the project at `ix`, loading it the first time; a remote project
    /// connects the first time.
    pub fn activate(&mut self, ix: usize) -> anyhow::Result<()> {
        anyhow::ensure!(ix < self.projects.len(), "No project {ix}");
        let local = match self.projects[ix].remote() {
            Some(remote) => {
                remote.connect();
                None
            }
            None => Some(self.loaded_workspace(ix)?),
        };
        if let Some(start) = self.start.take() {
            start.update(Workspace::shutdown);
        }
        self.active = Some(ix);
        if let Some(workspace) = local {
            let project = &mut self.projects[ix];
            project.detail = describe(&project.path);
            workspace.update(|w| w.request_focus(Focus::Default));
        }
        self.persist();
        self.changed();
        Ok(())
    }

    /// Open (or show, if open) the project at `path` and return its index: as the
    /// project of the plugin that claims it, else as a folder.
    pub fn open_project(&mut self, path: PathBuf) -> anyhow::Result<usize> {
        let ix = self.add_project(path)?;
        self.activate(ix)?;
        Ok(ix)
    }

    /// The index of the project at `path`, added to the list (and loaded) when it is
    /// not there yet; the project shown stays.
    pub fn add_project(&mut self, path: PathBuf) -> anyhow::Result<usize> {
        let path = paths::canonical_or_normalized(&path);
        let here = |p: &ProjectEntry, path: &Path| !p.is_remote() && same_path(&p.path, path);
        if let Some(ix) = self.projects.iter().position(|p| here(p, &path)) {
            return Ok(ix);
        }
        let opened = self.plugins.open(&path, self.plugins.kind_of(&path))?;
        // Opening spells the path canonically, which may name a project open already.
        if let Some(ix) = self.projects.iter().position(|p| here(p, opened.path())) {
            return Ok(ix);
        }
        self.projects.push(ProjectEntry::new(opened.path().to_path_buf(), opened.kind()));
        let ix = self.projects.len() - 1;
        self.attach(ix, opened);
        self.persist();
        self.changed();
        self.install_missing_tools();
        Ok(ix)
    }

    /// Let the remote plugins serve this engine's projects to others; `tools` runs the
    /// MCP tools they call. Fails at the first plugin that cannot.
    pub fn serve_remotes(ide: &Model<Ide>, tools: Rc<dyn AgentTools>) -> anyhow::Result<()> {
        let this = ide.read();
        this.plugins.remotes().iter().try_for_each(|plugin| plugin.serve(ide, tools.clone()))
    }

    /// Add `project`, which remote plugin `plugin` found, to the list (unless it is
    /// there) and show it.
    pub fn add_remote_project(&mut self, plugin: &str, project: RemoteProject) -> anyhow::Result<usize> {
        let ix = self.list_remote(plugin, project);
        self.activate(ix)?;
        Ok(ix)
    }

    /// Add `projects`, which remote plugin `plugin` found, to the list (those not
    /// there yet) and show the first.
    pub fn add_remote_projects(&mut self, plugin: &str, projects: Vec<RemoteProject>) -> anyhow::Result<()> {
        let listed: Vec<usize> = projects.into_iter().map(|project| self.list_remote(plugin, project)).collect();
        match listed.first() {
            Some(&ix) => self.activate(ix),
            None => Ok(()),
        }
    }

    /// Add what remote plugin `plugin` found: a machine, whose projects and Lead show
    /// from now on, or projects of a machine added, the first of which shows.
    pub fn add_found(&mut self, plugin: &str, found: Found) -> anyhow::Result<()> {
        match found {
            Found::Machine(machine) => {
                self.add_machine(plugin, machine);
                Ok(())
            }
            Found::Projects(projects) => self.add_remote_projects(plugin, projects),
        }
    }

    /// Add `machine` of remote plugin `plugin`, unless one of its name is there, and
    /// show its Lead, and its projects unless the Projects panel follows the Lead.
    pub fn add_machine(&mut self, plugin: &str, machine: Rc<dyn RemoteMachine>) {
        let name = machine.name();
        if self.machine(&name).is_none() {
            self.take_machine(plugin, machine);
            self.persist();
        }
        if self.state.borrow().projects_filter != Some(ProjectsFilter::Lead) {
            let view = ProjectsView { filter: Some(ProjectsFilter::Machine(name.clone())), ..self.projects_view() };
            self.set_projects_view(view);
        }
        self.set_lead_machine(Some(name));
    }

    /// Remove the machine added as `name`, with the machines it added, and their projects
    /// from the list; they go on there. Showing it, the list shows this machine's
    /// projects instead, and the Lead panel this machine's Lead.
    pub fn remove_machine(&mut self, name: &str) -> anyhow::Result<()> {
        anyhow::ensure!(self.machine(name).is_some(), "No machine {name} is added");
        anyhow::ensure!(reached_through(name).is_none(), "{name} was added by another machine; remove it there");
        self.drop_machine(name);
        let lead = self.state.borrow().lead_machine.clone();
        if lead.is_some_and(|lead| within(&lead, name)) {
            self.state.borrow_mut().lead_machine = None;
        }
        if self.state.borrow().projects_filter == Some(ProjectsFilter::Machine(name.to_string())) {
            let view = ProjectsView { filter: Some(ProjectsFilter::ThisMachine), ..self.projects_view() };
            self.set_projects_view(view);
        }
        self.persist();
        self.changed();
        Ok(())
    }

    /// Take `machine` of remote plugin `plugin` into the list, following its projects
    /// and the machines it added.
    fn take_machine(&mut self, plugin: &str, machine: Rc<dyn RemoteMachine>) {
        follow_projects(self.this.clone(), &machine);
        follow_machines(self.this.clone(), &machine);
        self.machines.push(MachineEntry { plugin: plugin.to_string(), machine });
    }

    /// Take machine `name` out of the list, with the machines reached through it and
    /// the projects of them all, disconnecting from them.
    fn drop_machine(&mut self, name: &str) {
        let (gone, kept): (Vec<MachineEntry>, Vec<MachineEntry>) = std::mem::take(&mut self.machines).into_iter().partition(|entry| within(&entry.name(), name));
        self.machines = kept;
        for entry in gone {
            entry.machine.lead().disconnect();
            entry.machine.disconnect();
            let on_it: Vec<usize> = self.projects_on(&entry.name()).collect();
            for ix in on_it.into_iter().rev() {
                self.detach_project(ix);
            }
        }
    }

    /// Machine `through` has added `machines` now: take in those not in the list yet,
    /// and drop those it removed.
    fn follow_added(&mut self, through: &str, machines: Vec<Rc<dyn RemoteMachine>>) {
        let Some(plugin) = self.machines.iter().find(|entry| entry.name() == through).map(|entry| entry.plugin.clone()) else { return };
        let removed: Vec<String> = self
            .machines
            .iter()
            .map(MachineEntry::name)
            .filter(|name| reached_through(name) == Some(through) && !machines.iter().any(|machine| machine.name() == *name))
            .collect();
        for name in removed {
            self.drop_machine(&name);
        }
        for machine in machines {
            if self.machine(&machine.name()).is_none() {
                self.take_machine(&plugin, machine);
            }
        }
        self.connect_shown();
        self.changed();
    }

    /// The indexes of the projects of machine `name`.
    fn projects_on<'a>(&'a self, name: &'a str) -> impl Iterator<Item = usize> + 'a {
        self.projects.iter().enumerate().filter(move |(_, p)| p.remote().is_some_and(|remote| remote.location() == name)).map(|(ix, _)| ix)
    }

    /// Machine `name` has `projects` open now: list those not listed yet, and take
    /// those it closed out of the list.
    fn follow_machine(&mut self, name: &str, projects: Vec<RemoteProject>) {
        let Some(plugin) = self.machines.iter().find(|entry| entry.name() == name).map(|entry| entry.plugin.clone()) else { return };
        let open = |p: &ProjectEntry| projects.iter().any(|project| same_path(&project.info.path, &p.path));
        let closed: Vec<usize> = self.projects_on(name).filter(|&ix| !open(&self.projects[ix])).collect();
        for ix in closed.into_iter().rev() {
            self.detach_project(ix);
        }
        for project in projects {
            self.list_remote(&plugin, project);
        }
        self.persist();
        self.changed();
    }

    /// The index of `project` of remote plugin `plugin` in the list, added at the end
    /// when it is not there.
    fn list_remote(&mut self, plugin: &str, project: RemoteProject) -> usize {
        let location = project.workspace.location();
        let listed = |p: &ProjectEntry| p.remote().is_some_and(|r| r.location() == location) && same_path(&p.path, &project.info.path);
        match self.projects.iter().position(listed) {
            Some(ix) => ix,
            None => {
                self.projects.push(ProjectEntry::from_remote(plugin, project));
                self.projects.len() - 1
            }
        }
    }

    /// Close the project at `ix`, unsaved changes or not (frontends ask first), and
    /// show its neighbour when it was shown. Fails when the neighbour cannot load.
    pub fn close_project(&mut self, ix: usize) -> anyhow::Result<()> {
        if ix >= self.projects.len() {
            return Ok(());
        }
        self.close_there(ix);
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

    /// Move the project at `from` to `to`, where the projects in between shift by one;
    /// the project shown stays shown. Remembered. Out-of-range indexes change nothing.
    pub fn move_project(&mut self, from: usize, to: usize) {
        if !move_item(&mut self.projects, &mut self.active, from, to) {
            return;
        }
        self.persist();
        self.changed();
    }

    /// Close the project at `ix` on the machine it runs on, when that is another one:
    /// the list follows that machine's.
    fn close_there(&self, ix: usize) {
        let project = &self.projects[ix];
        let Some(machine) = project.remote().and_then(|remote| self.machine(&remote.location())) else { return };
        let (closing, events, name) = (machine.close_project(project.path.clone()), self.events.clone(), project.name.clone());
        runtime::spawn(async move {
            if let Err(error) = closing.await {
                events.emit(Event::Error { workspace: None, title: format!("Could not close {name}"), message: format!("{error:#}") });
            }
        })
        .detach();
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
        let added_here = |name: &str| reached_through(name).is_none();
        state.projects = self.projects.iter().filter(|p| p.remote().is_none_or(|remote| added_here(&remote.location()))).map(ProjectEntry::saved).collect();
        state.active_project = self.active.map(|ix| self.projects[ix].path.clone());
        state.machines = self
            .machines
            .iter()
            .filter(|entry| added_here(&entry.name()))
            .map(|entry| SavedRemote { plugin: entry.plugin.clone(), data: entry.machine.saved() })
            .collect();
        state.save();
    }

    /// Remember the session and end every process of every project: the app is quitting.
    /// Remote projects go on where they run.
    pub fn shutdown(&mut self) {
        self.persist();
        for workspace in self.loaded_here() {
            workspace.update(Workspace::shutdown);
        }
    }

    /// Show `status` in the status bar of the workspace shown.
    pub fn show_status(&self, status: impl Into<String>) {
        if let Some(workspace) = self.current() {
            drop(workspace.send(crate::workspace::Command::SetStatus { status: status.into() }));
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
            .filter(|(_, p)| !p.is_remote())
            .filter_map(|(ix, p)| Some(p.dir()).filter(|dir| paths::relative_to(path, dir).is_some()).map(|dir| (ix, dir.as_os_str().len())))
            .max_by_key(|(_, len)| *len)
            .map(|(ix, _)| ix)
            .or(self.active)
            .ok_or_else(|| anyhow::anyhow!("No project is open"))
    }

    /// The remote project whose folder holds `path` (the innermost one if several do).
    /// `path` is spelled the way that project's machine spells its paths.
    pub fn remote_project_for_path(&self, path: &str) -> Option<usize> {
        self.projects
            .iter()
            .enumerate()
            .filter(|(_, p)| p.is_remote() && paths::spelled_within(path, &p.dir().to_string_lossy()))
            .max_by_key(|(_, p)| p.dir().as_os_str().len())
            .map(|(ix, _)| ix)
    }
}

/// Keep the list in step with the projects `machine` has open, for as long as the
/// engine and the machine are there.
fn follow_projects(ide: WeakModel<Ide>, machine: &Rc<dyn RemoteMachine>) {
    let (name, projects) = (machine.name(), machine.projects());
    runtime::spawn(async move {
        while let Ok(projects) = projects.recv().await {
            let Some(ide) = ide.upgrade() else { break };
            ide.update(|ide| ide.follow_machine(&name, projects));
        }
    })
    .detach();
}

/// Keep the list of machines in step with those `machine` added, for as long as the
/// engine and the machine are there.
fn follow_machines(ide: WeakModel<Ide>, machine: &Rc<dyn RemoteMachine>) {
    let (name, machines) = (machine.name(), machine.machines());
    runtime::spawn(async move {
        while let Ok(machines) = machines.recv().await {
            let Some(ide) = ide.upgrade() else { break };
            ide.update(|ide| ide.follow_added(&name, machines));
        }
    })
    .detach();
}

/// Whether machine `name` is `machine`, or reached through it.
fn within(name: &str, machine: &str) -> bool {
    name == machine || name.strip_prefix(machine).is_some_and(|rest| rest.starts_with(THROUGH))
}

/// The machine `saved`, unless its plugin is gone or cannot read what it saved.
fn restore_machine(plugins: &Plugins, saved: &SavedRemote, events: &Events) -> Option<MachineEntry> {
    let plugin = plugins.remotes().by_kind(&saved.plugin)?;
    let machine = plugin.restore_machine(&saved.data, events).ok()?;
    Some(MachineEntry { plugin: saved.plugin.clone(), machine })
}

/// The entry of a remote project as `saved`, unless its plugin is gone or cannot
/// read what it saved.
fn restore_remote(plugins: &Plugins, saved: &SavedRemote, events: &Events) -> Option<ProjectEntry> {
    let plugin = plugins.remotes().by_kind(&saved.plugin)?;
    let project = plugin.restore(&saved.data, events).ok()?;
    Some(ProjectEntry::from_remote(&saved.plugin, project))
}

/// The git branch of the folder holding `path` (worktrees included), else that folder's parent name.
fn describe(path: &Path) -> String {
    let dir = if path.is_dir() { path } else { path.parent().unwrap_or(path) };
    git::current_branch(dir).unwrap_or_default()
}

/// Move the item at `from` of `list` to `to`, and let `active` go on naming the same item.
/// Returns whether the list changed: not for equal or out-of-range indexes.
fn move_item<T>(list: &mut Vec<T>, active: &mut Option<usize>, from: usize, to: usize) -> bool {
    if from == to || from >= list.len() || to >= list.len() {
        return false;
    }
    let item = list.remove(from);
    list.insert(to, item);
    *active = active.map(|a| match a {
        a if a == from => to,
        a if from < to && (from..=to).contains(&a) => a - 1,
        a if to < from && (to..=from).contains(&a) => a + 1,
        a => a,
    });
    true
}

#[cfg(test)]
mod tests {
    use super::{move_item, within};

    #[test]
    fn a_machine_holds_those_reached_through_it() {
        assert!(within("workpc", "workpc") && within("workpc/buildbox", "workpc") && within("workpc/a/b", "workpc"));
        assert!(!within("workpc2", "workpc") && !within("workpc", "workpc/buildbox"));
    }

    fn moved(from: usize, to: usize, active: Option<usize>) -> (Vec<char>, Option<usize>, bool) {
        let mut list = vec!['a', 'b', 'c', 'd'];
        let mut active = active;
        let changed = move_item(&mut list, &mut active, from, to);
        (list, active, changed)
    }

    #[test]
    fn moves_down_and_up() {
        assert_eq!(moved(0, 2, None).0, ['b', 'c', 'a', 'd']);
        assert_eq!(moved(3, 1, None).0, ['a', 'd', 'b', 'c']);
    }

    #[test]
    fn ignores_nothing_to_move() {
        assert_eq!(moved(1, 1, Some(1)), (vec!['a', 'b', 'c', 'd'], Some(1), false));
        assert!(!moved(0, 4, None).2);
        assert!(!moved(4, 0, None).2);
    }

    #[test]
    fn the_shown_project_stays_shown() {
        // Each case: where the shown project starts and ends, after moving 'b' (1) to 'd' (3) and back.
        for (start, down, up) in [(0, 0, 0), (1, 3, 1), (2, 1, 2), (3, 2, 3)] {
            let (list, active, _) = moved(1, 3, Some(start));
            assert_eq!(active, Some(down), "moving down, shown at {start}");
            let mut list = list;
            let mut active = active;
            assert!(move_item(&mut list, &mut active, 3, 1));
            assert_eq!(active, Some(up), "moving back, shown at {start}");
            assert_eq!(list, ['a', 'b', 'c', 'd']);
        }
    }

    #[test]
    fn no_shown_project_stays_none() {
        assert_eq!(moved(0, 3, None).1, None);
    }
}
