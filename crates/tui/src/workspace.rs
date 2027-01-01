//! What the app shows of one workspace: its documents, its terminals and the panels of
//! its files. The workspace itself is the engine's.

use std::path::PathBuf;

use agent_chat_tui::ShownGit;
use alacritty_terminal::term::TermMode;
use code_code_core::handle::WorkspaceHandle;
use code_code_core::plugin::remote::Connection;
use code_code_core::state::{RightPanelTab, WindowState};
use code_code_core::terminal::TerminalSize;
use code_code_core::events::TerminalId;
use code_code_core::workspace::{Command, Focus, TerminalAction};
use code_code_tui_kit::theme;
use lsp_types::Position as LspPosition;
use ratatui::crossterm::event::{KeyEvent, MouseEvent};
use ratatui::layout::{Position, Rect};
use ratatui::style::{Modifier, Style};

use crate::app::Action;
use crate::documents::Documents;
use crate::panels::{ChangesPanel, DebugPanel, Explorer, PluginTreePanel, SearchPanel, terminals};
use crate::ui::Painter;

pub struct WorkspaceView {
    pub handle: WorkspaceHandle,
    pub documents: Documents,
    pub explorer: Explorer,
    /// What shows in place of the panels of files when the project's plugin has a tree.
    pub plugin_tree: PluginTreePanel,
    pub search: SearchPanel,
    pub changes: ChangesPanel,
    pub debug: DebugPanel,
    /// Whether a document was open when last looked at, to tell when the last one closes.
    had_documents: bool,
    /// Whether the workspace could be reached when last looked at.
    was_online: bool,
    /// Why the workspace's machine could not be reached, as the user was told last.
    told_offline: Option<String>,
    /// How many requests to give something the keyboard were followed.
    focused: u64,
    /// The size a terminal was last asked to have, so it is asked once.
    resized: Option<(TerminalId, TerminalSize)>,
}

impl WorkspaceView {
    pub fn new(handle: WorkspaceHandle) -> Self {
        let had_documents = !handle.read().docs().is_empty();
        let mut view = Self {
            handle,
            documents: Documents::default(),
            explorer: Explorer::default(),
            plugin_tree: PluginTreePanel::default(),
            search: SearchPanel::default(),
            changes: ChangesPanel::default(),
            debug: DebugPanel::default(),
            had_documents,
            was_online: false,
            told_offline: None,
            focused: 0,
            resized: None,
        };
        view.reconcile();
        view
    }

    /// The branch the workspace is on and how many files it changed, for the chat whose
    /// thread works in it; nothing outside a repository.
    pub fn git(&self) -> ShownGit {
        match self.changes.is_repo() {
            true => ShownGit { branch: self.handle.read().branch().map(str::to_string), changed_files: self.changes.count() },
            false => ShownGit::default(),
        }
    }

    /// Follow what changed in the workspace.
    pub fn reconcile(&mut self) {
        self.documents.reconcile(&self.handle);
    }

    /// Whether the workspace can be reached (again) since the last time: what it was asked in
    /// vain before is to be read now.
    pub fn take_reached(&mut self) -> bool {
        let is_online = self.handle.connection() == Connection::Online;
        !std::mem::replace(&mut self.was_online, is_online) && is_online
    }

    /// Why the workspace's machine cannot be reached, unless the user was told so already
    /// since it last could.
    pub fn take_offline_reason(&mut self) -> Option<String> {
        match self.handle.connection() {
            Connection::Offline(reason) if self.told_offline.as_ref() != Some(&reason) => {
                self.told_offline = Some(reason.clone());
                Some(reason)
            }
            Connection::Online => {
                self.told_offline = None;
                None
            }
            Connection::Idle | Connection::Connecting | Connection::Offline(_) => None,
        }
    }

    /// Whether the last document open closed since the last time.
    pub fn take_last_closed(&mut self) -> bool {
        let has_documents = !self.handle.read().docs().is_empty();
        std::mem::replace(&mut self.had_documents, has_documents) && !has_documents
    }

    /// What the workspace asked to have the keyboard since the last time.
    pub fn take_focus_request(&mut self) -> Option<Focus> {
        let (focus, count) = self.handle.read().focus_request();
        (std::mem::replace(&mut self.focused, count) < count).then_some(focus)
    }

    pub fn start_finding(&mut self) {
        self.documents.start_finding(&*self.handle.read());
    }

    pub fn find(&mut self, forward: bool) {
        self.documents.step_find(forward, &*self.handle.read());
    }

    /// The file shown and where its caret is, as language servers are asked about it.
    pub fn caret_for_server(&self) -> Option<(PathBuf, LspPosition)> {
        let state = self.handle.read();
        let document = state.docs().active()?;
        Some((document.path.clone(), self.documents.caret_for_server(&*state)?))
    }

    /// Whether the right panel shows the plugin's tree in place of its tabs.
    fn shows_plugin_tree(&self) -> bool {
        self.handle.read().plugin_tree().is_some()
    }

    pub fn right_key(&mut self, tab: RightPanelTab, key: KeyEvent) -> Option<Action> {
        if self.shows_plugin_tree() {
            return self.plugin_tree.key(key);
        }
        match tab {
            RightPanelTab::Explorer | RightPanelTab::Tests => self.explorer.key(key),
            RightPanelTab::Search => self.search.key(key),
            RightPanelTab::Changes => self.changes.key(key),
        }
    }

    /// Paste `text` into the right panel's search, if it shows one; whether the files are to
    /// be searched for it.
    pub fn paste_right(&mut self, tab: RightPanelTab, text: &str) -> bool {
        if self.shows_plugin_tree() {
            if self.plugin_tree.is_searching {
                self.plugin_tree.search.insert(text);
            }
            return false;
        }
        let is_search = tab == RightPanelTab::Search;
        if is_search {
            self.search.paste(text);
        }
        is_search
    }

    pub fn query_key(&self, key: KeyEvent) -> Option<Action> {
        self.documents.query_key(key, &*self.handle.read())
    }

    pub fn editor_key(&mut self, key: KeyEvent) -> Option<Action> {
        self.documents.key(key, &*self.handle.read())
    }

    /// The terminal whose screen the bottom panel shows.
    fn terminal_shown(&self) -> Option<TerminalId> {
        let state = self.handle.read();
        state.terminal_tabs().active().filter(|_| !state.debug_tab_shown()).map(|tab| tab.id)
    }

    pub fn bottom_key(&mut self, key: KeyEvent) -> Option<Action> {
        let Some(id) = self.terminal_shown() else {
            return self.debug.key(key, self.handle.read().debug_view());
        };
        let mode = terminals::mode_of(&self.handle, id);
        let bytes = terminals::key_bytes(key, mode.contains(TermMode::APP_CURSOR))?;
        Some(Action::send(Command::Terminal { id, action: TerminalAction::Type(bytes) }))
    }

    pub fn paste(&mut self, text: &str) {
        self.documents.paste(text, &*self.handle.read());
    }

    pub fn paste_into_terminal(&self, text: &str) -> Option<Command> {
        Some(Command::Terminal { id: self.terminal_shown()?, action: TerminalAction::Paste(text.to_string()) })
    }

    /// What tells the engine of the user's edits and caret since the last time.
    pub fn news(&mut self) -> Vec<Command> {
        self.documents.news(&*self.handle.read())
    }

    pub fn press_text(&mut self, area: Rect, mouse: MouseEvent, count: u8) -> Option<Action> {
        self.documents.press(area, mouse, count, &*self.handle.read())
    }

    pub fn drag_text(&mut self, area: Rect, mouse: MouseEvent) {
        self.documents.drag(area, mouse, &*self.handle.read());
    }

    pub fn scroll_text(&mut self, rows: isize, at: Position) {
        self.documents.scroll(rows, at, &*self.handle.read());
    }

    pub fn scroll_right(&mut self, tab: RightPanelTab, rows: isize) {
        if self.shows_plugin_tree() {
            return self.plugin_tree.list.scroll(rows);
        }
        match tab {
            RightPanelTab::Explorer | RightPanelTab::Tests => self.explorer.list.scroll(rows),
            RightPanelTab::Search => self.search.list.scroll(rows),
            RightPanelTab::Changes => self.changes.list.scroll(rows),
        }
    }

    pub fn draw_documents(&mut self, painter: &mut Painter, area: Rect, has_keyboard: bool) {
        self.documents.draw(painter, area, has_keyboard, &*self.handle.read());
    }

    pub fn draw_bottom(&mut self, painter: &mut Painter, area: Rect, has_keyboard: bool) {
        let resize = {
            let state = self.handle.read();
            terminals::draw_tabs(painter, Rect { height: 1, ..area }, &*state, has_keyboard);
            let body = Rect { y: area.y + 1, height: area.height.saturating_sub(1), ..area };
            if state.debug_tab_shown() {
                return self.debug.draw(painter, body, has_keyboard, state.debug_view());
            }
            let tabs = state.terminal_tabs();
            let Some(tab) = tabs.active() else {
                painter.text(body.x + 1, body.y, body.width.saturating_sub(2), "No terminal open: Alt+Shift+T opens one", theme::MUTED);
                return;
            };
            if let Some(screen) = state.terminal_screen(tab.id) {
                terminals::draw_screen(painter, body, tab.id, &screen, has_keyboard);
            }
            terminals::resize(tab, body).map(|size| (tab.id, size))
        };
        if let Some((id, size)) = resize.filter(|_| self.resized != resize) {
            drop(self.handle.send(Command::Terminal { id, action: TerminalAction::Resize(size) }));
        }
        self.resized = resize;
    }

    pub fn draw_right(&mut self, painter: &mut Painter, area: Rect, has_keyboard: bool, window: &WindowState) {
        painter.fill(area, theme::SIDEBAR);
        {
            let state = self.handle.read();
            if let Some(tree) = state.plugin_tree() {
                return self.plugin_tree.draw(painter, area, has_keyboard, tree, state.text_runner().is_some());
            }
        }
        // The terminal has no Tests tab: the explorer shows in its place.
        let shown = match window.right_panel_tab() {
            RightPanelTab::Tests => RightPanelTab::Explorer,
            tab => tab,
        };
        let changes = match self.changes.count() {
            0 => " Changes ".to_string(),
            count => format!(" Changes {count} "),
        };
        let mut x = area.x;
        for (label, tab) in [(" Explorer ", RightPanelTab::Explorer), (" Search ", RightPanelTab::Search), (&changes, RightPanelTab::Changes)] {
            let style = match (tab == shown, has_keyboard) {
                (true, true) => Style::new().fg(theme::ACCENT).add_modifier(Modifier::BOLD | Modifier::UNDERLINED),
                (true, false) => Style::new().fg(theme::BRIGHT).add_modifier(Modifier::UNDERLINED),
                (false, _) => Style::new().fg(theme::MUTED),
            };
            x += painter.button(x, area.y, label, style, Action::ShowRightTab(tab));
        }
        let body = Rect { y: area.y + 1, height: area.height.saturating_sub(1), ..area };
        match shown {
            RightPanelTab::Explorer | RightPanelTab::Tests => self.explorer.draw(painter, body, has_keyboard, &*self.handle.read()),
            RightPanelTab::Search => self.search.draw(painter, body, has_keyboard),
            RightPanelTab::Changes => self.changes.draw(painter, body, has_keyboard, window.changes_layout),
        }
    }
}
