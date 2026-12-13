//! What the engine remembers of how the window shows it: which panels show, the
//! right panel's tab, the Changes panel's layout, how the Projects panel
//! shows the list, and whose chat the Chat panel shows.

use super::{Ide, ProjectEntry};
use crate::paths::same_path;
use crate::state::{AppState, ChangesLayout, ChatProject, ProjectsView, RightPanelTab};

impl Ide {
    /// How the Projects panel shows the list.
    pub fn projects_view(&self) -> ProjectsView {
        self.state.borrow().projects_view.clone()
    }

    /// Show the list in the Projects panel as `view` says, connecting to the machines it
    /// expands; not kept between sessions.
    pub fn set_projects_view(&mut self, view: ProjectsView) {
        let expanded = view.expanded.clone();
        self.state.borrow_mut().projects_view = view;
        for machine in expanded.iter().filter_map(|name| self.machine(name)) {
            machine.connect();
        }
        self.changed();
    }

    /// Whether the window shows its right panel (Explorer, Search, Changes).
    pub fn right_panel_visible(&self) -> bool {
        self.state.borrow().right_panel_visible()
    }

    /// Show the window's right panel, or hide it; remembered.
    pub fn set_right_panel_visible(&mut self, visible: bool) {
        self.remember(|state| state.set_right_panel_visible(visible));
    }

    /// The tab the window's right panel shows.
    pub fn right_panel_tab(&self) -> RightPanelTab {
        self.state.borrow().right_panel_tab()
    }

    /// Show `tab` in the window's right panel, showing the panel too; remembered.
    pub fn set_right_panel_tab(&mut self, tab: RightPanelTab) {
        self.remember(|state| state.show_right_panel_tab(tab));
    }

    /// Whether the window shows its Projects panel.
    pub fn projects_panel_visible(&self) -> bool {
        self.state.borrow().projects_panel_visible()
    }

    /// Show the window's Projects panel, or hide it; remembered.
    pub fn set_projects_panel_visible(&mut self, visible: bool) {
        self.remember(|state| state.set_projects_panel_visible(visible));
    }

    /// Whether the window shows its Lead panel.
    pub fn lead_panel_visible(&self) -> bool {
        self.state.borrow().lead_panel_visible()
    }

    /// Show the window's Lead panel, or hide it; remembered.
    pub fn set_lead_panel_visible(&mut self, visible: bool) {
        self.remember(|state| state.set_lead_panel_visible(visible));
    }

    /// The project whose chat the window's Chat panel shows; `None` while it is hidden,
    /// or when that project is no longer listed.
    pub fn chat_shown(&self) -> Option<usize> {
        let shown = self.state.borrow().chat_project.clone()?;
        self.projects.iter().position(|project| is_same_project(project, &shown))
    }

    /// Show the chat of the project at `ix` in the window's Chat panel, open at
    /// `thread` when one is given, or hide the panel for `None`; which project is
    /// remembered.
    pub fn show_chat(&mut self, ix: Option<usize>, thread: Option<String>) -> anyhow::Result<()> {
        let project = match ix {
            Some(ix) => Some(chat_project(self.projects.get(ix).ok_or_else(|| anyhow::anyhow!("No project {ix} is listed"))?)),
            None => None,
        };
        self.chat_thread = thread.filter(|_| project.is_some());
        let opens_thread = self.chat_thread.is_some();
        if !self.remember(|state| state.show_chat(project)) && opens_thread {
            self.changed();
        }
        Ok(())
    }

    /// The thread the window's Chat panel is asked to open, taken: asked once.
    pub fn take_chat_thread(&mut self) -> Option<String> {
        self.chat_thread.take()
    }

    /// How the window's Changes panel lays out the changed files.
    pub fn changes_layout(&self) -> ChangesLayout {
        self.state.borrow().changes_layout
    }

    /// Lay out the changed files in the window's Changes panel as `layout` says; remembered.
    pub fn set_changes_layout(&mut self, layout: ChangesLayout) {
        self.remember(|state| state.set_changes_layout(layout));
    }

    /// Change what is remembered of the window with `change`, which says whether it
    /// changed anything: when it did, the state is saved and frontends hear of it.
    /// Returns whether it did.
    fn remember(&mut self, change: impl FnOnce(&mut AppState) -> bool) -> bool {
        {
            let mut state = self.state.borrow_mut();
            if !change(&mut state) {
                return false;
            }
            state.save_or_report(&self.events);
        }
        self.changed();
        true
    }
}

/// `project` as the Chat panel remembers it.
fn chat_project(project: &ProjectEntry) -> ChatProject {
    ChatProject { path: project.path().to_path_buf(), machine: project.remote().map(|remote| remote.location()) }
}

/// Whether `project` is the one `shown` names, its path spelled another way.
fn is_same_project(project: &ProjectEntry, shown: &ChatProject) -> bool {
    project.remote().map(|remote| remote.location()) == shown.machine && same_path(project.path(), &shown.path)
}
