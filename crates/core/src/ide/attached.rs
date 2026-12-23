//! An engine that shows another one: a UI's, attached to this machine's own, which runs
//! as a process of its own ([`Core`]). The projects and machines listed are that one's,
//! which goes on when the UI closes unless a UI started it; which of them shows, the layout and the open tabs are
//! the UI's own, and its state file keeps them.

use std::path::PathBuf;
use std::rc::Rc;
use std::time::Instant;

use super::selection::{CONNECT_POLL, CONNECT_TIMEOUT};
use super::{Ide, MachineEntry, NotRestored, ProjectRef, last_session};
use crate::events::Event;
use crate::handle::WorkspaceHandle;
use crate::machine_name::HERE;
use crate::paths;
use crate::plugin::Plugins;
use crate::plugin::remote::{Connection, Core, MachineChange, RemoteProject, RemoteWorkspace, Window};
use crate::runtime::{self, LocalFuture, Model, WeakModel};
use crate::state::AppState;

/// This machine's own engine, as an engine attached to it holds it.
pub(super) struct AttachedCore {
    pub(super) core: Rc<dyn Core>,
    /// The same, as the machine projects without a machine's name are on.
    pub(super) entry: MachineEntry,
    /// What to show once the core said which projects it has open, until it has.
    pub(super) opening: Option<Opening>,
}

/// What an attached engine shows first.
pub(super) enum Opening {
    /// The project shown last, else the first one.
    Last,
    /// The project at this path, once the core opened it.
    Path(PathBuf),
}

impl Ide {
    /// The engine of the UI called `ui` (`desktop`), attached to this machine's own through the
    /// remote plugin that reaches it, and serving it the window `window` makes for this one.
    /// It connects, starting that one when none runs, once [`Ide::restore`] is called.
    pub fn attached<W: Window + 'static>(plugins: Plugins, ui: &str, window: impl FnOnce(WeakModel<Ide>) -> Rc<W>) -> anyhow::Result<Model<Ide>> {
        let (state, not_restored) = last_session(|| AppState::load_of(ui));
        let ide = Self::attached_from(plugins, state, not_restored)?;
        if let Some(core) = ide.read().core() {
            core.serve_window(window(ide.downgrade()));
        }
        Ok(ide)
    }

    /// The attached engine restarted from `state`, for tests of what it shows.
    pub fn attached_in_memory(plugins: Plugins, state: AppState) -> anyhow::Result<Model<Ide>> {
        Self::attached_from(plugins, state, Vec::new())
    }

    fn attached_from(plugins: Plugins, state: AppState, not_restored: Vec<NotRestored>) -> anyhow::Result<Model<Ide>> {
        let ide = Self::with_state(plugins, state, not_restored, |plugins, events| {
            plugins.remotes().iter().find_map(|plugin| {
                let core = plugin.core(events)?;
                let entry = MachineEntry { plugin: plugin.kind().to_string(), machine: core.clone() };
                Some(AttachedCore { core, entry, opening: Some(Opening::Last) })
            })
        });
        anyhow::ensure!(ide.read().core.is_some(), "This code-code has no plugin that reaches the one running on this machine");
        Ok(ide)
    }

    /// This machine's own engine, when this one shows it.
    pub fn core(&self) -> Option<&Rc<dyn Core>> {
        self.core.as_ref().map(|attached| &attached.core)
    }

    /// The port agents reach this machine's core on over MCP: where it listens, or where its
    /// settings have it while that is not known.
    pub fn mcp_port(&self) -> u16 {
        let served = match self.core() {
            Some(core) => core.mcp_port(),
            None => self.mcp_port,
        };
        served.unwrap_or_else(|| self.state.borrow().mcp_port())
    }

    /// This engine serves MCP on `port` from now on, which its settings may not name.
    pub fn serves_mcp(&mut self, port: u16) {
        self.mcp_port = Some(port);
    }

    /// The workspaces shown whose unsaved changes are to be asked about before this engine
    /// ends: all but those of the engine it shows, when that one goes on with them.
    pub fn lost_on_quit(&self) -> Vec<WorkspaceHandle> {
        let goes_on = self.core().is_some_and(|core| !core.ends_with_uis());
        let kept = |workspace: &WorkspaceHandle| goes_on && matches!(workspace, WorkspaceHandle::Remote(_)) && workspace.location().is_none();
        self.loaded().into_iter().filter(|workspace| !kept(workspace)).collect()
    }

    /// End this engine's part of the session, before its UI quits: what it was told last
    /// reaches the engine it shows.
    pub fn quit(&mut self) -> LocalFuture<()> {
        self.shutdown();
        match self.core() {
            Some(core) => core.settle(),
            None => Box::pin(std::future::ready(())),
        }
    }

    /// Open the project at `path` of this machine, or show it if it is open.
    pub fn open_here(&mut self, path: PathBuf) -> LocalFuture<anyhow::Result<()>> {
        let Some(attached) = &self.core else {
            return Box::pin(std::future::ready(self.open_project(path).map(|_| ())));
        };
        let path = paths::canonical_or_normalized(&path);
        let (opening, plugin, this) = (attached.core.open_project(path), attached.entry.plugin.clone(), self.this.clone());
        Box::pin(async move {
            let project = opening.await?;
            this.update(|ide| ide.add_remote_projects(&plugin, vec![project]))?
        })
    }

    /// Show `project` because this machine's own engine asks for it, in the workspace thread
    /// `thread` of its chat works in when one is given. It opens here first when this engine
    /// has not heard of it yet. Its workspace, once connected, so that its machine knows
    /// this UI's editors.
    pub async fn show_asked(ide: &Model<Ide>, project: &ProjectRef, thread: Option<String>) -> anyhow::Result<Rc<dyn RemoteWorkspace>> {
        if ide.read().index_of(project).is_err() && project.machine.is_none() {
            let opening = ide.update(|ide| ide.open_here(project.path.clone()));
            opening.await?;
        }
        ide.update(|ide| {
            let ix = ide.index_of(project)?;
            match &thread {
                _ if ide.shows(ix, thread.as_deref()) => Ok(()),
                Some(thread) => ide.switch_chat_thread(ix, thread.clone()),
                None => ide.show_original(ix),
            }
        })?;
        let deadline = Instant::now() + CONNECT_TIMEOUT;
        loop {
            {
                let ide = ide.read();
                let shown = ide.current().filter(|_| ide.index_of(project).is_ok_and(|ix| ide.shows(ix, thread.as_deref())));
                if let Some(WorkspaceHandle::Remote(workspace)) = shown
                    && workspace.connection() == Connection::Online
                {
                    return Ok(workspace);
                }
            }
            anyhow::ensure!(Instant::now() < deadline, "The window still opens {}", project.path.display());
            runtime::sleep(CONNECT_POLL).await;
        }
    }

    /// Whether the project at `ix` shows, with thread `thread` of its chat, or in its
    /// original workspace for no thread.
    fn shows(&self, ix: usize, thread: Option<&str>) -> bool {
        self.active() == Some(ix) && self.selected_thread() == thread
    }

    /// Connect to the core, to show `open`, else the project shown last.
    pub(super) fn connect_core(&mut self, open: Option<PathBuf>) {
        let last = self.state.borrow().active_project.clone().and_then(|path| self.index_here(&path));
        let Some(attached) = &mut self.core else {
            return;
        };
        attached.core.keep_connected();
        attached.opening = Some(match open {
            Some(path) => Opening::Path(path),
            None => Opening::Last,
        });
        if let (Some(Opening::Last), Some(ix)) = (&attached.opening, last) {
            self.show_first(ix);
        }
    }

    /// The core said which projects it has open: show what is still to be shown first.
    pub(super) fn show_opening(&mut self) {
        let Some(opening) = self.core.as_mut().and_then(|attached| attached.opening.take()) else {
            return;
        };
        match opening {
            Opening::Last if self.active().is_none() => {
                let last = self.state.borrow().active_project.clone().and_then(|path| self.index_here(&path));
                if let Some(ix) = last.or_else(|| self.projects.iter().position(|project| project.is_on(None))) {
                    self.show_first(ix);
                }
            }
            Opening::Last => {}
            Opening::Path(path) => {
                let title = format!("Could not open {}", path.display());
                let opening = self.open_here(path);
                self.report_failure(title, opening);
            }
        }
    }

    fn show_first(&mut self, ix: usize) {
        if let Err(error) = self.activate(ix) {
            self.events.emit(Event::Error { workspace: None, title: "Could not open the project shown last".to_string(), message: format!("{error:#}") });
        }
    }

    /// The core lists `projects` in this order: so does this engine, the project shown
    /// staying the one shown.
    pub(super) fn follow_core_order(&mut self, projects: &[RemoteProject]) {
        for (to, project) in projects.iter().enumerate() {
            if let (Some(from), Some(to)) = (self.index_here(&project.info.path), self.own_index(to)) {
                self.reorder(from, to);
            }
        }
    }

    /// Where the project of this machine that is number `nth` of them is in the list.
    fn own_index(&self, nth: usize) -> Option<usize> {
        self.projects.iter().enumerate().filter(|(_, listed)| listed.is_on(None)).nth(nth).map(|(ix, _)| ix)
    }

    /// Move the project at `from` to the place of number `nth` of those of this machine, as
    /// a UI attached to this engine asks.
    pub fn move_among_own(&mut self, from: usize, nth: usize) -> anyhow::Result<()> {
        let to = self.own_index(nth).ok_or_else(|| anyhow::anyhow!("There is no project number {nth} on this machine"))?;
        self.move_project(from, to);
        Ok(())
    }

    /// Tell the core that the project at `ix` shows, when it is one of its own.
    pub(super) fn tell_core_shown(&self, ix: usize) {
        if let Some(core) = self.core()
            && self.projects[ix].is_on(None)
        {
            core.project_shown(self.projects[ix].path.clone());
        }
    }

    /// Have the core move the project at `ix`, which this engine moved among its own.
    pub(super) fn tell_core_moved(&self, ix: usize) {
        let moved = &self.projects[ix];
        if let Some(core) = self.core()
            && moved.is_on(None)
        {
            let to = self.projects[..ix].iter().filter(|project| project.is_on(None)).count();
            self.report_failure(format!("Could not move {}", moved.name), core.move_project(moved.path.clone(), to));
        }
    }

    /// Have the core change its machines as this engine changed those it lists.
    pub(super) fn tell_core_machines(&self, change: MachineChange) {
        if let Some(core) = self.core() {
            self.report_failure("The machines were not saved".to_string(), core.change_machines(change));
        }
    }

    /// Tell the user under `title` when `doing` fails.
    fn report_failure(&self, title: String, doing: LocalFuture<anyhow::Result<()>>) {
        let events = self.events.clone();
        runtime::spawn(async move {
            if let Err(error) = doing.await {
                events.emit(Event::Error { workspace: None, title, message: format!("{error:#}") });
            }
        })
        .detach();
    }
}

/// Whether `machine`, by its name here, is this one, whose own engine this one shows.
pub(super) fn is_core(machine: &str) -> bool {
    machine == HERE
}
