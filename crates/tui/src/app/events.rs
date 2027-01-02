//! What the engine tells, shown.

use code_code_core::events::{Event, WorkspaceId};
use code_code_core::Ide;
use code_code_core::handle::WorkspaceHandle;
use code_code_core::workspace::{Command, Focus, TerminalAction};

use super::App;
use crate::layout::Panel;
use crate::overlays::Prompt;
use crate::workspace::WorkspaceView;

impl App {
    pub(super) fn on_engine_event(&mut self, event: Event) {
        match event {
            Event::ProjectsChanged => self.sync(),
            Event::WorkspaceChanged(id) => {
                let left_empty = self.workspaces.get_mut(&id).is_some_and(|view| {
                    view.reconcile();
                    view.take_last_closed()
                });
                self.read_test_output(id);
                if self.shown == Some(id) {
                    if left_empty {
                        self.ide.update(|ide| ide.change_window(|window| window.hide_editor_area_left_empty()));
                    }
                    self.follow_requests();
                    self.follow_connection();
                }
            }
            Event::DiskChanged { workspace, .. } => {
                if self.shown == Some(workspace) {
                    self.refresh_changes();
                }
            }
            // What a terminal shows, and how busy a machine is, is read as it is drawn.
            Event::TerminalChanged { .. } | Event::MachineLoadChanged => {}
            Event::TestMachinesChanged => self.ide.update(|ide| ide.remember_test_machines()),
            // For the sessions of the clients, and for views this UI has not.
            Event::CallersChanged | Event::ClientDismissed { .. } => {}
            Event::Error { title, message, .. } => self.toasts.show(title, message),
            Event::OpenUrl(url) => self.toasts.show("An app is ready", url),
            Event::CopyToClipboard(text) => self.copy(text),
            Event::PasteRequested { workspace, terminal, format } => {
                let bytes = format(&self.clipboard).into_bytes();
                if let Some(view) = self.workspaces.get(&workspace) {
                    drop(view.handle.send(Command::Terminal { id: terminal, action: TerminalAction::Write(bytes) }));
                }
            }
            Event::Ask(question) => self.ask(Prompt::question(question)),
            Event::StopRequested => self.quitting = true,
        }
    }

    /// Follow what the engine shows now: the workspaces loaded, and the one shown.
    pub(super) fn sync(&mut self) {
        let shown = self.ide.read().current();
        let current = shown.unwrap_or_else(|| {
            let workspace = self.ide.update(|ide| ide.start_workspace());
            WorkspaceHandle::Local { workspace, frontend: self.ide.read().frontend() }
        });
        let loaded: Vec<_> = self.ide.read().loaded();
        self.workspaces.retain(|id, _| loaded.iter().any(|handle| handle.id() == *id));
        for handle in loaded.into_iter().chain([current.clone()]) {
            let id = handle.id();
            self.workspaces.entry(id).or_insert_with(|| WorkspaceView::new(handle));
            self.read_test_output(id);
        }
        let selection = self.ide.update(Ide::take_chat_selection);
        self.chats.follow(selection);
        let switched = self.shown.replace(current.id()) != Some(current.id());
        self.follow_requests();
        self.follow_connection();
        if switched {
            self.refresh_changes();
        }
        self.leave_hidden_panel();
    }

    /// Ask the workspace `id` for what its tab with the output of the tests lacks, if anything,
    /// and for what it printed meanwhile once that came.
    fn read_test_output(&mut self, id: WorkspaceId) {
        let Some(view) = self.workspaces.get_mut(&id) else {
            return;
        };
        let Some((document, run, command)) = view.documents.ask_for_output(&view.handle) else {
            return;
        };
        let answer = view.handle.send(command);
        self.after(answer, move |app, answer| {
            if app.workspaces.get_mut(&id).is_some_and(|view| view.documents.take_output(document, run, answer)) {
                app.read_test_output(id);
            }
        });
    }

    /// Once the workspace shown can be reached (again), read what it was asked in vain before;
    /// when its machine cannot be, say why. For this machine the engine says so itself.
    fn follow_connection(&mut self) {
        if let Some(machine) = self.view().and_then(|view| view.handle.location())
            && let Some(reason) = self.view().and_then(WorkspaceView::take_offline_reason)
        {
            self.toasts.show(format!("{machine} cannot be reached"), reason);
        }
        if self.view().is_some_and(WorkspaceView::take_reached) {
            self.refresh_changes();
        }
    }

    /// Give the keyboard to what the workspace shown asks it for, and show the editor area
    /// for a document or terminal opened in it.
    fn follow_requests(&mut self) {
        let Some(focus) = self.view().and_then(WorkspaceView::take_focus_request) else {
            return self.leave_hidden_panel();
        };
        let panel = match focus {
            Focus::Document(_) => Some(Panel::Editor),
            Focus::Terminal(_) => Some(Panel::Bottom),
            Focus::Default | Focus::Workspace => None,
        };
        if let Some(panel) = panel {
            self.ide.update(|ide| ide.change_window(|window| window.show_editor_area_for_tabs()));
            self.focus_panel(panel);
        }
        self.leave_hidden_panel();
    }
}
