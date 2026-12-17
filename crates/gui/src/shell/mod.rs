//! The window root: the Lead panel (the chat leading the work on a machine) and the
//! Projects panel on the left, the Chat panel beside them while it shows a project's
//! chat, and the view of the workspace shown. The engine's [`Ide`] holds the projects; the shell keeps
//! one view per loaded workspace, hands each the engine's events, and asks the questions only
//! a window can (save before closing?).

mod agent_chat;
mod chat;
mod chat_active;
mod chat_choice;
mod chat_folders;
mod chat_panel;
mod close_guard;
mod column;
mod creation;
mod form_dialog;
mod lead_panel;
mod machines;
mod projects;
mod projects_panel;
mod window_tools;

use std::collections::HashMap;
use std::path::PathBuf;
use std::rc::Rc;

use code_code_chat::link::Opener;
use code_code_core::Ide;
use code_code_core::events::{Event, WorkspaceId};
use code_code_core::handle::WorkspaceHandle;
use code_code_core::plugin::Plugins;
use code_code_core::plugin::remote::{Found, Opening};
use code_code_core::runtime::Model;
use code_code_core::workspace::{Command, TerminalAction};
use gpui_kit::*;

pub use chat_panel::ChatPanel;
pub use column::ColumnPanel;
pub use lead_panel::LeadPanel;
pub use projects_panel::ProjectsPanel;

use window_tools::DesktopWindowTools;
use crate::ui::toasts::Toasts;
use crate::updates;
use crate::workspace::{Panels, RemoteCommand, WorkspaceEvent, WorkspaceView};

pub struct Shell {
    ide: Model<Ide>,
    /// The panel of the projects.
    projects: Entity<ProjectsPanel>,
    /// The panel of the Lead shown.
    lead: Entity<LeadPanel>,
    /// The panel of the projects' chats.
    chat: Entity<ChatPanel>,
    /// The view of each loaded workspace.
    views: HashMap<WorkspaceId, Entity<WorkspaceView>>,
    /// The workspace whose view the window shows.
    shown: Option<WorkspaceId>,
    /// The errors shown in the window's bottom right corner.
    toasts: Entity<Toasts>,
    /// The plugins' menu entries that open a project file (`Open Solution...`).
    open_commands: Rc<[Opening]>,
    /// The remote plugins' entries that add a project of another machine.
    remote_commands: Rc<[RemoteCommand]>,
    /// The dialog that adds a project made from a form (a SQL server), while it is open.
    form: Option<creation::OpenForm>,
    /// Where the folder chosen in the palette goes, while a machine's flow that
    /// chooses one runs.
    folder_choice: Option<smol::channel::Sender<PathBuf>>,
}

impl Shell {
    pub fn new(open: Option<PathBuf>, plugins: Plugins, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let open_commands: Rc<[Opening]> = plugins.project_file_openings().into();
        let remote_commands: Rc<[RemoteCommand]> =
            plugins.remotes().iter().map(|plugin| RemoteCommand { kind: plugin.kind(), label: plugin.add_label() }).collect();
        let ide = Ide::new(plugins);
        let port = ide.read().state().borrow().mcp_port();
        let (pages, opened_pages) = smol::channel::unbounded();
        let window_tools = Rc::new(DesktopWindowTools::new(ide.downgrade(), pages));
        let mcp_error = code_code_mcp::serve(&ide, port, Some(window_tools)).err();
        let remote_error = Ide::serve_remotes(&ide, code_code_mcp::agent_tools(&ide)).err().map(|error| format!("{error:#}"));
        let startup_error = mcp_error.into_iter().chain(remote_error).reduce(|first, second| format!("{first}; {second}"));
        let weak = cx.weak_entity();
        let opener = Opener::new(&ide);
        let projects = cx.new(|cx| ProjectsPanel::new(weak.clone(), ide.read().state().clone(), opener.clone(), remote_commands.clone(), window, cx));
        let toasts = cx.new(|_| Toasts::default());
        let lead = cx.new(|_| LeadPanel::new(weak.clone(), ide.clone(), opener.clone(), ide.read().state().clone()));
        let chat = cx.new(|_| ChatPanel::new(weak.clone(), ide.clone(), opener, ide.read().state().clone()));
        let mut this = Self { ide, projects, lead, chat, views: HashMap::new(), shown: None, toasts, open_commands, remote_commands, form: None, folder_choice: None };
        this.listen(window, cx);
        Self::open_pages(opened_pages, cx);
        this.install_close_guard(window, cx);
        cx.observe_global_in::<updates::Updates>(window, |this, window, cx| {
            if updates::take_restart(cx) {
                this.restart_to_update(window, cx);
            }
        })
        .detach();
        let quit = this.ide.clone();
        cx.on_app_quit(move |_, _| {
            quit.update(Ide::shutdown);
            async {}
        })
        .detach();
        let restored = this.ide.update(|ide| ide.restore(open));
        if let Err(error) = restored {
            let title = error.to_string();
            let detail = error.chain().skip(1).map(ToString::to_string).collect::<Vec<_>>().join(": ");
            this.show_error(&title, &detail, cx);
        }
        this.sync(window, cx);
        if let Some(error) = startup_error {
            this.show_error("Agents and other machines cannot connect", &error, cx);
        }
        this
    }

    pub(crate) fn ide(&self) -> &Model<Ide> {
        &self.ide
    }

    /// Open in the browser the pages the window's MCP tools ask for.
    fn open_pages(pages: smol::channel::Receiver<PathBuf>, cx: &mut Context<Self>) {
        cx.spawn(async move |_, cx| {
            while let Ok(page) = pages.recv().await {
                cx.update(|cx| cx.open_with_system(&page));
            }
        })
        .detach();
    }

    /// Hand the engine's events to the views they concern.
    fn listen(&self, window: &mut Window, cx: &mut Context<Self>) {
        let events = self.ide.read().events().subscribe();
        cx.spawn_in(window, async move |this, cx| {
            while let Ok(event) = events.recv().await {
                if this.update_in(cx, |this, window, cx| this.on_event(event, window, cx)).is_err() {
                    break;
                }
            }
        })
        .detach();
    }

    fn on_event(&mut self, event: Event, window: &mut Window, cx: &mut Context<Self>) {
        match event {
            Event::ProjectsChanged => self.sync(window, cx),
            Event::WorkspaceChanged(id) => {
                if let Some(view) = self.views.get(&id).cloned() {
                    view.update(cx, |view, cx| view.reconcile(window, cx));
                }
                // The Projects panel shows whether a project runs or has unsaved files.
                self.projects.update(cx, |_, cx| cx.notify());
            }
            Event::DiskChanged { workspace, structure } => {
                if let Some(view) = self.views.get(&workspace).cloned() {
                    view.update(cx, |view, cx| view.on_disk_changed(structure, cx));
                }
            }
            Event::TerminalChanged { workspace, terminal } => {
                if let Some(view) = self.views.get(&workspace).cloned() {
                    view.update(cx, |view, cx| view.terminal_changed(terminal, cx));
                }
            }
            Event::Error { title, message, .. } => self.show_error(&title, &message, cx),
            Event::OpenUrl(url) => cx.open_url(&url),
            Event::CopyToClipboard(text) => cx.write_to_clipboard(ClipboardItem::new_string(text)),
            Event::Ask(question) => match self.current_view() {
                Some(view) => view.update(cx, |view, cx| view.ask(question, window, cx)),
                None => question.answer(None),
            },
            Event::PasteRequested { workspace, terminal, format } => {
                let text = cx.read_from_clipboard().and_then(|c| c.text()).unwrap_or_default();
                if let Some(workspace) = self.handle_by_id(workspace, cx) {
                    let action = TerminalAction::Write(format(&text).into_bytes());
                    drop(workspace.send(Command::Terminal { id: terminal, action }));
                }
            }
        }
    }

    /// The workspace `id`, as this window holds it: a view's.
    fn handle_by_id(&self, id: WorkspaceId, cx: &App) -> Option<WorkspaceHandle> {
        self.views.get(&id).map(|view| view.read(cx).model().clone())
    }

    /// Bring the views in line with the engine: a view per loaded workspace, the
    /// start page's when no project is shown, and the window's title.
    fn sync(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let current = self.shown_workspace();
        let loaded = self.ide.read().loaded();
        self.views.retain(|id, _| loaded.iter().any(|w| w.id() == *id));
        for workspace in loaded {
            let id = workspace.id();
            if !self.views.contains_key(&id) {
                let panels = Panels { projects: self.projects.clone(), lead: self.lead.clone(), chat: self.chat.clone() };
                let (open_commands, remote_commands) = (self.open_commands.clone(), self.remote_commands.clone());
                let state = self.ide.read().state().clone();
                let view = cx.new(|cx| WorkspaceView::new(workspace, panels, state, open_commands, remote_commands, window, cx));
                cx.subscribe_in(&view, window, Self::on_workspace_event).detach();
                cx.observe(&view, Self::follow_git).detach();
                self.views.insert(id, view);
            }
        }
        let current = current.id();
        self.shown = Some(current);
        for (id, view) in &self.views {
            let shown = *id == current;
            view.update(cx, |view, cx| view.set_shown(shown, window, cx));
        }
        let title = {
            let ide = self.ide.read();
            ide.active().map(|ix| format!("{} - code-code", ide.projects()[ix].name()))
        };
        window.set_window_title(title.as_deref().unwrap_or("code-code"));
        let (lead, machines) = self.lead();
        self.lead.update(cx, |panel, cx| panel.show(lead, &machines, window, cx));
        let (chat, listed) = self.chats();
        let thread = self.ide.update(Ide::take_chat_thread);
        self.chat.update(cx, |panel, cx| panel.show(chat, thread, &listed, window, cx));
        let folders = self.agent_folders();
        self.projects.update(cx, |panel, cx| panel.watch_agents(folders, cx));
        cx.notify();
    }

    /// The workspace to show: the active project's, else the start page's.
    fn shown_workspace(&mut self) -> WorkspaceHandle {
        if let Some(current) = self.ide.read().current() {
            return current;
        }
        let workspace = self.ide.update(Ide::start_workspace);
        WorkspaceHandle::Local { workspace, frontend: self.ide.read().frontend() }
    }

    fn current_view(&self) -> Option<Entity<WorkspaceView>> {
        self.views.get(&self.shown?).cloned()
    }

    fn on_workspace_event(&mut self, view: &Entity<WorkspaceView>, event: &WorkspaceEvent, window: &mut Window, cx: &mut Context<Self>) {
        match event {
            WorkspaceEvent::OpenProject(path) => match self.project_of(view, cx) {
                Some(ix) if self.ide.read().projects()[ix].is_remote() => self.open_beside(ix, path.clone(), window, cx),
                _ => self.open_project(path.clone(), window, cx),
            },
            WorkspaceEvent::CloseProject => {
                if let Some(ix) = self.project_of(view, cx) {
                    self.close_project_at(ix, window, cx);
                }
            }
            WorkspaceEvent::StartRemoteFlow(kind) => self.start_remote_flow(kind, window, cx),
            WorkspaceEvent::AddFound { plugin, found } => {
                let path = match found {
                    Found::Projects(projects) => projects.first().map(|project| project.info.path.clone()).unwrap_or_default(),
                    Found::Machine(_) => PathBuf::new(),
                };
                if let Err(error) = self.ide.update(|ide| ide.add_found(plugin, found.clone())) {
                    self.report_open_error(&path, &error, cx);
                }
                self.sync(window, cx);
            }
            WorkspaceEvent::FolderChosen(folder) => {
                if let Some(choice) = self.folder_choice.take() {
                    let _ = choice.try_send(folder.clone());
                }
            }
            WorkspaceEvent::SetChangesLayout(layout) => self.ide.update(|ide| ide.set_changes_layout(*layout)),
        }
    }


    /// Show `message` under `title` in the window's bottom right corner until dismissed.
    fn show_error(&self, title: &str, message: &str, cx: &mut App) {
        self.toasts.update(cx, |toasts, cx| toasts.show_error(title, message, cx));
    }

}

impl Render for Shell {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        div().relative().size_full().children(self.current_view()).children(self.render_form(cx)).child(self.toasts.clone())
    }
}
