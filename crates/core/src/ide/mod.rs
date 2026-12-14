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
mod chat;
mod dependencies;
mod entries;
mod machines;
mod project_paths;
mod terminal_threads;
mod window;
mod worktrees;

use std::cell::RefCell;
use std::collections::HashSet;
use std::future::ready;
use std::path::{Path, PathBuf};
use std::rc::Rc;

use anyhow::Context as _;

pub use activity::{Activity, Happening, What};
pub use entries::{MachineEntry, ProjectEntry};
pub use worktrees::WorktreeSwitch;

use crate::events::{Event, Events, FrontendId};
use crate::handle::WorkspaceHandle;
use crate::paths::{self, same_path};
use crate::plugin::remote::{LocalFuture, reached_through};
use crate::plugin::view::{Form, FormValues};
use crate::plugin::{FOLDER_KIND, Plugins, ProjectPlugin};
use crate::project;
use crate::runtime::{Model, WeakModel};
use crate::state::{AppState, SavedProject, SavedRemote, SharedState, Unreadable};
use crate::workspace::{Focus, Workspace};
use entries::describe;
use machines::{follow_machine, restore_machine, restore_remote};

/// A project the engine was asked to open, and whether that added it to the list.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Opened {
    /// Its index in the list.
    pub index: usize,
    /// Whether it was added now; `false` when it was listed already.
    pub added: bool,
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
    /// The kinds of project whose tools have been checked for (and installed) this session.
    tools_checked: Vec<String>,
    /// Who the frontend of this process (the window) is to its workspaces.
    frontend: FrontendId,
    /// What happened in the projects, for agents that wait for it.
    activity: Model<Activity>,
    /// What of the last session could not be brought back, told to the user by
    /// [`Ide::restore`]: nobody listens yet when the engine is made.
    not_restored: Vec<NotRestored>,
    /// The thread of the chat shown that the window's Chat panel is asked to open,
    /// until the window takes it.
    chat_thread: Option<String>,
    /// The terminal threads added since the engine started: the others' shells ended
    /// with an earlier run.
    added_terminal_threads: HashSet<String>,
}

/// A part of the last session that could not be brought back.
struct NotRestored {
    title: &'static str,
    message: String,
}

impl NotRestored {
    /// A machine or a remote project a plugin saved and cannot bring back.
    fn saved(title: &'static str, error: &anyhow::Error) -> Self {
        Self { title, message: format!("{error:#}") }
    }

    /// The state file, set aside so the next save does not replace what it holds.
    fn state(unreadable: &Unreadable) -> Self {
        let kept = match unreadable.set_aside() {
            Ok(kept) => format!("It is kept as {}.", kept.display()),
            Err(error) => format!("It could not be set aside ({error}), so the next change replaces it."),
        };
        Self {
            title: "code-code starts as new",
            message: format!("{} could not be read: {}. {kept}", unreadable.path.display(), unreadable.error),
        }
    }
}

/// What a plugin brought back of the last session; what it could not is noted in
/// `not_restored` under `title`.
fn kept<T>(restored: anyhow::Result<T>, title: &'static str, not_restored: &mut Vec<NotRestored>) -> Option<T> {
    match restored {
        Ok(entry) => Some(entry),
        Err(error) => {
            not_restored.push(NotRestored::saved(title, &error));
            None
        }
    }
}

/// The state of the last session, and why it is a first start's when the saved one
/// cannot be read.
fn last_session() -> (AppState, Vec<NotRestored>) {
    match AppState::load() {
        Ok(state) => (state, Vec::new()),
        Err(unreadable) => (AppState::first_start(), vec![NotRestored::state(&unreadable)]),
    }
}

impl Ide {
    /// The engine, knowing the kinds of project `plugins` open, with the projects of
    /// the last session listed (none loaded yet).
    pub fn new(plugins: Plugins) -> Model<Ide> {
        let (state, not_restored) = last_session();
        Self::with_state(plugins, state, not_restored)
    }

    /// The engine as at a first start, which keeps what it would save in memory: it
    /// reads and writes no state file, for tests.
    pub fn in_memory(plugins: Plugins) -> Model<Ide> {
        Self::with_state(plugins, AppState::first(), Vec::new())
    }

    /// The engine, starting from `state`, with what of it could not be brought back.
    fn with_state(plugins: Plugins, state: AppState, mut not_restored: Vec<NotRestored>) -> Model<Ide> {
        let state: SharedState = Rc::new(RefCell::new(state));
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
        let machines: Vec<MachineEntry> = state
            .borrow()
            .machines
            .iter()
            .filter_map(|saved| kept(restore_machine(&plugins, saved, &events), "A machine could not be restored", &mut not_restored))
            .collect();
        let on_machine = |entry: &ProjectEntry| entry.remote().is_none_or(|remote| machines.iter().any(|m| m.name() == remote.location()));
        // A plain folder opens with the plugin that claims it now, if one has come since.
        let kind_now = |p: &SavedProject| match p.kind.as_str() {
            FOLDER_KIND => plugins.kind_of(&p.path).to_string(),
            kind => kind.to_string(),
        };
        let projects = saved
            .iter()
            .filter_map(|p| match &p.remote {
                Some(remote) => kept(restore_remote(&plugins, remote, &events), "A project of another machine could not be restored", &mut not_restored),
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
            tools_checked: Vec::new(),
            frontend: FrontendId::next(),
            activity: activity.clone(),
            not_restored,
            chat_thread: None,
            added_terminal_threads: HashSet::new(),
        });
        activity::watch(&ide, &activity);
        let machines: Vec<_> = ide.read().machines.iter().map(|entry| entry.machine.clone()).collect();
        for machine in machines {
            follow_machine(ide.downgrade(), &machine);
        }
        ide
    }

    /// Show `open` (a project file or folder), else the project shown last, else the
    /// first one; and install the tools the listed projects' plugins need. Projects of
    /// other machines are passed over: each connects when the user first shows it.
    pub fn restore(&mut self, open: Option<PathBuf>) -> anyhow::Result<()> {
        for NotRestored { title, message } in std::mem::take(&mut self.not_restored) {
            self.events.emit(Event::Error { workspace: None, title: title.to_string(), message });
        }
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

    /// The workspaces loaded in this process, the start page's included.
    pub fn loaded_here(&self) -> Vec<Model<Workspace>> {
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

    /// Open (or show, if open) the project at `path` and say where it is in the list:
    /// as the project of the plugin that claims it, else as a folder.
    pub fn open_project(&mut self, path: PathBuf) -> anyhow::Result<Opened> {
        let opened = self.add_project(path)?;
        self.activate(opened.index)?;
        Ok(opened)
    }

    /// Where the project at `path` is in the list, added to it (and loaded) when it is
    /// not there yet; the project shown stays.
    pub fn add_project(&mut self, path: PathBuf) -> anyhow::Result<Opened> {
        let path = paths::canonical_or_normalized(&path);
        let here = |p: &ProjectEntry, path: &Path| !p.is_remote() && same_path(&p.path, path);
        if let Some(index) = self.projects.iter().position(|p| here(p, &path)) {
            return Ok(Opened { index, added: false });
        }
        let opened = self.plugins.open(&path, self.plugins.kind_of(&path))?;
        // Opening spells the path canonically, which may name a project open already.
        if let Some(index) = self.projects.iter().position(|p| here(p, opened.path())) {
            return Ok(Opened { index, added: false });
        }
        self.projects.push(ProjectEntry::new(opened.path().to_path_buf(), opened.kind()));
        let index = self.projects.len() - 1;
        self.attach(index, opened);
        self.persist();
        self.changed();
        self.install_missing_tools();
        Ok(Opened { index, added: true })
    }

    /// Make a project of plugin `kind` from the values of its creation form, add it and
    /// show it.
    pub fn create_project(&mut self, kind: &str, values: &FormValues) -> anyhow::Result<Opened> {
        let plugin = self.plugins.by_kind(kind).ok_or_else(|| anyhow::anyhow!("code-code has no plugin for {kind} projects"))?;
        let form = plugin.creation_form().ok_or_else(|| anyhow::anyhow!("{kind} projects are opened, not created"))?;
        ensure_required(&form, values)?;
        let path = plugin.create(values)?;
        self.open_project(path)
    }

    /// Whether the project at `ix` is one of this machine made from a form, which the
    /// same form changes ([`Self::edit_form`], [`Self::edit_project`]).
    pub fn is_editable(&self, ix: usize) -> bool {
        self.editable_project(ix).is_ok()
    }

    /// The form that changes the project at `ix`, filled in with what it was made from.
    pub fn edit_form(&self, ix: usize) -> anyhow::Result<Form> {
        let (plugin, path) = self.editable_project(ix)?;
        plugin.edit_form(path)
    }

    /// Change the project at `ix` to the `values` of its edit form, and open it again
    /// with them; its open tabs close.
    pub fn edit_project(&mut self, ix: usize, values: &FormValues) -> anyhow::Result<()> {
        let (plugin, path) = self.editable_project(ix)?;
        ensure_required(&plugin.edit_form(path)?, values)?;
        plugin.edit(path, values)?;
        let opened = self.plugins.open(&self.projects[ix].path, &self.projects[ix].kind)?;
        if let Some(workspace) = self.projects[ix].workspace.take() {
            workspace.update(Workspace::shutdown);
        }
        self.attach(ix, opened);
        self.persist();
        self.changed();
        Ok(())
    }

    /// The plugin and the path of the project at `ix`, when it is one of this machine
    /// made from a form.
    fn editable_project(&self, ix: usize) -> anyhow::Result<(&dyn ProjectPlugin, &Path)> {
        let project = self.projects.get(ix).ok_or_else(|| anyhow::anyhow!("No project {ix}"))?;
        anyhow::ensure!(!project.is_remote(), "{} is a project of another machine", project.name);
        let plugin = self.plugins.by_kind(&project.kind).filter(|plugin| plugin.creation_form().is_some());
        let plugin = plugin.ok_or_else(|| anyhow::anyhow!("{} is not made from a form, so it is not edited", project.name))?;
        Ok((plugin, &project.path))
    }

    /// Close the project at `ix`. One with unsaved changes closes only when `discard`
    /// says to throw them away. A remote project closes on its machine, which decides
    /// by what is unsaved there; it leaves this list once that machine closed it. The
    /// neighbour of a project that was shown shows; fails when it cannot load.
    pub fn close_project(&mut self, ix: usize, discard: bool) -> LocalFuture<anyhow::Result<()>> {
        let Some(project) = self.projects.get(ix) else {
            return Box::pin(ready(Ok(())));
        };
        let Some(remote) = project.remote() else {
            return Box::pin(ready(self.close_local_project(ix, discard)));
        };
        let location = remote.location();
        let Some(machine) = self.machine(&location) else {
            return Box::pin(ready(self.remove_project(ix)));
        };
        let path = project.path.clone();
        let closing = machine.close_project(path.clone(), discard);
        let this = self.this.clone();
        Box::pin(async move {
            closing.await?;
            this.update(|ide| match ide.project_at(Some(&location), &path) {
                Some(ix) => ide.remove_project(ix),
                None => Ok(()),
            })?
        })
    }

    /// Close the project of this machine at `ix`; one with unsaved changes only when
    /// `discard` says to throw them away. The error lists the files they are in.
    pub fn close_local_project(&mut self, ix: usize, discard: bool) -> anyhow::Result<()> {
        let project = self.projects.get(ix).ok_or_else(|| anyhow::anyhow!("No project {ix}"))?;
        anyhow::ensure!(!project.is_remote(), "{} is a project of another machine", project.name);
        let unsaved = project.unsaved_files();
        if !discard && !unsaved.is_empty() {
            let files: Vec<String> = unsaved.iter().map(|path| path.display().to_string()).collect();
            anyhow::bail!("{} file(s) of {} have unsaved changes: {}. Save them first, or discard them", files.len(), project.name, files.join(", "));
        }
        self.remove_project(ix)
    }

    /// Take the project at `ix` off the list, and show its neighbour when it was shown.
    /// Fails when the neighbour cannot load.
    fn remove_project(&mut self, ix: usize) -> anyhow::Result<()> {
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
        state.save_or_report(&self.events);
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

/// Fail, naming the field, when a required field of `form` that `values` show is empty.
fn ensure_required(form: &Form, values: &FormValues) -> anyhow::Result<()> {
    for field in form.fields.iter().filter(|field| field.required) {
        let shown = field.shown_when.as_ref().is_none_or(|(other, value)| values.get(other) == Some(value));
        anyhow::ensure!(!shown || values.get(&field.id).is_some_and(|value| !value.trim().is_empty()), "{} is required", field.label);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::move_item;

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
