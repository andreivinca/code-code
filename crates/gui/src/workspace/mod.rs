//! The main window's content for one workspace: toolbar, editor tabs, Solution
//! Explorer, terminal tabs and status bar.
//!
//! `WorkspaceView` shows one of the engine's workspaces and passes what the user
//! does on to it. The engine says when the workspace changed; the view then
//! reconciles: it makes editors and terminal views for what is new, applies text
//! and carets the engine changed, and gives the keyboard to what it asked for.
//! Each part of the window lives in its own file here.

mod actions;
mod agent_tabs;
mod code_lens;
mod editor_area;
mod editors;
mod explorer_edit;
mod explorer_view;
mod grid_view;
mod image_tab;
mod implementations;
mod markdown_preview;
mod overlays;
mod plugin_tree;
mod query_bar;
mod query_results;
mod remote;
mod side_panel;
mod status_bar;
mod terminal_panel;
mod terminal_tabs;
mod thread_notice;
mod thread_palette;
mod title_bar;
pub(crate) mod web_page;

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::rc::Rc;

use agent_chat_ui::panel::agent::AgentView;
use agent_chat_ui::store::ProjectGit;
use code_code_core::events::{DocumentId, TerminalId, WorkspaceId};
use code_code_core::git::{Change, ChangeKind};
use code_code_core::handle::WorkspaceHandle;
use code_code_core::plugin::remote::{Found, Opening};
use code_code_core::state::{AppState, ChangesLayout, SharedState};
use code_code_core::workspace::{Command, Focus, Pending, Reply};
use gpui_kit::component::input::InputEvent;
use gpui_kit::component::resizable::ResizableState;
use gpui_kit::component::{ActiveTheme as _, h_flex, resizable_panel, v_flex, v_resizable};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

pub(crate) use actions::NewChatThread;
pub use actions::bind_keys;
pub use thread_notice::{NoticeAction, ThreadNotice};

use crate::panels::changes::{ChangesEvent, ChangesPanel};
use crate::panels::debug::DebugPanel;
use crate::panels::search::{SearchEvent, SearchPanel};
use crate::shell::{ChatPanel, ColumnPanel, LeadPanel, ProjectsPanel};
use crate::terminal::TerminalView;
use crate::ui::prompts;
use crate::ui::status_bar::PopupAnchor;
use crate::ui::tabs::StripScroll;
use editors::Editors;
use explorer_view::ExplorerTree;
use grid_view::GridUis;
use overlays::{OpenPalette, StatusPopup};
use plugin_tree::PluginTreeView;

pub use remote::RemoteCommand;
use remote::WaitingFlow;

/// The panels of the left column, which every workspace view shows: the Lead, the
/// Projects panel, then the Chat panel. Each can be hidden.
#[derive(Clone)]
pub struct Panels {
    pub projects: Entity<ProjectsPanel>,
    pub lead: Entity<LeadPanel>,
    pub chat: Entity<ChatPanel>,
}

/// The widths of the panels of the left column that show; `None` for a hidden one.
#[derive(Clone, Copy)]
struct ColumnWidths {
    lead: Option<Pixels>,
    projects: Option<Pixels>,
    chat: Option<Pixels>,
}

impl Panels {
    /// The widths of the visible ones.
    fn widths(&self, cx: &App) -> ColumnWidths {
        let (lead, projects, chat) = (self.lead.read(cx), self.projects.read(cx), self.chat.read(cx));
        ColumnWidths {
            lead: lead.is_visible().then(|| lead.width()),
            projects: projects.is_visible().then(|| projects.width()),
            chat: chat.is_visible().then(|| chat.width()),
        }
    }
}

impl ColumnWidths {
    /// The width of the whole column; `None` while every panel of it is hidden.
    fn total(self) -> Option<Pixels> {
        self.shown().map(|(_, width)| width).reduce(|total, width| total + width)
    }

    /// The panels that show, in their order, with their widths.
    fn shown(self) -> impl Iterator<Item = (ColumnPanel, Pixels)> {
        [(ColumnPanel::Lead, self.lead), (ColumnPanel::Projects, self.projects), (ColumnPanel::Chat, self.chat)]
            .into_iter()
            .filter_map(|(panel, width)| Some((panel, width?)))
    }
}

/// How wide the left column, or one of its panels, is laid out.
#[derive(Clone, Copy)]
enum ColumnWidth {
    /// As wide as its panels, or as the panel was left.
    Panels(Pixels),
    /// All the width the rest leaves: the column while the editor area is hidden, and
    /// its last panel then.
    Fill,
}

impl ColumnWidth {
    /// Size `element`, as wide as the column or the panel, to this.
    fn apply<E: Styled>(self, element: E) -> E {
        match self {
            Self::Panels(width) => element.w(width).flex_none(),
            Self::Fill => element.flex_1().min_w_0(),
        }
    }
}

/// The key context of a workspace's view, for the keys that act on the workspace.
const KEY_CONTEXT: &str = "Workspace";

/// The row of tabs a tab belongs to; a dragged tab moves only within its own.
#[derive(Clone, Copy, PartialEq, Eq)]
struct TabStrip {
    workspace: WorkspaceId,
    kind: TabKind,
}

/// What the tabs of a strip show.
#[derive(Clone, Copy, PartialEq, Eq)]
enum TabKind {
    Documents,
    Terminals,
    Results,
}

/// What a workspace asks of the shell, which owns the list of projects.
pub enum WorkspaceEvent {
    /// Open the solution at this path, or this folder, as a project.
    OpenProject(PathBuf),
    /// Close this workspace's project.
    CloseProject,
    /// Start the flow that adds a machine of remote plugin `kind`.
    StartRemoteFlow(&'static str),
    /// Add what a remote plugin's flow found: a machine, or projects of one.
    AddFound { plugin: &'static str, found: Found },
    /// The folder the user chose in a remote plugin's flow that chooses one.
    FolderChosen(PathBuf),
    /// Lay out the changed files in the window's Changes panels this way.
    SetChangesLayout(ChangesLayout),
}

pub struct WorkspaceView {
    /// The workspace this view shows: this engine's, or a remote project's.
    model: WorkspaceHandle,
    focus: FocusHandle,
    /// Whether the window shows this workspace; only then does it take the keyboard.
    shown: bool,
    /// The editors of the open documents.
    editors: Editors,
    /// The views of the terminals.
    terminals: HashMap<TerminalId, Entity<TerminalView>>,
    explorer: ExplorerTree,
    /// The tree the project's plugin shows in place of the explorer (a server's databases).
    plugin_tree: PluginTreeView,
    /// What the window keeps of the plugin's grids: the cell selected, the cell typed in.
    grids: GridUis,
    /// The contexts the plugin runs documents in (the databases), once asked for.
    contexts: Option<Vec<String>>,
    doc_tabs_scroll: StripScroll<DocumentId>,
    /// What the title bar measured, to shrink the run target to an icon when the toolbar does not fit.
    toolbar_fit: title_bar::ToolbarFit,
    terminal_tabs_scroll: StripScroll<TerminalId>,
    /// Call stack, locals and watches of the paused app.
    debug_panel: Entity<DebugPanel>,
    /// The chats' subagents shown as tabs of the editor area, after its documents.
    agent_tabs: Vec<Entity<AgentView>>,
    /// The subagent tab shown in place of the document the workspace selected; `None`
    /// while that one shows.
    shown_agent: Option<usize>,
    /// Whether a document or subagent tab was open when the tabs were last looked at, to
    /// tell when the last one closes.
    had_tabs: bool,
    /// The panels of the left column.
    panels: Panels,
    /// What the window remembers between sessions: the panels' sizes, the right panel's tab.
    state: SharedState,
    /// The plugins' menu entries that open a project file (`Open .net Solution...`).
    open_commands: Rc<[Opening]>,
    /// The remote plugins' entries that add a project of another machine.
    remote_commands: Rc<[RemoteCommand]>,
    status_details_anchor: PopupAnchor,
    /// The palette across the window while one is open (Go to File).
    palette: Option<OpenPalette>,
    /// The remote plugin's flow waiting for its next step in the palette, while one is.
    waiting_flow: Option<WaitingFlow>,
    /// The popup a status bar button opened, while it is open (the status message's details).
    status_popup: Option<StatusPopup>,
    search: Entity<SearchPanel>,
    /// Git changes of the solution's repository, shown once the solution is known to be in one.
    changes: Entity<ChangesPanel>,
    /// The engine's focus request this view acted on last.
    focus_serial: u64,
    /// The engine's request to show a file in the explorer this view acted on last.
    reveal_serial: u64,
    /// The breakpoints and current statement the editors drew last.
    marks_revision: u64,
    /// What shows in place of the editors, terminals and side panel while the
    /// project's chat shows a thread whose workspace cannot show.
    notice: Option<Rc<ThreadNotice>>,
    _subscriptions: Vec<Subscription>,
}

impl EventEmitter<WorkspaceEvent> for WorkspaceView {}

impl WorkspaceView {
    pub fn new(
        model: WorkspaceHandle,
        panels: Panels,
        state: SharedState,
        open_commands: Rc<[Opening]>,
        remote_commands: Rc<[RemoteCommand]>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let (_, reveal_serial) = model.read().reveal_request();
        let search = cx.new(|cx| SearchPanel::new(model.downgrade(), window, cx));
        let search_events = cx.subscribe_in(&search, window, |this, _, event: &SearchEvent, window, cx| match event {
            SearchEvent::OpenAt { path, line, column, len } => {
                let (path, line, column, len) = (path.clone(), *line, *column, *len);
                this.show_editor_area(cx);
                this.send_then(Command::OpenAt { path, line, column }, window, cx, move |this, _, _, cx| this.select_from_cursor(len, cx));
            }
        });
        let debug_panel = cx.new(|cx| DebugPanel::new(model.downgrade(), window, cx));
        let changes = cx.new(|cx| ChangesPanel::new(model.downgrade(), state.clone(), cx));
        let changes_events = cx.subscribe_in(&changes, window, |this, panel, event: &ChangesEvent, window, cx| match event {
            ChangesEvent::OpenDiff(change) => {
                if let Some(root) = panel.read(cx).root() {
                    this.show_file(Command::OpenDiff { change: change.clone(), root }, window, cx);
                }
            }
            ChangesEvent::Revert(changes) => this.revert_changes(changes.clone(), window, cx),
            ChangesEvent::LayoutChosen(layout) => cx.emit(WorkspaceEvent::SetChangesLayout(*layout)),
        });
        // Its badge and tab follow the panel's state.
        let subscriptions = vec![
            search_events,
            changes_events,
            cx.observe(&changes, |_, _, cx| cx.notify()),
            cx.observe(&panels.projects, |this, _, cx| {
                if this.shown {
                    cx.notify();
                }
            }),
        ];
        let mut this = Self {
            model,
            focus: cx.focus_handle(),
            shown: false,
            editors: Editors::default(),
            terminals: HashMap::new(),
            explorer: ExplorerTree::new(cx),
            plugin_tree: PluginTreeView::new(window, cx),
            grids: GridUis::default(),
            contexts: None,
            doc_tabs_scroll: StripScroll::new(),
            toolbar_fit: title_bar::ToolbarFit::default(),
            terminal_tabs_scroll: StripScroll::new(),
            debug_panel,
            panels,
            state,
            open_commands,
            remote_commands,
            agent_tabs: Vec::new(),
            shown_agent: None,
            had_tabs: false,
            status_details_anchor: PopupAnchor::default(),
            palette: None,
            waiting_flow: None,
            status_popup: None,
            search,
            changes,
            focus_serial: 0,
            reveal_serial,
            marks_revision: 0,
            notice: None,
            _subscriptions: subscriptions,
        };
        let tree_search = cx.subscribe_in(this.plugin_tree.search(), window, |this, _, event: &InputEvent, window, cx| {
            if matches!(event, InputEvent::Change) {
                this.sync_plugin_tree(window, cx);
                cx.notify();
            }
        });
        this._subscriptions.push(tree_search);
        this.reconcile(window, cx);
        this
    }

    /// The workspace this view shows.
    pub fn model(&self) -> &WorkspaceHandle {
        &self.model
    }

    /// The project's branch and how many files its repository has changed, as the
    /// Changes panel read them last; `None` while it is in no repository.
    pub fn git(&self, cx: &App) -> Option<ProjectGit> {
        let changes = self.changes.read(cx);
        let branch = self.model.read().branch().map(str::to_string);
        changes.is_repo().then(|| ProjectGit { branch, changed_files: changes.count() })
    }

    /// The port the MCP server listens on, which the status bar and the menu show.
    fn mcp_port(&self) -> u16 {
        self.state.borrow().mcp_port()
    }

    /// Open the file at `path` for the user, with the keyboard in it.
    pub fn open_file(&mut self, path: PathBuf, window: &mut Window, cx: &mut Context<Self>) {
        self.show_file(Command::OpenFile { path, focus: true }, window, cx);
    }

    /// Pass on `command`, which shows the user a file, showing the editor area for it at
    /// once rather than when the workspace answers (a remote one answers later).
    fn show_file(&mut self, command: Command, window: &mut Window, cx: &mut Context<Self>) {
        self.show_editor_area(cx);
        self.leave_agent_tab(cx);
        self.send(command, window, cx);
    }

    /// Pass `command` on to the workspace, then show at once what it changed (a remote
    /// workspace shows it when its changes arrive). A failure shows in the status bar.
    fn send(&mut self, command: Command, window: &mut Window, cx: &mut Context<Self>) {
        self.send_then(command, window, cx, |_, _, _, _| {});
    }

    /// Like [`Self::send`], then run `then` with the answer once it comes.
    fn send_then(
        &mut self,
        command: Command,
        window: &mut Window,
        cx: &mut Context<Self>,
        then: impl FnOnce(&mut Self, Reply, &mut Window, &mut Context<Self>) + 'static,
    ) {
        let pending = self.model.send(command);
        self.reconcile(window, cx);
        self.answer_then(pending, window, cx, then);
    }

    /// Run `then` with the answer `pending` brings once it comes; a failure shows in the status bar.
    fn answer_then(
        &mut self,
        pending: Pending,
        window: &mut Window,
        cx: &mut Context<Self>,
        then: impl FnOnce(&mut Self, Reply, &mut Window, &mut Context<Self>) + 'static,
    ) {
        cx.spawn_in(window, async move |this, cx| {
            let reply = pending.await;
            let _ = this.update_in(cx, |this, window, cx| match reply {
                Ok(reply) => then(this, reply, window, cx),
                Err(error) => this.report(&error),
            });
        })
        .detach();
    }

    /// Revert `changes` once the user says so, then read the changes again.
    fn revert_changes(&mut self, changes: Vec<Change>, window: &mut Window, cx: &mut Context<Self>) {
        let name = match changes.as_slice() {
            [change] => format!("'{}'", change.rel.rsplit('/').next().unwrap_or(&change.rel)),
            changes => format!("{} files", changes.len()),
        };
        let deletes = changes.iter().any(|change| matches!(change.kind, ChangeKind::Added | ChangeKind::Untracked | ChangeKind::Renamed));
        let answer = prompts::confirm_revert(&name, deletes, window, cx);
        cx.spawn_in(window, async move |this, cx| {
            if !answer.await {
                return;
            }
            let _ = this.update_in(cx, |this, window, cx| {
                this.send_then(Command::RevertGitChanges { changes }, window, cx, |this, _, _, cx| {
                    this.changes.update(cx, |changes, cx| changes.refresh(cx));
                });
            });
        })
        .detach();
    }

    /// Say in the status bar why something failed.
    fn report(&self, error: &anyhow::Error) {
        drop(self.model.send(Command::SetStatus { status: format!("{error:#}") }));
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
        self.refresh_code_lens(cx);
        self.sync_terminals(cx);
        self.sync_explorer(cx);
        self.sync_plugin_tree(window, cx);
        let targets = self.view_targets();
        self.grids.sync(&targets, cx);
        self.sync_contexts(window, cx);
        let marks_revision = self.model.read().marks_revision();
        if marks_revision != self.marks_revision {
            self.marks_revision = marks_revision;
            self.editors.redraw(cx);
        }
        self.follow_active_tabs();
        self.track_open_tabs(cx);
        let (focus, serial) = self.model.read().focus_request();
        if serial != self.focus_serial {
            self.focus_serial = serial;
            if self.shown {
                self.apply_focus(focus, window, cx);
            }
        }
        let (reveal, serial) = {
            let workspace = self.model.read();
            let (path, serial) = workspace.reveal_request();
            (path.map(Path::to_path_buf), serial)
        };
        if serial != self.reveal_serial {
            self.reveal_serial = serial;
            if let Some(path) = reveal {
                self.reveal_in_explorer(&path, window, cx);
            }
        }
        self.debug_panel.update(cx, |_, cx| cx.notify());
        cx.notify();
    }

    /// Bring the active document's tab and the active terminal's tab into view when they change.
    fn follow_active_tabs(&mut self) {
        let workspace = self.model.read();
        let docs = workspace.docs();
        self.doc_tabs_scroll.follow(docs.active().map(|doc| doc.id()).zip(docs.active_index()));
        // The Debug tab, while debugging, comes before the terminals' tabs.
        let before = usize::from(workspace.is_debugging());
        let terminals = workspace.terminal_tabs();
        let active = terminals.active().filter(|_| !workspace.debug_tab_shown());
        self.terminal_tabs_scroll.follow(active.map(|tab| tab.id).zip(terminals.active_index().map(|ix| before + ix)));
    }

    /// A view for each new terminal; the views of closed ones go.
    fn sync_terminals(&mut self, cx: &mut Context<Self>) {
        let tabs = self.model.read().terminal_tabs();
        self.terminals.retain(|id, _| tabs.iter().any(|tab| tab.id == *id));
        for tab in tabs.iter() {
            if !self.terminals.contains_key(&tab.id) {
                let weak = self.model.downgrade();
                let view = cx.new(|cx| TerminalView::new(weak, tab, cx));
                self.terminals.insert(tab.id, view);
            }
        }
    }

    /// Terminal `id` has new output, or its process ended.
    pub fn terminal_changed(&mut self, id: TerminalId, cx: &mut Context<Self>) {
        if let Some(view) = self.terminals.get(&id) {
            view.update(cx, |_, cx| cx.notify());
        }
    }

    /// Files changed on disk: the Changes panel looks again, and so does the search.
    pub fn on_disk_changed(&mut self, structure: bool, cx: &mut Context<Self>) {
        self.changes.update(cx, |c, cx| c.refresh(cx));
        if !structure {
            // A rescan hands the search new files and searches again by itself.
            self.search.update(cx, |s, cx| s.refresh(cx));
        }
    }

    /// Give the keyboard to what the engine asked for.
    fn apply_focus(&mut self, focus: Focus, window: &mut Window, cx: &mut Context<Self>) {
        match focus {
            Focus::Default => self.focus_default(window, cx),
            Focus::Document(id) => {
                self.show_editor_area(cx);
                self.leave_agent_tab(cx);
                self.editors.focus(id, window, cx);
            }
            Focus::Terminal(id) => {
                self.show_editor_area(cx);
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

    /// What a resizable group calls after a drag: `remember` keeps the size of its second
    /// panel (the bottom panel's height), saved with the next state write.
    fn remember_size(&self, remember: impl Fn(&mut AppState, f32) + 'static) -> impl Fn(&Entity<ResizableState>, &mut Window, &mut App) + 'static {
        let state = self.state.clone();
        move |group, _, cx| {
            if let Some(size) = group.read(cx).sizes().get(1).filter(|size| **size > px(0.)) {
                remember(&mut state.borrow_mut(), f32::from(*size));
            }
        }
    }

    /// Opening and closing projects is the shell's job; it hears about this once
    /// the workspace's own update is over.
    fn open_project(&self, path: PathBuf, cx: &mut Context<Self>) {
        cx.emit(WorkspaceEvent::OpenProject(path));
    }

    /// How wide the left column is: as its panels, or all the width the right panel
    /// leaves while the editor area is hidden; `None` while every panel of it is hidden.
    fn column_width(&self, widths: ColumnWidths) -> Option<ColumnWidth> {
        let total = widths.total()?;
        Some(if self.editor_area_visible() {
            ColumnWidth::Panels(total)
        } else {
            ColumnWidth::Fill
        })
    }

    /// Size `element`, the part of the title bar or the status bar right of the left
    /// column that is `column` wide: the rest of the bar, or, beside a column that fills
    /// the window, as wide as the right panel under it.
    fn size_beside_column<E: Styled>(&self, column: Option<ColumnWidth>, element: E) -> E {
        match column {
            Some(ColumnWidth::Fill) if self.right_panel_visible() => element.w(self.right_panel_width()).flex_none(),
            Some(ColumnWidth::Fill) => element.flex_none(),
            _ => element.flex_1().min_w_0(),
        }
    }

    /// The left column: one panel holding the Lead, the Projects panel and the Chat
    /// panel that show, side by side, under one part of the title bar and over one part
    /// of the status bar. When it is to `Fill`, its last panel takes the width the
    /// others leave.
    fn render_left_column(&self, widths: ColumnWidths, width: ColumnWidth) -> Div {
        let shown: Vec<(ColumnPanel, Pixels)> = widths.shown().collect();
        let last = shown.len().saturating_sub(1);
        let panels = shown.iter().enumerate().map(|(ix, &(panel, panel_width))| {
            let slot = match width {
                ColumnWidth::Fill if ix == last => ColumnWidth::Fill,
                _ => ColumnWidth::Panels(panel_width),
            };
            // The splitter on the edge before it, which the column's last panel has
            // at its own edge: `render_column_splitter`.
            let before = ix.checked_sub(1).map(|previous| shown[previous].0.splitter());
            slot.apply(div().relative().h_full()).child(self.panel_view(panel)).children(before)
        });
        width.apply(h_flex().h_full()).children(panels)
    }

    /// The view of the column's panel `panel`.
    fn panel_view(&self, panel: ColumnPanel) -> AnyView {
        match panel {
            ColumnPanel::Lead => self.panels.lead.clone().into(),
            ColumnPanel::Projects => self.panels.projects.clone().into(),
            ColumnPanel::Chat => self.panels.chat.clone().into(),
        }
    }

    /// Right of the left column: the editor area over the bottom panel, and the right
    /// panel beside them as wide as it was left, whatever the window's width, as the
    /// left column's panels are; narrower only once the editor area has no width left,
    /// so it stays in the window, its splitter on its edge. While the editor area is
    /// hidden, the right panel takes all the width.
    fn render_main(&self, show_terminal: bool, cx: &mut Context<Self>) -> Div {
        let editor_visible = self.editor_area_visible();
        let right_visible = self.right_panel_visible();
        let center = editor_visible.then(|| {
            let bottom_height = self.state.borrow().window.bottom_panel_height.map_or(px(240.), px);
            let center = v_resizable("center")
                .on_resize(self.remember_size(|state, height| state.window.bottom_panel_height = Some(height)))
                .child(resizable_panel().child(self.render_editor_area(cx)))
                .child(resizable_panel().size(bottom_height).visible(show_terminal).child(self.render_terminal_panel(cx)));
            div().flex_1().min_w_0().h_full().child(center)
        });
        let right = right_visible.then(|| match editor_visible {
            true => {
                let splitter = div().absolute().top_0().bottom_0().left_0().w_0().child(side_panel::right_panel_splitter());
                self.render_sized_right_panel(cx).flex_shrink(1.).min_w(side_panel::RIGHT_PANEL_WIDTHS.start).child(splitter).into_any_element()
            }
            false => div().flex_1().min_w_0().h_full().child(self.render_right_panel(cx)).into_any_element(),
        });
        h_flex().flex_1().min_w_0().h_full().children(center).children(right)
    }

    /// The splitter on the left column's edge, from the top of the window to the status
    /// bar, over the title bar and the panels: it resizes the column's last panel, or,
    /// while the column fills the window, the right panel beside it. `None` with nothing
    /// beside the column.
    fn render_column_splitter(&self, column: Option<ColumnWidth>, widths: ColumnWidths) -> Option<Div> {
        let edge = div().absolute().top_0().bottom_0().w_0();
        match column? {
            ColumnWidth::Panels(total) => {
                let (last, _) = widths.shown().last()?;
                Some(edge.left(total).child(last.splitter()))
            }
            ColumnWidth::Fill if self.right_panel_visible() => Some(edge.right(self.right_panel_width()).child(side_panel::right_panel_splitter())),
            ColumnWidth::Fill => None,
        }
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
        let widths = self.panels.widths(cx);
        let column = self.column_width(widths);
        let mut banner = None;
        let main = match column {
            Some(ColumnWidth::Fill) if self.right_panel_visible() => Some(self.render_sized_right_panel(cx).into_any_element()),
            Some(ColumnWidth::Fill) => {
                banner = self.notice.as_ref().map(|notice| notice.banner(cx));
                None
            }
            _ => Some(match &self.notice {
                Some(notice) => notice.panel(cx).flex_1().into_any_element(),
                None => self.render_main(show_terminal, cx).into_any_element(),
            }),
        };
        let root = v_flex().relative().size_full().key_context(KEY_CONTEXT).track_focus(&self.focus).bg(background).text_color(foreground);
        self.handle_actions(root, cx)
            .child(
                v_flex()
                    .relative()
                    .flex_1()
                    .min_h_0()
                    .child(self.render_title_bar(cx))
                    .child(
                        h_flex()
                            .flex_1()
                            .min_h_0()
                            .when_some(column, |el, width| el.child(self.render_left_column(widths, width)))
                            .children(main),
                    )
                    .children(self.render_column_splitter(column, widths)),
            )
            .children(banner)
            .child(self.render_status_bar(cx))
            .children(self.render_status_popup(cx))
            .children(self.render_palette(cx))
    }
}
