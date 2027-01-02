//! What is remembered of how the window shows the engine: which of its panels show, how
//! wide they are, and what the right panel shows.

use std::collections::{BTreeMap, BTreeSet};

use serde::{Deserialize, Serialize};

/// How the window shows the engine. Each change says whether it changed anything; saving
/// it and telling the frontends is the caller's.
#[derive(Debug, Default, Clone, Serialize, Deserialize)]
pub struct WindowState {
    /// Width of the Projects panel, in pixels.
    pub projects_width: Option<f32>,
    /// Whether the Projects panel is hidden.
    #[serde(default)]
    pub projects_hidden: bool,
    /// Width of the Lead panel, left of the Projects panel, in pixels.
    pub lead_width: Option<f32>,
    /// Whether the Lead panel is hidden.
    #[serde(default)]
    pub lead_hidden: bool,
    /// The machine added whose Lead the Lead panel shows; this machine's when `None`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub lead_machine: Option<String>,
    /// Width of the Chat panel, right of the Projects panel, in pixels.
    pub chat_width: Option<f32>,
    /// Whether the Chat panel shows, with the chat of the project shown.
    #[serde(default)]
    pub chat_shown: bool,
    /// Height of the bottom panel (a project's terminals), in pixels.
    pub bottom_panel_height: Option<f32>,
    /// Height of the results under a query that ran, in pixels.
    pub results_height: Option<f32>,
    /// Width of the right panel (Explorer, Search, Changes, Tests), in pixels.
    pub right_panel_width: Option<f32>,
    /// The right panel's tab shown; the Explorer when `None`.
    pub right_panel_tab: Option<RightPanelTab>,
    /// Whether the right panel (Explorer, Search, Changes, Tests) is hidden.
    #[serde(default)]
    pub right_panel_hidden: bool,
    /// Whether the editor area (the open files and the terminal panel) is hidden.
    #[serde(default)]
    pub editor_area_hidden: bool,
    /// Whether the editor area shows only because a tab opened while it was hidden (a
    /// file, a diff, a subagent), not because the user showed it: it hides again once
    /// its last tab closes.
    #[serde(default)]
    pub editor_area_shown_for_tabs: bool,
    /// How the Changes panel lays out the changed files.
    #[serde(default)]
    pub changes_layout: ChangesLayout,
    /// Where the user put the circles of the network's graph, by what each stands for: a
    /// machine's place in the graph, a project's from its machine.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub network_places: BTreeMap<String, (f32, f32)>,
    /// The machines that were test machines when they last said, which the panels show so
    /// before they are reached.
    #[serde(default, skip_serializing_if = "BTreeSet::is_empty")]
    pub test_machines: BTreeSet<String>,
}

/// How the Changes panel lays out the changed files.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ChangesLayout {
    /// In their folders, as a tree.
    #[default]
    Tree,
    /// One after the other, each with its folder beside its name.
    List,
}

/// The tabs of the window's right panel.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RightPanelTab {
    /// The Solution Explorer (a folder's Explorer).
    #[default]
    Explorer,
    Search,
    /// The working tree's changes, in a git repository.
    Changes,
    /// The project's test runs, when it has some or a command for them.
    Tests,
}

impl RightPanelTab {
    /// The tabs, in the order they show.
    pub const ALL: [RightPanelTab; 4] = [RightPanelTab::Explorer, RightPanelTab::Search, RightPanelTab::Changes, RightPanelTab::Tests];

    /// The tab `by` tabs further, going round at the ends.
    pub fn stepped(self, by: isize) -> Self {
        let at = Self::ALL.iter().position(|tab| *tab == self).unwrap_or_default();
        Self::ALL[(at as isize + by).rem_euclid(Self::ALL.len() as isize) as usize]
    }
}

impl WindowState {
    /// How a window shows the engine the first time: the Projects panel, the Chat panel and
    /// the Explorer. The editor area shows once a file opens, the Lead panel once asked for.
    pub fn first() -> Self {
        Self { chat_shown: true, lead_hidden: true, editor_area_hidden: true, ..Self::default() }
    }

    /// Whether the window shows its Projects panel.
    pub fn projects_panel_visible(&self) -> bool {
        !self.projects_hidden
    }

    /// Show the window's Projects panel, or hide it.
    pub fn set_projects_panel_visible(&mut self, visible: bool) -> bool {
        replace(&mut self.projects_hidden, !visible)
    }

    /// Show the window's Projects panel when it is hidden, else hide it.
    pub fn toggle_projects_panel(&mut self) {
        self.projects_hidden = !self.projects_hidden;
    }

    /// Whether the window shows its Lead panel.
    pub fn lead_panel_visible(&self) -> bool {
        !self.lead_hidden
    }

    /// Show the window's Lead panel, or hide it.
    pub fn set_lead_panel_visible(&mut self, visible: bool) -> bool {
        replace(&mut self.lead_hidden, !visible)
    }

    /// Show the window's Lead panel when it is hidden, else hide it.
    pub fn toggle_lead_panel(&mut self) {
        self.lead_hidden = !self.lead_hidden;
    }

    /// Show the window's Chat panel, or hide it.
    pub fn show_chat(&mut self, shown: bool) -> bool {
        replace(&mut self.chat_shown, shown)
    }

    /// Whether the window shows its right panel (Explorer, Search, Changes).
    pub fn right_panel_visible(&self) -> bool {
        !self.right_panel_hidden
    }

    /// Show the window's right panel, or hide it.
    pub fn set_right_panel_visible(&mut self, visible: bool) -> bool {
        replace(&mut self.right_panel_hidden, !visible)
    }

    /// Show the window's right panel when it is hidden, else hide it.
    pub fn toggle_right_panel(&mut self) {
        self.right_panel_hidden = !self.right_panel_hidden;
    }

    /// Whether the window shows its editor area (the open files and the terminal panel).
    pub fn editor_area_visible(&self) -> bool {
        !self.editor_area_hidden
    }

    /// Show the window's editor area, or hide it, as the user asks: it stays as it is
    /// when its tabs close. Whether it was hidden.
    pub fn set_editor_area_visible(&mut self, visible: bool) -> bool {
        self.editor_area_shown_for_tabs = false;
        replace(&mut self.editor_area_hidden, !visible)
    }

    /// Show the window's editor area when it is hidden, else hide it, as the user asks.
    pub fn toggle_editor_area(&mut self) {
        self.editor_area_shown_for_tabs = false;
        self.editor_area_hidden = !self.editor_area_hidden;
    }

    /// Show the window's editor area for a tab opening in it, to hide it again once its
    /// last tab closes when it was hidden. Whether it was hidden.
    pub fn show_editor_area_for_tabs(&mut self) -> bool {
        if !self.editor_area_hidden {
            return false;
        }
        self.editor_area_hidden = false;
        self.editor_area_shown_for_tabs = true;
        true
    }

    /// Hide the window's editor area, its last tab closed, when it shows only for its
    /// tabs. Whether it hid.
    pub fn hide_editor_area_left_empty(&mut self) -> bool {
        if !replace(&mut self.editor_area_shown_for_tabs, false) {
            return false;
        }
        self.editor_area_hidden = true;
        true
    }

    /// The tab the window's right panel shows.
    pub fn right_panel_tab(&self) -> RightPanelTab {
        self.right_panel_tab.unwrap_or_default()
    }

    /// Show `tab` in the window's right panel, showing the panel too.
    pub fn show_right_panel_tab(&mut self, tab: RightPanelTab) -> bool {
        let chosen = replace(&mut self.right_panel_tab, Some(tab));
        let shown = replace(&mut self.right_panel_hidden, false);
        chosen || shown
    }

    /// Lay out the changed files in the window's Changes panel as `layout` says.
    pub fn set_changes_layout(&mut self, layout: ChangesLayout) -> bool {
        replace(&mut self.changes_layout, layout)
    }
}

/// Put `value` in `slot`, and say whether that changed it.
fn replace<T: PartialEq>(slot: &mut T, value: T) -> bool {
    if *slot == value {
        return false;
    }
    *slot = value;
    true
}

#[cfg(test)]
mod tests {
    use super::{RightPanelTab, WindowState};

    #[test]
    fn the_right_panels_tabs_go_round() {
        assert_eq!(RightPanelTab::Explorer.stepped(1), RightPanelTab::Search);
        assert_eq!(RightPanelTab::Explorer.stepped(-1), RightPanelTab::Tests);
    }

    #[test]
    fn the_editor_area_shows_unless_it_was_hidden() {
        let mut state = WindowState::default();
        assert!(state.editor_area_visible());
        state.toggle_editor_area();
        let saved: WindowState = serde_json::from_str(&serde_json::to_string(&state).unwrap()).unwrap();
        assert!(!saved.editor_area_visible());
        assert!(state.set_editor_area_visible(true));
        assert!(state.editor_area_visible());
    }

    #[test]
    fn the_editor_area_shown_for_a_tab_hides_with_its_last_tab_unless_the_user_showed_it() {
        let mut state = WindowState::default();
        assert!(!state.show_editor_area_for_tabs());
        assert!(!state.hide_editor_area_left_empty());
        assert!(state.editor_area_visible());

        state.toggle_editor_area();
        assert!(state.show_editor_area_for_tabs());
        assert!(state.editor_area_visible());
        assert!(state.hide_editor_area_left_empty());
        assert!(!state.editor_area_visible());

        assert!(state.show_editor_area_for_tabs());
        state.toggle_editor_area();
        state.toggle_editor_area();
        assert!(!state.hide_editor_area_left_empty());
        assert!(state.editor_area_visible());
    }
}
