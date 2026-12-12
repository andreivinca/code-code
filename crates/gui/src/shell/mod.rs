//! The window root: the Lead panel and the Projects panel on the left, and the view of the workspace shown. The engine's [`Ide`] holds the projects; the shell keeps one view per
//! loaded workspace, hands each the engine's events, and asks the questions only
//! a window can (save before closing?).

mod lead_panel;
mod projects_panel;
mod window_tools;

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::rc::Rc;

use code_code_core::Ide;
use code_code_core::events::{Event, WorkspaceId};
use code_code_core::handle::WorkspaceHandle;
use code_code_core::plugin::Plugins;
use code_code_core::plugin::remote::{Flow, Found, Opening};
use code_code_core::runtime::Model;
use code_code_core::workspace::{Command, TerminalAction};
use gpui_kit::*;

pub use lead_panel::LeadPanel;
pub use projects_panel::ProjectsPanel;

use crate::ui::prompts::{self, SaveChoice};
use window_tools::DesktopWindowTools;
use crate::ui::toasts::Toasts;
use crate::workspace::{Panels, RemoteCommand, WorkspaceEvent, WorkspaceView};

pub struct Shell {
    ide: Model<Ide>,
    panel: Entity<ProjectsPanel>,
    /// The panel of the Lead shown.
    lead: Entity<LeadPanel>,
    /// The view of each loaded workspace.
    views: HashMap<WorkspaceId, Entity<WorkspaceView>>,
    /// The workspace whose view the window shows.
    shown: Option<WorkspaceId>,
    /// Why agents or other machines cannot connect, when serving them did not start.
    startup_error: Option<String>,
    /// The errors shown in the window's bottom right corner.
    toasts: Entity<Toasts>,
    /// The plugins' menu entries that open a project file (`Open Solution...`).
    open_commands: Rc<[&'static str]>,
    /// The remote plugins' entries that add a project of another machine.
    remote_commands: Rc<[RemoteCommand]>,
}

impl Shell {
    pub fn new(open: Option<PathBuf>, plugins: Plugins, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let open_commands: Rc<[&'static str]> = plugins.iter().filter_map(|plugin| plugin.open_label()).collect();
        let remote_commands: Rc<[RemoteCommand]> =
            plugins.remotes().iter().map(|plugin| RemoteCommand { kind: plugin.kind(), label: plugin.add_label() }).collect();
        let ide = Ide::new(plugins);
        let port = ide.read().state().borrow().mcp_port();
        let window_tools = Rc::new(DesktopWindowTools::new(ide.downgrade()));
        let mcp_error = code_code_mcp::serve(&ide, port, Some(window_tools)).err();
        let remote_error = Ide::serve_remotes(&ide, code_code_mcp::agent_tools(&ide)).err().map(|error| format!("{error:#}"));
        let startup_error = mcp_error.into_iter().chain(remote_error).reduce(|first, second| format!("{first}; {second}"));
        let weak = cx.weak_entity();
        let panel = cx.new(|cx| ProjectsPanel::new(weak.clone(), ide.read().state().clone(), window, cx));
        let lead = ide.update(Ide::lead_shown);
        let toasts = cx.new(|_| Toasts::default());
        let lead = cx.new(|cx| LeadPanel::new(weak.clone(), remote_commands.clone(), lead, ide.read().state().clone(), cx));
        let mut this = Self { ide, panel, lead, views: HashMap::new(), shown: None, startup_error, toasts, open_commands, remote_commands };
        this.listen(window, cx);
        this.install_close_guard(window, cx);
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
        if let Some(error) = this.startup_error.take() {
            this.show_error("Agents and other machines cannot connect", &error, cx);
        }
        this
    }

    pub(crate) fn ide(&self) -> &Model<Ide> {
        &self.ide
    }

    /// What the menu entries that open a project file (`Open Solution...`) of `machine`
    /// open (`None` for this one): its plugins', which know its projects.
    pub(crate) fn project_file_openings(&self, machine: Option<&str>) -> Vec<Opening> {
        let ide = self.ide.read();
        match machine {
            Some(machine) => ide.machine(machine).map(|machine| machine.project_file_openings()).unwrap_or_default(),
            None => ide.plugins().project_file_openings(),
        }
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
            Event::WorkspaceChanged(id) if id == self.lead_id(cx) => {
                self.lead.update(cx, |panel, cx| panel.reconcile(window, cx));
            }
            Event::WorkspaceChanged(id) => {
                if let Some(view) = self.views.get(&id).cloned() {
                    view.update(cx, |view, cx| view.reconcile(window, cx));
                }
                // The Projects panel shows whether a project runs or has unsaved files.
                self.panel.update(cx, |_, cx| cx.notify());
            }
            Event::DiskChanged { workspace, structure } => {
                if let Some(view) = self.views.get(&workspace).cloned() {
                    view.update(cx, |view, cx| view.on_disk_changed(structure, cx));
                }
            }
            Event::TerminalChanged { workspace, terminal } if workspace == self.lead_id(cx) => {
                self.lead.update(cx, |panel, cx| panel.terminal_changed(terminal, cx));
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
                if let Some(workspace) = self.model_of(workspace, cx) {
                    let action = TerminalAction::Write(format(&text).into_bytes());
                    drop(workspace.send(Command::Terminal { id: terminal, action }));
                }
            }
        }
    }

    /// The workspace of the Lead shown.
    fn lead_id(&self, cx: &App) -> WorkspaceId {
        self.lead.read(cx).model().id()
    }

    /// The workspace `id`, as this window holds it: a view's, or the Lead's.
    fn model_of(&self, id: WorkspaceId, cx: &App) -> Option<WorkspaceHandle> {
        if id == self.lead_id(cx) {
            return Some(self.lead.read(cx).model().clone());
        }
        self.views.get(&id).map(|view| view.read(cx).model().clone())
    }

    /// Bring the views in line with the engine: a view per loaded workspace, the
    /// start page's when no project is shown, and the window's title.
    fn sync(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let current = self.shown_workspace();
        let loaded = self.ide.read().loaded();
        let mcp_port = self.ide.read().state().borrow().mcp_port();
        self.views.retain(|id, _| loaded.iter().any(|w| w.id() == *id));
        for workspace in loaded {
            let id = workspace.id();
            if !self.views.contains_key(&id) {
                let panels = Panels { projects: self.panel.clone(), lead: self.lead.clone() };
                let (open_commands, remote_commands) = (self.open_commands.clone(), self.remote_commands.clone());
                let state = self.ide.read().state().clone();
                let view = cx.new(|cx| WorkspaceView::new(workspace, panels, state, mcp_port, open_commands, remote_commands, window, cx));
                cx.subscribe_in(&view, window, Self::on_workspace_event).detach();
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
        let lead = self.ide.update(Ide::lead_shown);
        self.lead.update(cx, |panel, cx| panel.show(lead, cx));
        self.panel.update(cx, |_, cx| cx.notify());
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
        }
    }

    /// Start the flow that adds a machine of remote plugin `kind`, in the palette
    /// of the workspace shown.
    pub fn start_remote_flow(&mut self, kind: &'static str, window: &mut Window, cx: &mut Context<Self>) {
        let flow = {
            let ide = self.ide.read();
            ide.plugins().remotes().by_kind(kind).map(|plugin| (plugin.kind(), plugin.add_flow(ide.events())))
        };
        self.run_flow(flow, window, cx);
    }

    /// Start the flow that opens a project file or a folder (`opening`) on the machine
    /// added as `machine`, in the palette of the workspace shown.
    pub fn start_open_flow(&mut self, machine: &str, opening: Opening, window: &mut Window, cx: &mut Context<Self>) {
        let flow = {
            let ide = self.ide.read();
            let entry = ide.machines().iter().find(|entry| entry.name() == machine);
            let kind = entry.and_then(|entry| ide.plugins().remotes().by_kind(entry.plugin())).map(|plugin| plugin.kind());
            kind.zip(entry.map(|entry| entry.machine().open_flow(opening)))
        };
        self.run_flow(flow, window, cx);
    }

    /// Run `flow` of the remote plugin of its kind, when there is one, in the palette
    /// of the workspace shown.
    fn run_flow(&mut self, flow: Option<(&'static str, Box<dyn Flow>)>, window: &mut Window, cx: &mut Context<Self>) {
        if let (Some((kind, flow)), Some(view)) = (flow, self.current_view()) {
            view.update(cx, |view, cx| view.run_flow(kind, flow, window, cx));
        }
    }

    /// Remove the machine added as `machine`, and its projects from the list.
    pub fn remove_machine(&mut self, machine: &str, window: &mut Window, cx: &mut Context<Self>) {
        if let Err(error) = self.ide.update(|ide| ide.remove_machine(machine)) {
            self.show_error(&format!("Could not remove {machine}"), &format!("{error:#}"), cx);
        }
        self.sync(window, cx);
    }

    /// Show the Lead of the machine added as `machine` in the Lead panel; this machine's for `None`.
    pub fn show_lead(&mut self, machine: Option<&str>, window: &mut Window, cx: &mut Context<Self>) {
        if let Err(error) = self.ide.update(|ide| ide.show_lead(machine)) {
            self.show_error("Could not show the Lead", &format!("{error:#}"), cx);
        }
        self.sync(window, cx);
    }

    /// Show `message` under `title` in the window's bottom right corner until dismissed.
    fn show_error(&self, title: &str, message: &str, cx: &mut App) {
        self.toasts.update(cx, |toasts, cx| toasts.show_error(title, message, cx));
    }

    /// The project `view` shows; `None` for the start page.
    fn project_of(&self, view: &Entity<WorkspaceView>, cx: &App) -> Option<usize> {
        let ide = self.ide.read();
        let workspace = view.read(cx).model();
        ide.projects().iter().position(|p| p.handle(ide.frontend()).as_ref() == Some(workspace))
    }

    /// Open the project at `path` of the machine remote project `ix` runs on.
    fn open_beside(&mut self, ix: usize, path: PathBuf, window: &mut Window, cx: &mut Context<Self>) {
        let (plugin, opened) = {
            let ide = self.ide.read();
            let project = &ide.projects()[ix];
            let (Some(plugin), Some(remote)) = (project.remote_plugin(), project.remote()) else { return };
            (plugin.to_string(), remote.open_project(path.clone()))
        };
        cx.spawn_in(window, async move |this, cx| {
            let opened = opened.await;
            let _ = this.update_in(cx, |this, window, cx| {
                if let Err(error) = opened.and_then(|project| this.ide.update(|ide| ide.add_remote_project(&plugin, project))) {
                    this.report_open_error(&path, &error, cx);
                }
                this.sync(window, cx);
            });
        })
        .detach();
    }

    /// Show the project at `ix`, loading it the first time.
    pub fn activate(&mut self, ix: usize, window: &mut Window, cx: &mut Context<Self>) {
        if let Err(error) = self.ide.update(|ide| ide.activate(ix)) {
            let path = self.ide.read().projects().get(ix).map(|p| p.path().to_path_buf());
            if let Some(path) = path {
                self.report_open_error(&path, &error, cx);
            }
        }
        self.sync(window, cx);
    }

    /// Switch to `path` if it is already a project, otherwise add it.
    pub fn open_project(&mut self, path: PathBuf, window: &mut Window, cx: &mut Context<Self>) {
        if let Err(error) = self.ide.update(|ide| ide.open_project(path.clone())) {
            self.report_open_error(&path, &error, cx);
        }
        self.sync(window, cx);
    }

    /// Tell the user a project did not open.
    fn report_open_error(&self, path: &Path, error: &anyhow::Error, cx: &mut App) {
        self.show_error(&format!("Could not open {}", path.display()), &format!("{error:#}"), cx);
    }

    /// Close a project, asking first: whether to save its unsaved changes, or else
    /// whether to close it at all.
    pub fn close_project_at(&mut self, ix: usize, window: &mut Window, cx: &mut Context<Self>) {
        let (dirty, name, path) = {
            let ide = self.ide.read();
            let Some(project) = ide.projects().get(ix) else { return };
            let dirty = project.handle(ide.frontend()).map_or(0, |w| w.read().dirty_count());
            (dirty, project.name().to_string(), project.path().to_path_buf())
        };
        if dirty == 0 {
            let confirmed = prompts::confirm_close_project(&name, window, cx);
            cx.spawn_in(window, async move |this, cx| {
                if confirmed.await {
                    let _ = this.update_in(cx, |this, window, cx| this.remove_project_at(&path, window, cx));
                }
            })
            .detach();
            return;
        }
        let message = format!("Save changes to {dirty} file(s) in {name} before closing it?");
        let answer = prompts::ask_to_save(&message, "Save All", window, cx);
        cx.spawn_in(window, async move |this, cx| {
            let choice = answer.await;
            if choice == SaveChoice::Cancel {
                return;
            }
            if choice == SaveChoice::Save {
                let workspace = this.update(cx, |this, _| this.handle_of(&path)).ok().flatten();
                if let Some(workspace) = workspace {
                    let _ = workspace.send(Command::SaveAll).await;
                }
            }
            let _ = this.update_in(cx, |this, window, cx| this.remove_project_at(&path, window, cx));
        })
        .detach();
    }

    /// Remove the project at `path`, if it is still open: the list may have changed
    /// while the user was asked.
    fn remove_project_at(&mut self, path: &Path, window: &mut Window, cx: &mut Context<Self>) {
        let ix = self.ide.read().projects().iter().position(|p| p.path() == path);
        if let Some(ix) = ix {
            self.remove_project(ix, window, cx);
        }
    }

    /// The workspace of the project at `path`, as this window holds it.
    fn handle_of(&self, path: &Path) -> Option<WorkspaceHandle> {
        let ide = self.ide.read();
        ide.projects().iter().find(|p| p.path() == path).and_then(|p| p.handle(ide.frontend()))
    }

    fn remove_project(&mut self, ix: usize, window: &mut Window, cx: &mut Context<Self>) {
        let neighbour = {
            let ide = self.ide.read();
            let shown_next = match ide.active() == Some(ix) {
                true if ix + 1 < ide.projects().len() => Some(ix + 1),
                true => ix.checked_sub(1),
                false => None,
            };
            shown_next.map(|next| ide.projects()[next].path().to_path_buf())
        };
        if let Err(error) = self.ide.update(|ide| ide.close_project(ix)) {
            if let Some(path) = neighbour {
                self.report_open_error(&path, &error, cx);
            }
        }
        self.sync(window, cx);
    }

    /// Ask before closing the window when any project has unsaved changes.
    fn install_close_guard(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let ide = self.ide.clone();
        window.on_window_should_close(cx, move |window, cx| {
            ide.read().persist();
            let workspaces = ide.read().loaded();
            let dirty: usize = workspaces.iter().map(|w| w.read().dirty_count()).sum();
            if dirty == 0 {
                ide.update(Ide::shutdown);
                return true;
            }
            let answer = prompts::ask_to_save(&format!("Save changes to {dirty} file(s) before closing?"), "Save All", window, cx);
            let ide = ide.clone();
            window
                .spawn(cx, async move |cx| {
                    let choice = answer.await;
                    if choice == SaveChoice::Cancel {
                        return;
                    }
                    if choice == SaveChoice::Save {
                        let saves: Vec<_> = ide.read().loaded().iter().map(|w| w.send(Command::SaveAll)).collect();
                        for saved in saves {
                            let _ = saved.await;
                        }
                    }
                    ide.update(Ide::shutdown);
                    let _ = cx.update(|window, _| window.remove_window());
                })
                .detach();
            false
        });
    }
}

impl Render for Shell {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div().relative().size_full().children(self.current_view()).child(self.toasts.clone())
    }
}
