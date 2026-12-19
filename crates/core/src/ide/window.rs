//! What the engine remembers of how the window shows it: which panels show, the
//! right panel's tab, the Changes panel's layout, how the Projects panel
//! shows the list, and whether the Chat panel shows.

use super::Ide;
use crate::state::{AppState, ChangesLayout, ProjectsView, RightPanelTab};

/// One-shot handoff to the panel of the active owner. Open and Resume need workspace resolution.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ChatSelection {
    Open(String),
    Resume(Option<String>),
    Reveal(String),
    Original,
}

impl Ide {
    /// Supersede any outstanding resolution and return the new navigation ticket.
    pub fn begin_selection(&mut self) -> u64 {
        self.chat_selection = None;
        self.selection_generation += 1;
        self.selection_generation
    }

    pub fn selection_generation(&self) -> u64 {
        self.selection_generation
    }

    /// Take a request once, even when the chat is currently hidden.
    pub fn take_chat_selection(&mut self) -> Option<ChatSelection> {
        self.chat_selection.take()
    }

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

    /// Whether the window shows its editor area (the open files and the terminal panel).
    pub fn editor_area_visible(&self) -> bool {
        self.state.borrow().editor_area_visible()
    }

    /// Show the window's editor area, or hide it; remembered.
    pub fn set_editor_area_visible(&mut self, visible: bool) {
        self.remember(|state| state.set_editor_area_visible(visible));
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

    /// The project whose chat the window's Chat panel shows: the project shown, while
    /// the panel shows; `None` while it is hidden.
    pub fn chat_shown(&self) -> Option<usize> {
        self.active.filter(|_| self.state.borrow().chat_shown)
    }

    /// Show the project at `ix` with its chat in the window's Chat panel, open at
    /// `thread` when one is given, or hide the panel for `None`; remembered.
    pub fn show_chat(&mut self, ix: Option<usize>, thread: Option<String>) -> anyhow::Result<()> {
        if let Some(ix) = ix
            && self.active != Some(ix)
        {
            self.activate(ix)?;
        }
        let opens_thread = thread.is_some() && ix.is_some();
        if let Some(thread) = thread.filter(|_| ix.is_some()) {
            self.begin_selection();
            self.chat_selection = Some(ChatSelection::Open(thread));
        }
        if !self.remember(|state| state.show_chat(ix.is_some())) && opens_thread {
            self.changed();
        }
        Ok(())
    }

    /// A project row resumes its last conversation when Chat is visible.
    pub fn resume_project(&mut self, ix: usize) -> anyhow::Result<()> {
        self.activate(ix)?;
        if self.chat_shown().is_some() {
            self.chat_selection = Some(ChatSelection::Resume(self.saved_thread_selection(ix)));
        }
        Ok(())
    }

    /// Select a thread from the title bar without changing panel visibility.
    pub fn switch_chat_thread(&mut self, ix: usize, thread: String) -> anyhow::Result<()> {
        if self.active != Some(ix) {
            self.activate(ix)?;
        }
        self.begin_selection();
        self.chat_selection = Some(ChatSelection::Open(thread));
        self.changed();
        Ok(())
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
