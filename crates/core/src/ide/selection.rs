//! What shows: a project, one of its workspaces and the thread of its chat that works in
//! it, and what the window's Chat panel is asked to open with it. Everything that changes
//! what shows goes through here.

use std::rc::Rc;
use std::time::{Duration, Instant};

use super::entries::describe;
use super::{Ide, ProjectRef, ResolvedWorkspace, WorkspaceKey};
use crate::handle::WorkspaceHandle;
use crate::machine_name::label;
use crate::plugin::remote::{Connection, RemoteWorkspace};
use crate::runtime::{self, Model};
use crate::workspace::{Focus, Workspace};

/// How long [`Ide::show_remote`] waits for the machine at most.
pub(super) const CONNECT_TIMEOUT: Duration = Duration::from_secs(120);
/// How often it looks whether the machine answered.
pub(super) const CONNECT_POLL: Duration = Duration::from_millis(20);

/// One-shot handoff to the panel of the active owner. Open and Resume need workspace resolution.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ChatSelection {
    Open(String),
    Resume(Option<String>),
    Reveal(String),
    Original,
}

/// Which of the shown project's workspaces shows, and for which of its chat's threads.
#[derive(Clone, Debug, Default, PartialEq)]
struct Presented {
    /// The thread shown with it; `None` when no thread was asked for.
    thread: Option<String>,
    /// `None` for the original.
    key: Option<WorkspaceKey>,
}

/// What shows, and what the Chat panel is asked to open.
#[derive(Default)]
pub(super) struct Selection {
    /// The index of the project shown; `None` shows the start page.
    active: Option<usize>,
    /// Which workspace of the project shown shows, and for which thread of its chat.
    presented: Presented,
    /// The thread of the chat shown that the window's Chat panel is asked to open,
    /// until the window takes it.
    chat: Option<ChatSelection>,
    /// Changes on every navigation, including reveals originating outside the GUI.
    generation: u64,
}

impl Selection {
    /// The project at `from` of the list moved to `to`, those in between shifting by one:
    /// the project shown stays the one shown.
    pub(super) fn follow_move(&mut self, from: usize, to: usize) {
        self.active = self.active.map(|active| match active {
            active if active == from => to,
            active if from < to && (from..=to).contains(&active) => active - 1,
            active if to < from && (to..=from).contains(&active) => active + 1,
            active => active,
        });
    }
}

impl Ide {
    /// The index of the project shown; `None` shows the start page.
    pub fn active(&self) -> Option<usize> {
        self.selection.active
    }

    /// The workspace shown: the active project's (the one presented with it), else the
    /// start page's while it exists.
    pub fn current(&self) -> Option<WorkspaceHandle> {
        match self.selection.active {
            Some(ix) => self.shown_handle(ix),
            None => self.start.clone().map(|workspace| WorkspaceHandle::Local { workspace, frontend: self.frontend }),
        }
    }

    /// Show the project at `ix` with its original workspace, loading it the first
    /// time; a remote project connects the first time.
    pub fn activate(&mut self, ix: usize) -> anyhow::Result<()> {
        let local = self.enter(ix)?;
        self.begin_selection();
        self.selection.chat = Some(ChatSelection::Original);
        self.selection.presented = Presented::default();
        if let Some(workspace) = local {
            workspace.update(|w| w.request_focus(Focus::Default));
        }
        self.persist();
        self.changed();
        Ok(())
    }

    /// Make the project at `ix` the one shown, its original loaded (connected, for a
    /// remote project), nothing focused or saved yet; its original, for a project of this
    /// machine.
    fn enter(&mut self, ix: usize) -> anyhow::Result<Option<Model<Workspace>>> {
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
        self.selection.active = Some(ix);
        self.tell_core_shown(ix);
        if local.is_some() && self.projects[ix].tests_of.is_none() && self.plugins.works_in_files(&self.projects[ix].kind) {
            let project = &mut self.projects[ix];
            project.detail = describe(&project.path);
        }
        Ok(local)
    }

    /// Supersede any outstanding resolution and return the new navigation ticket.
    pub fn begin_selection(&mut self) -> u64 {
        self.selection.chat = None;
        self.selection.generation += 1;
        self.selection.generation
    }

    pub fn selection_generation(&self) -> u64 {
        self.selection.generation
    }

    /// Take a request once, even when the chat is currently hidden.
    pub fn take_chat_selection(&mut self) -> Option<ChatSelection> {
        self.selection.chat.take()
    }

    /// The project at `ix` left the list: the project shown stays the one shown; none is
    /// when it was this one.
    pub(super) fn deselect_removed(&mut self, ix: usize) {
        if self.selection.active == Some(ix) {
            self.begin_selection();
            self.selection.presented = Presented::default();
        }
        self.selection.active = match self.selection.active {
            Some(active) if active == ix => None,
            Some(active) if active > ix => Some(active - 1),
            other => other,
        };
    }

    /// The project whose chat the window's Chat panel shows: the project shown, while
    /// the panel shows; `None` while it is hidden, and for a copy tests run on, which has
    /// no chat.
    pub fn chat_shown(&self) -> Option<usize> {
        self.selection.active.filter(|&ix| self.window().chat_shown && self.projects[ix].tests_of.is_none())
    }

    /// Show the project at `ix` with its chat in the window's Chat panel, open at
    /// `thread` when one is given, or hide the panel for `None`; remembered. Fails for a
    /// copy tests run on, which has no chat.
    pub fn show_chat(&mut self, ix: Option<usize>, thread: Option<String>) -> anyhow::Result<()> {
        if let Some(project) = ix.and_then(|ix| self.projects.get(ix)) {
            project.expect_chat()?;
        }
        if let Some(ix) = ix
            && self.selection.active != Some(ix)
        {
            self.activate(ix)?;
        }
        let opens_thread = thread.is_some() && ix.is_some();
        if let Some(thread) = thread.filter(|_| ix.is_some()) {
            self.begin_selection();
            self.selection.chat = Some(ChatSelection::Open(thread));
        }
        if !self.change_window(|window| window.show_chat(ix.is_some())) && opens_thread {
            self.changed();
        }
        Ok(())
    }

    /// Show the files of the project at `ix`, with its original workspace, in place of any
    /// chat: the Chat panel hides, and the window's other panels stay as they are.
    pub fn show_files(&mut self, ix: usize) -> anyhow::Result<()> {
        self.activate(ix)?;
        self.change_window(|window| window.show_chat(false));
        Ok(())
    }

    /// Show the chat of the project at `ix`, which resumes its last conversation when the
    /// project shows no thread's workspace.
    pub fn resume_chat(&mut self, ix: usize) -> anyhow::Result<()> {
        self.show_chat(Some(ix), None)?;
        if self.selected_thread().is_none() {
            self.activate(ix)?;
            self.selection.chat = Some(ChatSelection::Resume(self.saved_thread_selection(ix)));
        }
        Ok(())
    }

    /// Select a thread from the title bar without changing panel visibility.
    pub fn switch_chat_thread(&mut self, ix: usize, thread: String) -> anyhow::Result<()> {
        if self.selection.active != Some(ix) {
            self.activate(ix)?;
        }
        self.begin_selection();
        self.selection.chat = Some(ChatSelection::Open(thread));
        self.changed();
        Ok(())
    }

    /// Show `resolved`: its project, with that workspace and its thread. Fails, changing
    /// nothing, when it is no longer what its project holds for its thread.
    pub fn present(&mut self, resolved: &ResolvedWorkspace) -> anyhow::Result<()> {
        let ix = self.validate_workspace(resolved)?;
        self.begin_selection();
        self.install_selection(ix, resolved)?;
        self.selection.chat = Some(match &resolved.thread {
            Some(id) => ChatSelection::Reveal(id.clone()),
            None => ChatSelection::Original,
        });
        Ok(())
    }

    /// Commit a panel request without echoing a second request to that panel.
    pub fn commit_selection(&mut self, ticket: u64, resolved: &ResolvedWorkspace) -> anyhow::Result<()> {
        anyhow::ensure!(ticket == self.selection.generation, "Another workspace was selected");
        let ix = self.validate_workspace(resolved)?;
        self.install_selection(ix, resolved)
    }

    /// Both navigation directions install the same model and focus it once.
    fn install_selection(&mut self, ix: usize, resolved: &ResolvedWorkspace) -> anyhow::Result<()> {
        self.enter(ix)?;
        self.selection.presented = Presented { thread: resolved.thread.clone(), key: Some(resolved.key.clone()).filter(|key| *key != WorkspaceKey::Original) };
        self.remember_selection(ix);
        match &resolved.handle {
            WorkspaceHandle::Local { workspace, .. } => workspace.update(|w| w.request_focus(Focus::Default)),
            WorkspaceHandle::Remote(remote) => remote.connect(),
        }
        self.persist();
        self.changed();
        Ok(())
    }

    /// Whether the project shown is `owner`, with the workspace its thread `thread`
    /// works in as of `revision`.
    pub fn presents(&self, owner: &ProjectRef, thread: &str, revision: u64) -> bool {
        let Ok(ix) = self.index_of(owner) else {
            return false;
        };
        if self.selection.active != Some(ix) || self.selection.presented.thread.as_deref() != Some(thread) {
            return false;
        }
        let shown = self.selection.presented.key.clone().unwrap_or(WorkspaceKey::Original);
        self.projects[ix].registry.assignment(thread).is_some_and(|(key, binding)| *key == shown && binding.revision == revision)
    }

    /// Show the project at `ix` with its original workspace, whichever thread's showed
    /// before; remembered.
    pub fn show_original(&mut self, ix: usize) -> anyhow::Result<()> {
        self.activate(ix)?;
        self.remember_selection(ix);
        Ok(())
    }

    /// Show the remote project whose original workspace is `workspace` and wait until it is
    /// connected, so that its machine knows this window's editors.
    pub async fn show_remote(ide: &Model<Ide>, workspace: &Rc<dyn RemoteWorkspace>) -> anyhow::Result<()> {
        ide.update(|ide| {
            let ix = ide.projects.iter().position(|project| project.remote().is_some_and(|remote| Rc::ptr_eq(remote, workspace)));
            ide.show_original(ix.ok_or_else(|| anyhow::anyhow!("The project was closed"))?)
        })?;
        let deadline = Instant::now() + CONNECT_TIMEOUT;
        while workspace.connection() == Connection::Connecting {
            anyhow::ensure!(Instant::now() < deadline, "Still connecting to {}", label(&workspace.location()));
            runtime::sleep(CONNECT_POLL).await;
        }
        match workspace.connection() {
            Connection::Offline(reason) => anyhow::bail!("{reason}"),
            Connection::Idle | Connection::Connecting | Connection::Online => Ok(()),
        }
    }

    /// The thread shown with the project shown; `None` while it shows its original
    /// workspace for no thread.
    pub fn selected_thread(&self) -> Option<&str> {
        self.selection.presented.thread.as_deref()
    }

    /// The thread the project at `ix` showed last with its workspace, as the last
    /// session left it.
    pub fn saved_thread_selection(&self, ix: usize) -> Option<String> {
        let project = self.projects.get(ix)?;
        self.state.borrow().thread_selection(project.machine().as_deref(), &project.path)
    }

    /// Remember which thread the project at `ix` shows.
    fn remember_selection(&mut self, ix: usize) {
        let project = &self.projects[ix];
        let mut state = self.state.borrow_mut();
        if state.set_thread_selection(project.machine().as_deref(), &project.path, self.selection.presented.thread.clone()) {
            state.save_or_report(&self.events);
        }
    }

    /// The handle of the workspace shown for the project at `ix`: the one presented, when
    /// the project is the one shown, else its original.
    fn shown_handle(&self, ix: usize) -> Option<WorkspaceHandle> {
        let project = &self.projects[ix];
        let presented = self.selection.presented.key.as_ref().filter(|_| self.selection.active == Some(ix)).and_then(|key| project.registry.child(key));
        presented.map(|child| child.handle(self.frontend)).or_else(|| project.handle(self.frontend))
    }
}

#[cfg(test)]
mod tests {
    use super::Selection;

    #[test]
    fn the_shown_project_stays_shown() {
        // Each case: where the shown project starts and ends, after moving 'b' (1) to 'd' (3) and back.
        for (start, down, up) in [(0, 0, 0), (1, 3, 1), (2, 1, 2), (3, 2, 3)] {
            let mut selection = Selection { active: Some(start), ..Selection::default() };
            selection.follow_move(1, 3);
            assert_eq!(selection.active, Some(down), "moving down, shown at {start}");
            selection.follow_move(3, 1);
            assert_eq!(selection.active, Some(up), "moving back, shown at {start}");
        }
    }

    #[test]
    fn no_shown_project_stays_none() {
        let mut selection = Selection::default();
        selection.follow_move(0, 3);
        assert_eq!(selection.active, None);
    }
}
