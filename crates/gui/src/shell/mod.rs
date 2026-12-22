//! The window root: the Lead panel (the chat leading the work on a machine) and the
//! Projects panel on the left, the Chat panel beside them while it shows a project's
//! chat, and the view of the workspace shown. The engine's [`Ide`] holds the projects; the shell keeps
//! one view per loaded workspace, hands each the engine's events, and asks the questions only
//! a window can (save before closing?).

mod agent_chat;
mod chat;
mod chat_actions;
mod chat_active;
mod chat_branches;
mod chat_choice;
mod chat_folders;
mod chat_panel;
mod chat_project_picker;
mod close_guard;
mod column;
mod creation;
mod form_dialog;
mod lead_panel;
mod machines;
mod project_keys;
mod projects;
mod projects_panel;
#[cfg(test)]
mod tests;
mod thread_selection;
mod window_tools;

use std::collections::HashMap;
use std::path::PathBuf;
use std::rc::Rc;

use code_code_chat::link::Opener;
use code_code_core::Ide;
use code_code_core::events::{Event, WorkspaceId};
use code_code_core::handle::WorkspaceHandle;
use code_code_core::ide::ProjectRef;
use code_code_core::plugin::Plugins;
use code_code_core::plugin::remote::{Found, Opening};
use code_code_core::runtime::Model;
use code_code_core::workspace::{Command, TerminalAction};
use gpui_kit::*;

pub use chat_panel::ChatPanel;
pub use column::ColumnPanel;
pub use lead_panel::LeadPanel;
pub use project_keys::bind_keys;
pub use projects_panel::ProjectsPanel;

use window_tools::DesktopWindowTools;
use crate::ui::toasts::Toasts;
use crate::updates;
use crate::workspace::{Panels, RemoteCommand, ThreadNotice, WorkspaceEvent, WorkspaceView};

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
    /// The plugins' menu entries that open a project file (`Open .net Solution...`).
    open_commands: Rc<[Opening]>,
    /// The remote plugins' entries that add a project of another machine.
    remote_commands: Rc<[RemoteCommand]>,
    /// Whether the view hidden last held the focus: the view shown takes it once drawn,
    /// unless it holds it already (in a panel the views share).
    focus_left: bool,
    /// The dialog that adds a project made from a form (a SQL server), while it is open.
    form: Option<creation::OpenForm>,
    /// Where the folder chosen in the palette goes, while a machine's flow that
    /// chooses one runs.
    folder_choice: Option<smol::channel::Sender<PathBuf>>,
    /// What shows in place of the editors of the workspace a project shows, while that
    /// project's chat shows a thread whose workspace cannot show (yet).
    notice: Option<(ProjectRef, Rc<ThreadNotice>)>,

}

impl Shell {
    pub fn new(open: Option<PathBuf>, plugins: Plugins, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let ide = Ide::new(plugins);
        let port = ide.read().state().borrow().mcp_port();
        let (pages, opened_pages) = smol::channel::unbounded();
        let window_tools = Rc::new(DesktopWindowTools::new(ide.downgrade(), pages));
        let mcp_error = code_code_mcp::serve(&ide, port, Some(window_tools)).err();
        let remote_error = Ide::serve_remotes(&ide, code_code_mcp::agent_tools(&ide)).err().map(|error| format!("{error:#}"));
        let startup_error = mcp_error.into_iter().chain(remote_error).reduce(|first, second| format!("{first}; {second}"));
        Self::open_pages(opened_pages, cx);
        let this = Self::showing(ide, open, window, cx);
        if let Some(error) = startup_error {
            this.show_error("Agents and other machines cannot connect", &error, cx);
        }
        this
    }

    /// The window of `ide`, which serves neither agents nor other machines: the projects
    /// of the last session, with `open` shown.
    fn showing(ide: Model<Ide>, open: Option<PathBuf>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let (open_commands, remote_commands): (Rc<[Opening]>, Rc<[RemoteCommand]>) = {
            let ide = ide.read();
            let remotes = ide.plugins().remotes().iter().map(|plugin| RemoteCommand { kind: plugin.kind(), label: plugin.add_label() }).collect();
            (ide.plugins().project_file_openings().into(), remotes)
        };
        let weak = cx.weak_entity();
        let opener = Opener::new(&ide);
        let projects = cx.new(|cx| ProjectsPanel::new(weak.clone(), ide.clone(), opener.clone(), ide.read().state().clone(), remote_commands.clone(), window, cx));
        let toasts = cx.new(|_| Toasts::default());
        let lead = cx.new(|_| LeadPanel::new(weak.clone(), ide.clone(), opener.clone(), ide.read().state().clone()));
        let chat = cx.new(|_| ChatPanel::new(weak.clone(), ide.clone(), opener, ide.read().state().clone()));
        let mut this = Self { ide, projects, lead, chat, views: HashMap::new(), shown: None, focus_left: false, toasts, open_commands, remote_commands, form: None, folder_choice: None, notice: None };
        this.listen(window, cx);
        this.keep_focus(window, cx);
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
        this.restore_selection(window, cx);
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

    /// Give the keyboard to the view of the workspace shown whenever what had it is no
    /// longer drawn (its project hidden, its panel closed), or was never drawn: with the
    /// focus nowhere, no key reaches the window's views.
    fn keep_focus(&self, window: &mut Window, cx: &mut Context<Self>) {
        cx.on_focus_lost(window, |this, window, cx| {
            if let Some(view) = this.current_view() {
                window.focus(&view.read(cx).focus_handle(cx), cx);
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
        let before = self.current_view();
        let current = self.shown_workspace();
        let loaded = self.ide.read().loaded();
        self.views.retain(|id, _| loaded.iter().any(|w| w.id() == *id));
        let ids: Vec<WorkspaceId> = loaded.iter().map(WorkspaceHandle::id).collect();
        self.chat.update(cx, |panel, _| panel.keep_git_of(&ids));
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
        let hidden = before.filter(|before| self.current_view().as_ref() != Some(before));
        if hidden.is_some_and(|view| view.read(cx).focus_handle(cx).contains_focused(window, cx)) {
            self.focus_left = true;
        }
        for (id, view) in &self.views {
            let shown = *id == current;
            view.update(cx, |view, cx| view.set_shown(shown, window, cx));
        }
        let selection = self.ide.update(Ide::take_chat_selection);
        if selection.is_some() {
            self.notice = None;
        }
        let title = {
            let ide = self.ide.read();
            ide.active().map(|ix| format!("{} - code-code", ide.projects()[ix].name()))
        };
        window.set_window_title(title.as_deref().unwrap_or("code-code"));
        let (lead, machines) = self.lead();
        self.lead.update(cx, |panel, cx| panel.show(lead, &machines, window, cx));
        let (chat, visible, listed) = self.chats();
        self.chat.update(cx, |panel, cx| panel.show(chat, visible, selection, &listed, window, cx));
        self.show_notice(cx);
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

    /// Once the view shown is drawn, focus it unless it holds the focus already. The
    /// focus was in the view hidden, no longer drawn, and while it is on something not
    /// drawn keys go to the window's root only, past the shell's listeners (Alt with a
    /// number, Alt let go).
    fn focus_shown_once_drawn(&self, window: &mut Window) {
        let Some(shown) = self.current_view() else {
            return;
        };
        window.on_next_frame(move |window, cx| {
            if !shown.read(cx).focus_handle(cx).contains_focused(window, cx) {
                shown.update(cx, |view, cx| view.focus_default(window, cx));
            }
        });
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
            WorkspaceEvent::SetChangesLayout(layout) => {
                self.ide.update(|ide| ide.change_window(|window| window.set_changes_layout(*layout)));
            }
        }
    }


    /// Show `message` under `title` in the window's bottom right corner until dismissed.
    fn show_error(&self, title: &str, message: &str, cx: &mut App) {
        self.toasts.update(cx, |toasts, cx| toasts.show_error(title, message, cx));
    }

}

impl Render for Shell {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if std::mem::take(&mut self.focus_left) {
            self.focus_shown_once_drawn(window);
        }
        self.handle_project_keys(div(), cx).relative().size_full().children(self.current_view()).children(self.render_form(cx)).child(self.toasts.clone())
    }
}
