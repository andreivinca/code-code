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
mod documents;
mod editor_area;
mod explorer;
mod implementations;
mod layout;
mod main_menu;
mod overlays;
mod panel_focus;
mod plugin_tree;
mod plugin_views;
mod query_bar;
mod query_results;
mod run_toolbar;
mod side_panel;
mod status_bar;
mod terminal_panel;
mod terminal_tabs;
mod thread_notice;
mod thread_palette;
mod title_bar;

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::rc::Rc;

use agent_chat_ui::panel::agent::AgentView;
use agent_chat_ui::store::ProjectGit;
use code_code_chat::test_runs::{change_commands_for_user, choose_machine_for_user, delete_copy_for_user, run_for_user};
use code_code_core::Ide;
use code_code_core::events::{DocumentId, TerminalId, WorkspaceId};
use code_code_core::handle::WorkspaceHandle;
use code_code_core::plugin::remote::{Connection, Opening};
use code_code_core::runtime::Model;
use code_code_core::state::{ChangesLayout, SharedState};
use code_code_core::workspace::{Command, Focus, Pending, Reply, TestsAsked};
use gpui_kit::component::input::InputEvent;
use gpui_kit::component::resizable::ResizableState;
use gpui_kit::component::{ActiveTheme as _, h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

pub(crate) use actions::NewChatThread;
pub use actions::bind_keys;
pub use layout::Panels;
pub use thread_notice::{NoticeAction, ThreadNotice};

use crate::panels::changes::{ChangesEvent, ChangesPanel};
use crate::panels::debug::DebugPanel;
use crate::panels::search::{SearchEvent, SearchPanel};
use crate::panels::tests::{TestsEvent, TestsPanel};
use crate::shell::RemoteCommand;
use crate::terminal::TerminalView;
use crate::ui::status_bar::PopupAnchor;
use crate::ui::tabs::StripScroll;
use documents::Editors;
pub(crate) use documents::page_to_open;
use explorer::ExplorerTree;
use layout::ColumnWidth;
use overlays::{OpenPalette, StatusPopup};
use panel_focus::PartsFocus;
use plugin_tree::PluginTreeView;
use plugin_views::PluginViews;
use run_toolbar::ToolbarFit;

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
}

/// What a workspace asks of the shell, which owns the list of projects.
#[derive(Clone)]
pub enum WorkspaceEvent {
    /// Open the solution at this path, or this folder, as a project.
    OpenProject(PathBuf),
    /// Close this workspace's project.
    CloseProject,
    /// Show the notes the agents of this workspace's project share.
    OpenProjectMemory,
    /// Show the settings of the notifications the user's phone gets from this machine.
    OpenPhoneNotifications,
    /// Start the flow that adds a machine of remote plugin `kind`.
    StartRemoteFlow(&'static str),
    /// Make this machine a test machine, or no longer one.
    SetTestMachine(bool),
    /// Lay out the changed files in the window's Changes panels this way.
    SetChangesLayout(ChangesLayout),
}

pub struct WorkspaceView {
    /// The workspace this view shows: this engine's, or a remote project's.
    model: WorkspaceHandle,
    focus: FocusHandle,
    parts_focus: PartsFocus,
    /// How the editor area and the bottom panel share their height.
    center: Entity<ResizableState>,
    /// Whether the window shows this workspace; only then does it take the keyboard.
    shown: bool,
    /// The editors of the open documents.
    editors: Editors,
    /// The views of the terminals.
    terminals: HashMap<TerminalId, Entity<TerminalView>>,
    explorer: ExplorerTree,
    /// The tree the project's plugin shows in place of the explorer (a server's databases).
    plugin_tree: PluginTreeView,
    /// The views the project's plugin shows, in a tab or as a query's results.
    plugin_views: PluginViews,
    doc_tabs_scroll: StripScroll<DocumentId>,
    /// What the title bar measured, to shrink the run target to an icon when the toolbar does not fit.
    toolbar_fit: ToolbarFit,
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
    /// The engine the window shows.
    ide: Model<Ide>,
    /// What the window remembers between sessions: the panels' sizes, the right panel's tab.
    state: SharedState,
    /// The plugins' menu entries that open a project file (`Open .net Solution...`).
    open_commands: Rc<[Opening]>,
    /// The remote plugins' entries that add a project of another machine.
    remote_commands: Rc<[RemoteCommand]>,
    status_details_anchor: PopupAnchor,
    /// The palette across the window while one is open (Go to File).
    palette: Option<OpenPalette>,
    /// The popup a status bar button opened, while it is open (the status message's details).
    status_popup: Option<StatusPopup>,
    search: Entity<SearchPanel>,
    /// Git changes of the solution's repository, shown once the solution is known to be in one.
    changes: Entity<ChangesPanel>,
    tests: Entity<TestsPanel>,
    /// The engine's focus request this view acted on last.
    focus_serial: u64,
    /// The engine's request to show a file in the explorer this view acted on last.
    reveal_serial: u64,
    /// The breakpoints and current statement the editors drew last.
    marks_revision: u64,
    /// Whether the workspace could be reached when last looked at.
    online: bool,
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
        ide: Model<Ide>,
        open_commands: Rc<[Opening]>,
        remote_commands: Rc<[RemoteCommand]>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let state = ide.read().state().clone();
        let (_, reveal_serial) = model.read().reveal_request();
        let online = model.connection() == Connection::Online;
        let search = cx.new(|cx| SearchPanel::new(model.downgrade(), window, cx));
        let search_events = cx.subscribe_in(&search, window, |this, _, event: &SearchEvent, window, cx| match event {
            SearchEvent::OpenAt { path, line, column, len } => {
                let (path, line, column, len) = (path.clone(), *line, *column, *len);
                this.show_editor_area(cx);
                this.send_then(Command::OpenAt { path, line, column }, window, cx, move |this, _, _, cx| this.select_from_cursor(len, cx));
            }
        });
        let debug_panel = cx.new(|cx| DebugPanel::new(model.downgrade(), window, cx));
        let changes = cx.new(|cx| ChangesPanel::new(model.downgrade(), panels.chat.clone(), state.clone(), cx));
        let changes_events = cx.subscribe_in(&changes, window, |this, panel, event: &ChangesEvent, window, cx| match event {
            ChangesEvent::OpenDiff(change) => {
                if let Some(root) = panel.read(cx).root() {
                    this.show_file(Command::OpenDiff { change: change.clone(), root }, window, cx);
                }
            }
            ChangesEvent::Reveal(path) => this.send(Command::RevealInExplorer { path: Some(path.clone()) }, window, cx),
            ChangesEvent::Revert(changes) => this.revert_changes(changes.clone(), window, cx),
            ChangesEvent::LayoutChosen(layout) => cx.emit(WorkspaceEvent::SetChangesLayout(*layout)),
        });
        let tests = cx.new(|cx| TestsPanel::new(model.downgrade(), ide.clone(), cx));
        let tests_events = cx.subscribe_in(&tests, window, |this, _, event: &TestsEvent, window, cx| match event {
            TestsEvent::Open(id, test) => this.show_file(Command::OpenTest { id: *id, test: test.clone() }, window, cx),
            TestsEvent::Stop(id) => this.send(Command::StopTestRun { id: *id }, window, cx),
            TestsEvent::Run(asked) => this.run_tests(asked.clone(), window, cx),
            TestsEvent::ChooseMachine(machine) => this.choose_test_machine(machine.clone(), window, cx),
            TestsEvent::ChangeCommands(change) => this.ask_of_tests(change_commands_for_user(this.ide.clone(), this.model.clone(), change.clone()), window, cx),
            TestsEvent::Find => this.send(Command::FindTests, window, cx),
            TestsEvent::StopFinding => this.send(Command::StopFindingTests, window, cx),
            TestsEvent::DeleteCopy(machine) => this.ask_of_tests(delete_copy_for_user(this.ide.clone(), this.model.clone(), machine.clone()), window, cx),
            TestsEvent::ShowOutput(id) => this.show_file(Command::OpenTestOutput { id: *id }, window, cx),
        });
        let center = cx.new(|_| ResizableState::default());
        // Its badge and tab follow the panel's state.
        let subscriptions = vec![
            search_events,
            changes_events,
            tests_events,
            cx.observe(&changes, |_, _, cx| cx.notify()),
            cx.observe(&tests, |_, _, cx| cx.notify()),
            cx.observe(&center, |_, _, cx| cx.notify()),
            cx.observe(&panels.projects, |this, _, cx| this.redraw_when_shown(cx)),
            cx.observe(&panels.threads, |this, _, cx| this.redraw_when_shown(cx)),
        ];
        let mut this = Self {
            model,
            focus: cx.focus_handle(),
            parts_focus: PartsFocus::new(cx),
            center,
            shown: false,
            editors: Editors::default(),
            terminals: HashMap::new(),
            explorer: ExplorerTree::new(cx),
            plugin_tree: PluginTreeView::new(window, cx),
            plugin_views: PluginViews::default(),
            doc_tabs_scroll: StripScroll::new(),
            toolbar_fit: ToolbarFit::default(),
            terminal_tabs_scroll: StripScroll::new(),
            debug_panel,
            panels,
            ide,
            state,
            open_commands,
            remote_commands,
            agent_tabs: Vec::new(),
            shown_agent: None,
            had_tabs: false,
            status_details_anchor: PopupAnchor::default(),
            palette: None,
            status_popup: None,
            search,
            changes,
            tests,
            focus_serial: 0,
            reveal_serial,
            marks_revision: 0,
            online,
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

    /// Follow what all the views share, which only the one shown draws.
    fn redraw_when_shown(&self, cx: &mut Context<Self>) {
        if self.shown {
            cx.notify();
        }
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
        changes.is_repo().then(|| ProjectGit { branch, changed_files: changes.local_count() })
    }

    /// The port the MCP server listens on, which the status bar and the menu show.
    fn mcp_port(&self) -> u16 {
        self.ide.read().mcp_port()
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

    /// Run the tests the user `asked` for. A failure shows in the status bar.
    fn run_tests(&mut self, asked: TestsAsked, window: &mut Window, cx: &mut Context<Self>) {
        self.ask_of_tests(run_for_user(self.ide.clone(), self.model.clone(), asked), window, cx);
    }

    /// Have the project's tests run on `machine` from now on; the user is told when they cannot.
    fn choose_test_machine(&mut self, machine: Option<String>, window: &mut Window, cx: &mut Context<Self>) {
        self.ask_of_tests(choose_machine_for_user(self.ide.clone(), self.model.clone(), machine), window, cx);
    }

    /// Show what `asked` of the project's tests did, once it did, or tell the user why not.
    fn ask_of_tests(&mut self, asked: impl Future<Output = anyhow::Result<()>> + 'static, window: &mut Window, cx: &mut Context<Self>) {
        cx.spawn_in(window, async move |this, cx| {
            let asked = asked.await;
            let _ = this.update_in(cx, |this, window, cx| match asked {
                Ok(()) => this.reconcile(window, cx),
                Err(error) => this.report(&error),
            });
        })
        .detach();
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
        self.sync_plugin_views(window, cx);
        self.tests.update(cx, |tests, cx| tests.sync(cx));
        self.find_tests_shown(cx);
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
        self.follow_connection(cx);
        cx.notify();
    }

    /// Once the workspace can be reached (again), tell it where the carets are and read
    /// what it was asked in vain before.
    fn follow_connection(&mut self, cx: &mut Context<Self>) {
        let was_online = std::mem::replace(&mut self.online, self.model.connection() == Connection::Online);
        if self.online && !was_online {
            self.editors.send_carets(&self.model, cx);
            self.changes.update(cx, |changes, cx| changes.refresh(cx));
        }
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
                // An image has nothing of its own that takes the keyboard.
                self.parts_focus.editor.focus(window, cx);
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
        let column = self.panels.column(cx);
        let column_width = self.column_width(&column);
        let mut banner = None;
        let main = match column_width {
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
                            .when_some(column_width, |el, width| el.child(self.render_left_column(&column, width)))
                            .children(main),
                    )
                    .children(self.render_column_splitter(column_width, &column)),
            )
            .children(banner)
            .child(self.render_status_bar(cx))
            .children(self.render_status_popup(cx))
            .children(self.render_palette(cx))
    }
}
