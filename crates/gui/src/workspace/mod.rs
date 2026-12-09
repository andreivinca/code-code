//! The main window's content for one workspace: toolbar, editor tabs, Solution
//! Explorer, terminal tabs and status bar.
//!
//! `WorkspaceView` shows one of the engine's workspaces and passes what the user
//! does on to it. The engine says when the workspace changed; the view then
//! reconciles: it makes editors and terminal views for what is new, applies text
//! and carets the engine changed, and gives the keyboard to what it asked for.
//! Each part of the window lives in its own file here.

mod actions;
mod branch;
mod editor_area;
mod editors;
mod explorer_edit;
mod explorer_view;
mod overlays;
mod side_panel;
mod status_bar;
mod terminal_panel;
mod title_bar;

use std::collections::HashMap;
use std::path::PathBuf;
use std::rc::Rc;

use code_code_core::events::{DocumentId, TerminalId};
use code_code_core::runtime::Model;
use code_code_core::workspace::{Focus, Workspace};
use gpui_kit::component::{ActiveTheme as _, h_flex, h_resizable, resizable_panel, v_flex, v_resizable};
use gpui_kit::*;

pub use actions::bind_keys;

use crate::panels::changes::{ChangesEvent, ChangesPanel};
use crate::panels::debug::DebugPanel;
use crate::panels::search::{SearchEvent, SearchPanel};
use crate::shell::ProjectsPanel;
use crate::terminal::TerminalView;
use crate::ui::status_bar::PopupAnchor;
use editors::Editors;
use explorer_view::ExplorerTree;
use overlays::{OpenPalette, StatusPopup};
use side_panel::RightTab;

/// What a workspace asks of the shell, which owns the list of projects.
pub enum WorkspaceEvent {
    /// Open the solution at this path, or this folder, as a project.
    OpenProject(PathBuf),
    /// Close this workspace's project.
    CloseProject,
}

pub struct WorkspaceView {
    /// The engine's workspace this view shows.
    model: Model<Workspace>,
    focus: FocusHandle,
    /// Whether the window shows this workspace; only then does it take the keyboard.
    shown: bool,
    /// The editors of the open documents.
    editors: Editors,
    /// The views of the terminals.
    terminals: HashMap<TerminalId, Entity<TerminalView>>,
    explorer: ExplorerTree,
    doc_tabs_scroll: ScrollHandle,
    /// The document whose tab the tab strip scrolled to last.
    active_document: Option<DocumentId>,
    /// Call stack, locals and watches of the paused app.
    debug_panel: Entity<DebugPanel>,
    projects_panel: Entity<ProjectsPanel>,
    /// The port the MCP server listens on, which the status bar and the menu show.
    mcp_port: u16,
    /// The plugins' menu entries that open a project file (`Open Solution...`).
    open_commands: Rc<[&'static str]>,
    /// Where the branch button is, for the picker that opens above it.
    branch_anchor: PopupAnchor,
    status_details_anchor: PopupAnchor,
    /// The palette across the window while one is open (Go to File).
    palette: Option<OpenPalette>,
    /// The popup a status bar button opened, while it is open (the branch picker).
    status_popup: Option<StatusPopup>,
    right_tab: RightTab,
    search: Entity<SearchPanel>,
    /// Git changes of the solution's repository (created with the solution).
    changes: Option<(Entity<ChangesPanel>, Subscription)>,
    /// The engine's focus request this view acted on last.
    focus_serial: u64,
    /// The breakpoints and current statement the editors drew last.
    marks_revision: u64,
    _subscriptions: Vec<Subscription>,
}

impl EventEmitter<WorkspaceEvent> for WorkspaceView {}

impl WorkspaceView {
    pub fn new(
        model: Model<Workspace>,
        projects_panel: Entity<ProjectsPanel>,
        mcp_port: u16,
        open_commands: Rc<[&'static str]>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let dir = model.read().project().map(|p| p.dir().to_path_buf());
        let search = cx.new(|cx| SearchPanel::new(dir.clone().unwrap_or_default(), window, cx));
        let search_events = cx.subscribe_in(&search, window, |this, _, event: &SearchEvent, window, cx| match event {
            SearchEvent::OpenAt(path, line, column, len) => {
                this.update_model(|w| w.open_at(path, *line, *column), window, cx);
                this.select_from_cursor(*len, cx);
            }
        });
        let debug_panel = cx.new(|cx| DebugPanel::new(model.downgrade(), window, cx));
        let mut subscriptions = vec![search_events];
        let changes = dir.map(|dir| {
            let changes = cx.new(|cx| ChangesPanel::new(dir, cx));
            let changes_events = cx.subscribe_in(&changes, window, |this, panel, event: &ChangesEvent, window, cx| match event {
                ChangesEvent::OpenDiff(change) => {
                    if let Some(root) = panel.read(cx).root() {
                        this.update_model(|w| w.open_diff(change.clone(), root), window, cx);
                    }
                }
            });
            // Its badge and tab follow the panel's state.
            subscriptions.push(cx.observe(&changes, |_, _, cx| cx.notify()));
            (changes, changes_events)
        });
        let mut this = Self {
            model,
            focus: cx.focus_handle(),
            shown: false,
            editors: Editors::default(),
            terminals: HashMap::new(),
            explorer: ExplorerTree::new(cx),
            doc_tabs_scroll: ScrollHandle::new(),
            active_document: None,
            debug_panel,
            projects_panel,
            mcp_port,
            open_commands,
            branch_anchor: PopupAnchor::default(),
            status_details_anchor: PopupAnchor::default(),
            palette: None,
            status_popup: None,
            right_tab: RightTab::Explorer,
            search,
            changes,
            focus_serial: 0,
            marks_revision: 0,
            _subscriptions: subscriptions,
        };
        this.reconcile(window, cx);
        this
    }

    /// The engine's workspace this view shows.
    pub fn model(&self) -> &Model<Workspace> {
        &self.model
    }

    /// Change the workspace, then show what changed at once.
    fn update_model<R>(&mut self, update: impl FnOnce(&mut Workspace) -> R, window: &mut Window, cx: &mut Context<Self>) -> R {
        let result = self.model.update(update);
        self.reconcile(window, cx);
        result
    }

    /// The window shows this workspace (or another one); shown, it takes the keyboard
    /// as the engine last asked.
    pub fn set_shown(&mut self, shown: bool, window: &mut Window, cx: &mut Context<Self>) {
        self.shown = shown;
        if shown {
            self.reconcile(window, cx);
        }
    }

    /// Bring the view in line with the workspace after it changed.
    pub fn reconcile(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.editors.sync(&self.model, window, cx);
        self.sync_terminals(cx);
        self.sync_explorer(cx);
        let marks_revision = self.model.read().marks_revision();
        if marks_revision != self.marks_revision {
            self.marks_revision = marks_revision;
            self.editors.redraw(cx);
        }
        let active = self.model.read().docs().active().map(|doc| doc.id());
        if active != self.active_document {
            self.active_document = active;
            if let Some(ix) = self.model.read().docs().active_index() {
                self.doc_tabs_scroll.scroll_to_item(ix);
            }
        }
        let (focus, serial) = self.model.read().focus_request();
        if serial != self.focus_serial {
            self.focus_serial = serial;
            if self.shown {
                self.apply_focus(focus, window, cx);
            }
        }
        self.debug_panel.update(cx, |_, cx| cx.notify());
        cx.notify();
    }

    /// A view for each new terminal; the views of closed ones go.
    fn sync_terminals(&mut self, cx: &mut Context<Self>) {
        let workspace = self.model.read();
        self.terminals.retain(|id, _| workspace.terminal(*id).is_some());
        for terminal in workspace.terminals().iter() {
            if !self.terminals.contains_key(&terminal.id()) {
                let weak = self.model.downgrade();
                let view = cx.new(|cx| TerminalView::new(weak, terminal, cx));
                self.terminals.insert(terminal.id(), view);
            }
        }
    }

    /// Terminal `id` has new output, or its process ended.
    pub fn terminal_changed(&mut self, id: TerminalId, cx: &mut Context<Self>) {
        if let Some(view) = self.terminals.get(&id) {
            view.update(cx, |_, cx| cx.notify());
        }
        cx.notify();
    }

    /// Files changed on disk: the Changes panel looks again, and so does the search.
    pub fn on_disk_changed(&mut self, structure: bool, cx: &mut Context<Self>) {
        if let Some((changes, _)) = &self.changes {
            changes.update(cx, |c, cx| c.refresh(cx));
        }
        if !structure {
            // A rescan hands the search new files and searches again by itself.
            self.search.update(cx, |s, cx| s.refresh(cx));
        }
    }

    /// Give the keyboard to what the engine asked for.
    fn apply_focus(&mut self, focus: Focus, window: &mut Window, cx: &mut Context<Self>) {
        match focus {
            Focus::Default => self.focus_default(window, cx),
            Focus::Document(id) => self.editors.focus(id, window, cx),
            Focus::Terminal(id) => {
                if let Some(view) = self.terminals.get(&id) {
                    let handle = view.read(cx).focus_handle(cx);
                    handle.focus(window, cx);
                }
            }
            Focus::Workspace => self.focus.focus(window, cx),
        }
    }

    /// Focus the active document, or the workspace itself so its key bindings work.
    pub fn focus_default(&self, window: &mut Window, cx: &mut Context<Self>) {
        let active = self.model.read().docs().active().map(|doc| doc.id());
        match active.and_then(|id| self.editors.editor(id)) {
            Some(editor) => editor.update(cx, |e, cx| e.focus(window, cx)),
            None => self.focus.focus(window, cx),
        }
    }

    /// Opening and closing projects is the shell's job; it hears about this once
    /// the workspace's own update is over.
    fn open_project(&self, path: PathBuf, cx: &mut Context<Self>) {
        cx.emit(WorkspaceEvent::OpenProject(path));
    }
}

impl Focusable for WorkspaceView {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl Render for WorkspaceView {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let (background, foreground) = (cx.theme().background, cx.theme().foreground);
        let show_terminal = self.model.read().bottom_panel_visible();
        let center = v_resizable("center")
            .child(resizable_panel().child(self.render_editor_area(cx)))
            .child(resizable_panel().size(px(240.)).visible(show_terminal).child(self.render_terminal_panel(cx)));
        let root = v_flex().relative().size_full().key_context("Workspace").track_focus(&self.focus).bg(background).text_color(foreground);
        Self::handle_actions(root, cx)
            .child(self.render_title_bar(cx))
            .child(
                h_flex()
                    .flex_1()
                    .min_h_0()
                    .child(self.projects_panel.clone())
                    .child(
                        div().flex_1().min_w_0().h_full().child(
                            h_resizable("main")
                                .child(resizable_panel().child(center))
                                .child(resizable_panel().size(px(340.)).size_range(px(180.)..px(900.)).child(self.render_right_panel(cx))),
                        ),
                    ),
            )
            .child(self.render_status_bar(cx))
            .children(self.render_status_popup(cx))
            .children(self.render_palette(cx))
    }
}
