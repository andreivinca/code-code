//! What the engine remembers of how the window shows it: which panels show, the
//! right panel's tab, the Changes panel's layout, and how the Projects panel
//! shows the list.

use super::Ide;
use crate::state::{AppState, ChangesLayout, ProjectsView, RightPanelTab};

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
    fn remember(&mut self, change: impl FnOnce(&mut AppState) -> bool) {
        {
            let mut state = self.state.borrow_mut();
            if !change(&mut state) {
                return;
            }
            state.save_or_report(&self.events);
        }
        self.changed();
    }
}
