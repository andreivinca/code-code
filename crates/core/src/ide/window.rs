//! What the engine remembers of how the window shows it: which panels show and what is in
//! them ([`WindowState`]), and how the Projects panel shows the list.

use std::cell::Ref;

use super::{Ide, ProjectsView};
use crate::state::WindowState;

impl Ide {
    /// How the window shows the engine.
    pub fn window(&self) -> Ref<'_, WindowState> {
        Ref::map(self.state.borrow(), |state| &state.window)
    }

    /// Change how the window shows the engine with `change`, which says whether it
    /// changed anything: when it did, the state is saved and frontends hear of it.
    /// Returns whether it did.
    pub fn change_window(&mut self, change: impl FnOnce(&mut WindowState) -> bool) -> bool {
        {
            let mut state = self.state.borrow_mut();
            if !change(&mut state.window) {
                return false;
            }
            state.save_or_report(&self.events);
        }
        self.changed();
        true
    }

    /// How the Projects panel shows the list.
    pub fn projects_view(&self) -> &ProjectsView {
        &self.projects_view
    }

    /// Show the list in the Projects panel as `view` says, connecting to the machines it
    /// expands; not kept between sessions.
    pub fn set_projects_view(&mut self, view: ProjectsView) {
        for machine in view.expanded.iter().filter_map(|name| self.machine(name)) {
            machine.connect();
        }
        self.projects_view = view;
        self.changed();
    }

    /// Whether the Projects panel folds the rows of the threads at work of the project at
    /// `ix` under its row.
    pub fn thread_rows_collapsed(&self, ix: usize) -> bool {
        self.projects.get(ix).is_some_and(|project| self.state.borrow().thread_rows_collapsed(project.machine().as_deref(), &project.path))
    }

    /// Fold the rows of the threads at work of the project at `ix` under its row, or
    /// unfold them; remembered.
    pub fn toggle_thread_rows(&mut self, ix: usize) {
        let Some(project) = self.projects.get(ix) else {
            return;
        };
        self.state.borrow_mut().toggle_thread_rows(project.machine().as_deref(), &project.path);
        self.state.borrow().save_or_report(&self.events);
        self.changed();
    }
}
