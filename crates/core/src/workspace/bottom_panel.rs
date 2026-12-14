//! The bottom panel's tabs as callers name them, and what they do with them:
//! select, open, close and rename terminals, and send them input.

use std::path::Path;

use super::{DebugSection, Focus, Workspace};
use crate::events::{Event, TerminalId};
use crate::paths;
use crate::terminal::{Terminal, TerminalKind};

/// The id of the Debug tab, which is not a terminal.
pub const DEBUG_TAB_ID: &str = "panel:debug";

/// What a caller is told who sends terminal input to the Debug tab.
const NO_INPUT_TO_DEBUG_TAB: &str = "The Debug tab cannot receive terminal input; use the debugger tools";

/// A tab of the bottom panel.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PanelTab {
    /// The terminal at this index.
    Terminal(usize),
    Debug,
    /// The plugin's view at this index (a query's results).
    View(usize),
}

/// How a caller names a tab of the bottom panel.
#[derive(Clone, Copy, Debug)]
pub enum TabSelector<'a> {
    /// The tab shown.
    Selected,
    /// A terminal by its index.
    Index(usize),
    /// A tab by its id, else by its title.
    Name(&'a str),
}

/// What a caller sees of a tab: its stable id and its title.
pub struct PanelTabInfo {
    pub tab: PanelTab,
    pub id: String,
    pub title: String,
}

fn resolve_tab(which: TabSelector, active: Option<PanelTab>, tabs: &[PanelTabInfo]) -> anyhow::Result<PanelTab> {
    match which {
        TabSelector::Selected => active.ok_or_else(|| anyhow::anyhow!("No bottom-panel tab is selected; use list_terminals")),
        TabSelector::Index(index) => tabs.iter().find(|tab| tab.tab == PanelTab::Terminal(index)).map(|tab| tab.tab)
            .ok_or_else(|| anyhow::anyhow!("No terminal tab {index}; use list_terminals")),
        TabSelector::Name(query) => {
            if let Some(tab) = tabs.iter().find(|tab| tab.id == *query) {
                return Ok(tab.tab);
            }
            anyhow::ensure!(!query.starts_with("terminal:") && !query.starts_with("view:") && query != DEBUG_TAB_ID, "No tab with id '{query}' in this project; use list_terminals");
            let matches: Vec<_> = tabs.iter().filter(|tab| tab.title.eq_ignore_ascii_case(query)).collect();
            match matches.as_slice() {
                [tab] => Ok(tab.tab),
                [] => anyhow::bail!("No bottom-panel tab '{query}'; use list_terminals"),
                _ => anyhow::bail!("Several tabs are named '{query}'; use an id from list_terminals"),
            }
        }
    }
}

fn validate_title(title: &str) -> anyhow::Result<()> {
    anyhow::ensure!(!title.trim().is_empty(), "The terminal title cannot be blank");
    anyhow::ensure!(!title.chars().any(char::is_control), "Terminal titles must be a single line without control characters");
    Ok(())
}

/// The stable id callers use for a results tab.
pub fn view_tab_id(id: u64) -> String {
    format!("view:{id}")
}

/// The stable id callers use for a terminal tab.
pub fn terminal_tab_id(id: TerminalId) -> String {
    format!("terminal:{}", id.as_u64())
}

impl Workspace {
    /// The tab the bottom panel shows.
    pub fn active_panel_tab(&self) -> Option<PanelTab> {
        if self.debug.is_active() && self.debug_tab_active {
            return Some(PanelTab::Debug);
        }
        if self.view_tab_active && let Some(ix) = self.panel_views.active_index() {
            return Some(PanelTab::View(ix));
        }
        self.terminals.active_index().map(PanelTab::Terminal)
    }

    /// Every tab of the bottom panel: the Debug tab while debugging, then the terminals.
    pub fn panel_tabs(&self) -> Vec<PanelTabInfo> {
        let mut tabs = Vec::new();
        if self.debug.is_active() {
            tabs.push(PanelTabInfo { tab: PanelTab::Debug, id: DEBUG_TAB_ID.into(), title: "Debug".into() });
        }
        tabs.extend(self.terminals.iter().enumerate().map(|(index, terminal)| PanelTabInfo {
            tab: PanelTab::Terminal(index),
            id: terminal_tab_id(terminal.id()),
            title: terminal.title.clone(),
        }));
        tabs.extend(self.panel_views.iter().enumerate().map(|(index, panel)| PanelTabInfo {
            tab: PanelTab::View(index),
            id: view_tab_id(panel.id),
            title: panel.view.title.clone(),
        }));
        tabs
    }

    pub fn resolve_panel_tab(&self, which: TabSelector) -> anyhow::Result<PanelTab> {
        resolve_tab(which, self.active_panel_tab(), &self.panel_tabs())
    }

    /// The index of the terminal `tab` is. The Debug tab is not one: `debug_tab`
    /// says so in the words of what the caller wanted of it.
    fn panel_terminal_index(&self, tab: PanelTab, debug_tab: &str) -> anyhow::Result<usize> {
        let index = match tab {
            PanelTab::Terminal(index) => index,
            PanelTab::Debug => anyhow::bail!("{debug_tab}"),
            PanelTab::View(_) => anyhow::bail!("That tab shows results, not a terminal; read it with get_view"),
        };
        anyhow::ensure!(index < self.terminals.len(), "No terminal tab {index}; use list_terminals");
        Ok(index)
    }

    /// The terminal `tab` is, as [`Self::panel_terminal_index`] finds it.
    fn panel_terminal(&self, tab: PanelTab, debug_tab: &str) -> anyhow::Result<&Terminal> {
        let index = self.panel_terminal_index(tab, debug_tab)?;
        Ok(&self.terminals[index])
    }

    /// The text of a tab: a terminal's output, or the Debug tab's section as lines.
    pub fn panel_tab_lines(&self, tab: PanelTab) -> Vec<String> {
        match tab {
            PanelTab::Terminal(index) => self.terminals.get(index).map(Terminal::text_lines).unwrap_or_default(),
            PanelTab::Debug => self.debug_view.text_lines(),
            PanelTab::View(index) => self.panel_views.get(index).map(|panel| panel.view.text_lines()).unwrap_or_default(),
        }
    }

    /// Show the Debug tab of the terminal panel; it is there only while debugging.
    pub fn show_debug_tab(&mut self) {
        if self.debug.is_active() {
            self.debug_tab_active = true;
            self.bottom_panel_visible = true;
        }
        self.changed();
    }

    /// Show the terminal `id` as the active tab of the panel, and the panel with
    /// it. The caller says that the workspace changed.
    pub(super) fn reveal_terminal(&mut self, id: TerminalId) {
        if let Some(ix) = self.terminals.position(|terminal| terminal.id() == id) {
            self.terminals.activate(ix);
        }
        self.debug_tab_active = false;
        self.view_tab_active = false;
        self.bottom_panel_visible = true;
    }

    /// Move the terminal tab at `from` to `to`.
    pub fn move_terminal(&mut self, from: usize, to: usize) {
        self.terminals.move_item(from, to);
        self.changed();
    }

    /// Show the terminal tab at `ix` and give it the keyboard.
    pub fn select_terminal_tab(&mut self, ix: usize) {
        self.terminals.activate(ix);
        self.debug_tab_active = false;
        self.view_tab_active = false;
        self.focus_terminal();
        self.changed();
    }

    /// Show or hide the panel; showing it focuses a terminal, starting one if there is none.
    pub fn toggle_terminal_panel(&mut self) {
        self.bottom_panel_visible = !self.bottom_panel_visible;
        if self.bottom_panel_visible {
            if self.terminals.is_empty() {
                self.reveal_new_shell();
            }
            self.focus_terminal();
        }
        self.changed();
    }

    /// A new shell in a tab of its own, with the keyboard.
    pub fn new_terminal_tab(&mut self) {
        if self.reveal_new_shell() {
            self.focus_terminal();
        }
    }

    /// Open a shell and show its tab. Returns whether it started.
    fn reveal_new_shell(&mut self) -> bool {
        let Ok(id) = self.new_shell() else {
            return false;
        };
        self.reveal_terminal(id);
        true
    }

    pub(super) fn focus_terminal(&mut self) {
        if let Some(id) = self.terminals.active().map(Terminal::id) {
            self.request_focus(Focus::Terminal(id));
        }
    }

    /// Show `tab`, and the Debug tab's `section` when one is named.
    pub fn select_panel_tab(&mut self, tab: PanelTab, section: Option<&str>) -> anyhow::Result<()> {
        match tab {
            PanelTab::Debug => {
                if let Some(section) = section {
                    self.select_debug_section(DebugSection::named(section)?);
                }
                self.show_debug_tab();
                self.request_focus(Focus::Workspace);
                self.changed();
            }
            PanelTab::Terminal(index) => {
                anyhow::ensure!(section.is_none(), "section is only available for the Debug tab");
                self.bottom_panel_visible = true;
                self.select_terminal_tab(index);
            }
            PanelTab::View(index) => {
                anyhow::ensure!(section.is_none(), "section is only available for the Debug tab");
                anyhow::ensure!(index < self.panel_views.len(), "No results tab {index}; use list_terminals");
                self.select_panel_view(index);
            }
        }
        Ok(())
    }

    /// Open a shell in `cwd` (relative to the project's folder), shown unless `select` is off.
    pub fn open_terminal(&mut self, title: Option<&str>, cwd: Option<&Path>, select: bool) -> anyhow::Result<usize> {
        let base = self.base_dir();
        let cwd = cwd.map(|cwd| base.join(cwd)).unwrap_or(base);
        let cwd = paths::canonical(&cwd).filter(|path| path.is_dir()).ok_or_else(|| anyhow::anyhow!("No terminal working directory: {}", cwd.display()))?;
        let title = if let Some(title) = title {
            validate_title(title)?;
            title.to_string()
        } else {
            self.next_shell_title()
        };
        let id = self.add_terminal(TerminalKind::Shell, &title, None, cwd)?;
        let index = self.terminals.position(|terminal| terminal.id() == id).ok_or_else(|| anyhow::anyhow!("The terminal closed before it was listed"))?;
        if select {
            self.reveal_terminal(id);
        }
        Ok(index)
    }

    /// Open a shell titled `title` in the project's folder, show and focus it, and run
    /// `command` in it.
    pub fn run_in_new_terminal(&mut self, title: &str, command: &str) -> anyhow::Result<()> {
        let tab = PanelTab::Terminal(self.open_terminal(Some(title), None, true)?);
        self.execute_terminal_command(tab, command)?;
        self.focus_terminal();
        self.changed();
        Ok(())
    }

    pub(super) fn next_shell_title(&self) -> String {
        let base = if cfg!(windows) {
            "PowerShell"
        } else {
            "Terminal"
        };
        for suffix in 1.. {
            let title = if suffix == 1 {
                base.to_string()
            } else {
                format!("{base} {suffix}")
            };
            if !self.terminals.iter().any(|terminal| terminal.title.eq_ignore_ascii_case(&title)) {
                return title;
            }
        }
        unreachable!()
    }

    /// Close a terminal or results tab; the Debug tab goes when debugging stops.
    pub fn close_panel_tab(&mut self, tab: PanelTab) -> anyhow::Result<()> {
        if let PanelTab::View(index) = tab {
            anyhow::ensure!(index < self.panel_views.len(), "No results tab {index}; use list_terminals");
            self.close_panel_view(index);
            return Ok(());
        }
        let index = self.panel_terminal_index(tab, "The Debug tab is not a terminal; use stop to end the debugging session")?;
        self.close_terminal(index);
        Ok(())
    }

    /// Move a terminal tab to index `to` among the terminals; the Debug tab has its own place.
    pub fn move_panel_tab(&mut self, tab: PanelTab, to: usize) -> anyhow::Result<()> {
        let index = self.panel_terminal_index(tab, "The Debug tab has a fixed place; only terminals move")?;
        let count = self.terminals.len();
        anyhow::ensure!(to < count, "No terminal index {to}; there are {count} terminals");
        self.move_terminal(index, to);
        Ok(())
    }

    pub fn rename_panel_tab(&mut self, tab: PanelTab, title: &str) -> anyhow::Result<()> {
        validate_title(title)?;
        let index = self.panel_terminal_index(tab, "The Debug tab has a fixed title")?;
        self.terminals[index].title = title.to_string();
        self.changed();
        Ok(())
    }

    /// Run `command` in a terminal: its text, then one Enter. Returns how many bytes were written.
    pub fn execute_terminal_command(&mut self, tab: PanelTab, command: &str) -> anyhow::Result<usize> {
        let terminal = self.panel_terminal(tab, NO_INPUT_TO_DEBUG_TAB)?;
        let length = terminal.execute_command(command)?;
        self.events.emit(Event::TerminalChanged { workspace: self.id, terminal: terminal.id() });
        Ok(length)
    }

    /// Send `text` to a terminal as raw input, then an Enter when `press_enter` is set.
    /// Returns how many bytes were written.
    pub fn send_terminal_input(&mut self, tab: PanelTab, text: &str, press_enter: bool) -> anyhow::Result<usize> {
        let terminal = self.panel_terminal(tab, NO_INPUT_TO_DEBUG_TAB)?;
        let length = terminal.send_input(text, press_enter)?;
        self.events.emit(Event::TerminalChanged { workspace: self.id, terminal: terminal.id() });
        Ok(length)
    }

    /// Paste an image into a terminal as [`crate::terminal::Terminal::paste_image`] does;
    /// returns where the image was saved.
    pub fn paste_terminal_image(&mut self, tab: PanelTab, bytes: &[u8], extension: &str) -> anyhow::Result<std::path::PathBuf> {
        let terminal = self.panel_terminal(tab, "The Debug tab cannot receive an image; paste it into a terminal")?;
        let path = terminal.paste_image(bytes, extension)?;
        self.events.emit(Event::TerminalChanged { workspace: self.id, terminal: terminal.id() });
        Ok(path)
    }

    /// Select lines `first` to `last` of a terminal's output (1-based, as
    /// [`Workspace::panel_tab_lines`] numbers them), scrolled into view, and copy them
    /// to the clipboard when `copy` is on. Returns the text selected.
    pub fn select_terminal_lines(&mut self, tab: PanelTab, first: usize, last: usize, copy: bool) -> anyhow::Result<String> {
        let terminal = self.panel_terminal(tab, "The Debug tab has no text to select; read it with get_terminal_output")?;
        let text = terminal.select_lines(first, last)?;
        self.events.emit(Event::TerminalChanged { workspace: self.id, terminal: terminal.id() });
        if copy {
            self.events.emit(Event::CopyToClipboard(text.clone()));
        }
        Ok(text)
    }

    /// The text selected in a terminal; `None` when nothing is.
    pub fn terminal_selection(&self, tab: PanelTab) -> anyhow::Result<Option<String>> {
        let terminal = self.panel_terminal(tab, "The Debug tab has no text selection")?;
        Ok(terminal.selected_text())
    }

    pub fn set_bottom_panel_visible(&mut self, visible: bool) {
        self.bottom_panel_visible = visible;
        self.changed();
    }
}

#[cfg(test)]
mod tests {
    use super::{PanelTab, PanelTabInfo, TabSelector, resolve_tab, validate_title};

    fn tab(index: usize, id: &str, title: &str) -> PanelTabInfo {
        PanelTabInfo { tab: PanelTab::Terminal(index), id: id.into(), title: title.into() }
    }

    #[test]
    fn stable_ids_survive_tab_removal_and_ambiguous_titles_are_rejected() {
        let before = [tab(0, "terminal:one", "Shell"), tab(1, "terminal:two", "Shell")];
        assert!(resolve_tab(TabSelector::Name("Shell"), None, &before).is_err());
        assert_eq!(resolve_tab(TabSelector::Name("terminal:two"), None, &before).unwrap(), PanelTab::Terminal(1));
        let after = [tab(0, "terminal:two", "Shell")];
        assert_eq!(resolve_tab(TabSelector::Name("terminal:two"), None, &after).unwrap(), PanelTab::Terminal(0));
        assert!(resolve_tab(TabSelector::Name("terminal:one"), None, &after).is_err());
        let misleading_title = [tab(0, "terminal:three", "terminal:one")];
        assert!(resolve_tab(TabSelector::Name("terminal:one"), None, &misleading_title).is_err());
    }

    #[test]
    fn reads_the_actual_selected_panel_and_preserves_legacy_terminal_indexes() {
        let tabs = [PanelTabInfo { tab: PanelTab::Debug, id: "panel:debug".into(), title: "Debug".into() }, tab(0, "terminal:one", "Build")];
        assert_eq!(resolve_tab(TabSelector::Selected, Some(PanelTab::Debug), &tabs).unwrap(), PanelTab::Debug);
        assert_eq!(resolve_tab(TabSelector::Index(0), Some(PanelTab::Debug), &tabs).unwrap(), PanelTab::Terminal(0));
        assert_eq!(resolve_tab(TabSelector::Name("build"), None, &tabs).unwrap(), PanelTab::Terminal(0));
        assert!(resolve_tab(TabSelector::Index(1), None, &tabs).is_err());
        assert!(resolve_tab(TabSelector::Selected, None, &[]).is_err());
    }

    #[test]
    fn tab_titles_cannot_inject_multiline_or_terminal_control_text() {
        assert!(validate_title("Build logs").is_ok());
        for title in ["", "  ", "Build\nlogs", "\x1b[31mBuild"] {
            assert!(validate_title(title).is_err());
        }
    }
}
