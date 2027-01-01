//! The terminal panel of a workspace: its tabs (shells, the build, the running
//! apps, and the Debug tab while debugging) and their lifetime.

use std::path::PathBuf;

use alacritty_terminal::event::Event as TermEvent;
use serde::{Deserialize, Serialize};
use smol::channel::Receiver;

use super::command::done;
use super::{Pending, Reply, Workspace, WorkspaceState as _};
use crate::plugin::{CommandLine, Diagnostic};
use crate::events::{Event, TerminalId};
use crate::runtime;
use crate::terminal::{Exit, Notice, ScreenCell, SelectionUnit, Terminal, TerminalKind, TerminalSize};

/// What a frontend does to one terminal.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub enum TerminalAction {
    Resize(TerminalSize),
    /// Keys typed: the view follows them to the bottom, and the selection goes.
    Type(Vec<u8>),
    /// Bytes for the program as they are (mouse reports).
    Write(Vec<u8>),
    Paste(String),
    /// Paste an image as [`crate::terminal::Terminal::paste_image`] does: `bytes` of a file whose
    /// extension is `extension`. Answers [`Reply::Path`] with where it was saved.
    PasteImage { bytes: Vec<u8>, extension: String },
    /// Move the view up (positive) or down through the scrollback.
    Scroll(i32),
    StartSelection { at: ScreenCell, unit: SelectionUnit },
    ExtendSelection(ScreenCell),
    ClearSelection,
    /// Answers [`Reply::Text`] with the selected text.
    SelectedText,
    /// Open the file at the build error on screen row `row`, if it shows one.
    OpenDiagnostic { row: usize },
}

/// What a frontend is told that acts on a terminal which has closed.
fn terminal_closed() -> anyhow::Error {
    anyhow::anyhow!("The terminal was closed")
}

impl Workspace {
    pub fn terminals(&self) -> &super::TabList<Terminal> {
        &self.terminals
    }

    /// Terminal `id`, a tab of the panel.
    pub fn terminal(&self, id: TerminalId) -> Option<&Terminal> {
        self.terminals.iter().find(|t| t.id() == id)
    }

    fn terminal_mut(&mut self, id: TerminalId) -> Option<&mut Terminal> {
        self.terminals.iter_mut().find(|t| t.id() == id)
    }

    /// Open a terminal tab running `command` (the default shell when `None`).
    /// The user is told when it cannot start. [`Self::reveal_terminal`] shows the tab.
    pub(super) fn add_terminal(&mut self, kind: TerminalKind, title: &str, command: Option<CommandLine>, cwd: PathBuf) -> anyhow::Result<TerminalId> {
        anyhow::ensure!(self.has_terminals(), "This project has no terminals");
        let env = self.project.as_ref().map_or(&[][..], |p| p.model().terminal_env());
        let (terminal, events) = match Terminal::spawn(kind, title, command, cwd, env) {
            Ok(spawned) => spawned,
            Err(e) => {
                return Err(self.reported(format!("Could not start terminal: {e:#}")));
            }
        };
        let id = terminal.id();
        self.pump_terminal(id, events);
        self.add_terminal_tab(terminal);
        Ok(id)
    }

    /// Open a tab showing a program's output as the debugger reports it, or a test run's.
    /// [`Self::reveal_terminal`] shows the tab.
    pub(super) fn add_output_terminal(&mut self, kind: TerminalKind, title: &str) -> TerminalId {
        let terminal = Terminal::output(kind, title);
        let id = terminal.id();
        self.add_terminal_tab(terminal);
        id
    }

    /// Add `terminal` after the other tabs; the tab shown stays, unless there was none.
    fn add_terminal_tab(&mut self, terminal: Terminal) {
        let ix = self.terminals.push(terminal);
        if self.terminals.active_index().is_none() {
            self.terminals.activate(ix);
        }
        self.changed();
    }

    /// Hand the PTY's events to the terminal, a batch at a time, while it is open.
    fn pump_terminal(&self, id: TerminalId, events: Receiver<TermEvent>) {
        let this = self.this.clone();
        runtime::spawn(async move {
            while let Ok(first) = events.recv().await {
                let mut batch = vec![first];
                while let Ok(more) = events.try_recv() {
                    batch.push(more);
                }
                if !this.update(|this| this.on_terminal_events(id, batch)).unwrap_or(false) {
                    break;
                }
            }
        })
        .detach();
    }

    /// Returns whether the terminal is still open.
    fn on_terminal_events(&mut self, id: TerminalId, batch: Vec<TermEvent>) -> bool {
        for event in batch {
            let Some(terminal) = self.terminal_mut(id) else {
                return false;
            };
            match terminal.on_event(event) {
                Some(Notice::Exited(exit)) => self.on_terminal_exited(id, exit),
                Some(Notice::Copy(text)) => self.events.emit(Event::CopyToClipboard(text)),
                Some(Notice::Paste(format)) => self.events.emit(Event::PasteRequested { workspace: self.id, terminal: id, format }),
                None => {}
            }
        }
        self.events.emit(Event::TerminalChanged { workspace: self.id, terminal: id });
        true
    }

    /// Show `text` in the output terminal `id`, as a program under the debugger wrote it.
    pub(super) fn feed_terminal(&mut self, id: TerminalId, text: &str) {
        if let Some(terminal) = self.terminal_mut(id) {
            terminal.feed(text);
            self.events.emit(Event::TerminalChanged { workspace: self.id, terminal: id });
        }
    }

    /// The program whose output terminal `id` shows has ended.
    pub(super) fn finish_terminal(&mut self, id: TerminalId, exit: Exit) {
        let ended = self.terminal_mut(id).is_some_and(|terminal| terminal.finish(exit));
        if ended {
            self.on_terminal_exited(id, exit);
            self.events.emit(Event::TerminalChanged { workspace: self.id, terminal: id });
        }
    }

    fn on_terminal_exited(&mut self, id: TerminalId, exit: Exit) {
        let Some(terminal) = self.terminal(id) else {
            return;
        };
        match terminal.kind.clone() {
            TerminalKind::Shell => {
                // Closing the shell (`exit`) closes its tab.
                self.close_terminal_tab(id);
            }
            kind => {
                let diagnostics = self.diagnostics_of(terminal);
                self.managed_terminal_ended(kind, diagnostics, exit);
            }
        }
        self.changed();
    }

    /// The errors and warnings `terminal` printed when it is the build's; none for another terminal.
    fn diagnostics_of(&self, terminal: &Terminal) -> Vec<Diagnostic> {
        if terminal.kind == TerminalKind::Build {
            self.build_diagnostics(terminal)
        } else {
            Vec::new()
        }
    }

    /// The build or an app ended, by itself or with its tab: the run goes on from
    /// there. `diagnostics` are what the build printed. A shell's end is no part of the run.
    fn managed_terminal_ended(&mut self, kind: TerminalKind, diagnostics: Vec<Diagnostic>, exit: Exit) {
        match kind {
            TerminalKind::Build => self.on_build_exited(diagnostics, exit),
            TerminalKind::Run(name) => self.on_app_exited(&name, exit),
            TerminalKind::Tests => self.test_output_ended(),
            TerminalKind::Shell => {}
        }
    }

    /// Open a shell in the project's folder, in a tab of its own.
    pub(super) fn new_shell(&mut self) -> anyhow::Result<TerminalId> {
        let title = self.next_shell_title();
        self.add_terminal(TerminalKind::Shell, &title, None, self.base_dir())
    }

    /// Close terminal `id`'s tab, ending what runs in it.
    pub fn close_terminal_tab(&mut self, id: TerminalId) {
        if let Some(ix) = self.terminals.position(|t| t.id() == id) {
            self.close_terminal(ix);
        }
    }

    pub(super) fn close_terminal(&mut self, ix: usize) {
        let Some(mut terminal) = self.terminals.remove(ix) else {
            return;
        };
        let running = terminal.is_running();
        terminal.kill();
        self.close_debug_output(terminal.id());
        if running {
            let diagnostics = self.diagnostics_of(&terminal);
            self.managed_terminal_ended(terminal.kind.clone(), diagnostics, Exit::Killed);
        }
        self.changed();
    }

    /// Close the build and run tabs of the previous F5.
    pub(super) fn remove_managed_terminals(&mut self) {
        for ix in (0..self.terminals.len()).rev() {
            if self.terminals[ix].kind.is_of_run() {
                self.close_terminal(ix);
            }
        }
    }

    pub(super) fn kill_all_terminals(&mut self) {
        for terminal in self.terminals.iter_mut() {
            terminal.kill();
        }
    }

    /// The terminal of the last build, if its tab is still there.
    pub(super) fn build_terminal(&self) -> Option<&Terminal> {
        self.terminals.iter().find(|t| t.kind == TerminalKind::Build)
    }

    /// The terminals of the apps that still run.
    pub(super) fn running_apps(&self) -> impl Iterator<Item = &Terminal> {
        self.terminals.iter().filter(|t| matches!(t.kind, TerminalKind::Run(_)) && t.is_running())
    }

    /// Fit terminal `id`'s grid to the space a frontend gives it. The other frontends
    /// hear of it: the last to fit a shared terminal sizes it for all.
    pub fn resize_terminal(&mut self, id: TerminalId, size: TerminalSize) {
        let Some(terminal) = self.terminal_mut(id) else {
            return;
        };
        if terminal.size() == size {
            return;
        }
        terminal.resize(size);
        self.changed();
    }

    /// Do `action` to terminal `id`, as a frontend asked.
    pub(super) fn act_on_terminal(&mut self, id: TerminalId, action: TerminalAction) -> Pending {
        match action {
            TerminalAction::Resize(size) => {
                self.resize_terminal(id, size);
                done(Ok(Reply::Done))
            }
            TerminalAction::OpenDiagnostic { row } => {
                self.open_diagnostic(id, row);
                done(Ok(Reply::Done))
            }
            TerminalAction::Type(bytes) => self.on_terminal(id, |terminal| {
                terminal.type_bytes(bytes);
                Reply::Done
            }),
            TerminalAction::Write(bytes) => self.on_terminal(id, |terminal| {
                terminal.write(bytes);
                Reply::Done
            }),
            TerminalAction::Paste(text) => self.on_terminal(id, |terminal| {
                terminal.paste(&text);
                Reply::Done
            }),
            TerminalAction::PasteImage { bytes, extension } => self.paste_image(id, &bytes, &extension),
            TerminalAction::Scroll(lines) => self.on_terminal(id, |terminal| {
                terminal.scroll(lines);
                Reply::Done
            }),
            TerminalAction::StartSelection { at, unit } => self.on_terminal(id, |terminal| {
                terminal.start_selection(at, unit);
                Reply::Done
            }),
            TerminalAction::ExtendSelection(to) => self.on_terminal(id, |terminal| {
                terminal.extend_selection(to);
                Reply::Done
            }),
            TerminalAction::ClearSelection => self.on_terminal(id, |terminal| {
                terminal.clear_selection();
                Reply::Done
            }),
            TerminalAction::SelectedText => self.on_terminal(id, |terminal| Reply::Text(terminal.selected_text())),
        }
    }

    /// Do `act` with terminal `id` and tell the frontends that it changed; an error when it has closed.
    fn on_terminal(&self, id: TerminalId, act: impl FnOnce(&Terminal) -> Reply) -> Pending {
        let Some(terminal) = self.terminal(id) else {
            return done(Err(terminal_closed()));
        };
        let reply = act(terminal);
        self.events.emit(Event::TerminalChanged { workspace: self.id, terminal: id });
        done(Ok(reply))
    }

    /// Paste an image into terminal `id` as [`TerminalAction::PasteImage`] says; the user is told when it fails.
    fn paste_image(&mut self, id: TerminalId, bytes: &[u8], extension: &str) -> Pending {
        let Some(terminal) = self.terminal(id) else {
            return done(Err(terminal_closed()));
        };
        match terminal.paste_image(bytes, extension) {
            Ok(path) => {
                self.events.emit(Event::TerminalChanged { workspace: self.id, terminal: id });
                done(Ok(Reply::Path(path)))
            }
            Err(error) => {
                self.report_error(format!("Could not paste the image: {error:#}"));
                done(Err(error))
            }
        }
    }

    /// Open the file at the build error terminal `id` shows on screen row `row`, if it shows one.
    fn open_diagnostic(&mut self, id: TerminalId, row: usize) {
        let line = self.terminal(id).and_then(|terminal| terminal.screen_line(row as i32));
        if let Some(diagnostic) = line.and_then(|line| self.diagnostic_in(&line)) {
            self.open_at(&diagnostic.file, diagnostic.line, diagnostic.column);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::TerminalAction;
    use crate::events::FrontendId;
    use crate::paths::canonical;
    use crate::project::Project;
    use crate::runtime;
    use crate::terminal::TerminalKind;
    use crate::workspace::test_support::{SampleProject, scratch_dir, workspace};
    use crate::workspace::{Command, Focus, WorkspaceState as _};

    #[test]
    fn a_build_error_opens_in_the_editor_of_the_frontend_it_was_clicked_in() {
        let dir = scratch_dir("open-diagnostic");
        let file = dir.join("broken.rs");
        std::fs::write(&file, "broken").unwrap();
        let client = FrontendId::next();
        workspace().update(|w| {
            w.project = Some(Project::new("sample", Box::new(SampleProject::new(&dir, None))));
            w.attach_editors(client);
            let build = w.add_output_terminal(TerminalKind::Build, "Build");
            w.feed_terminal(build, "error: broken.rs\r\n");
            drop(w.apply(client, Command::Terminal { id: build, action: TerminalAction::OpenDiagnostic { row: 0 } }));
            assert!(w.docs().is_empty());
            w.with_editors(Some(client), |w| assert!(w.file_document(&file).is_some()));
        });
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn a_shell_opens_in_the_folder_asked_for_and_gets_the_keyboard() {
        let dir = scratch_dir("open-terminal-in");
        let folder = dir.join("src");
        std::fs::create_dir(&folder).unwrap();
        workspace().update(|w| {
            w.project = Some(Project::new("sample", Box::new(SampleProject::new(&dir, None))));
            runtime::block_on(w.apply(FrontendId::next(), Command::OpenTerminalIn { folder: folder.clone() })).unwrap();
            let opened = w.terminals().active().unwrap();
            assert_eq!(opened.initial_cwd(), canonical(&folder).as_deref());
            assert_eq!(w.focus_request().0, Focus::Terminal(opened.id()));
            assert!(w.bottom_panel_visible());
            assert!(runtime::block_on(w.apply(FrontendId::next(), Command::OpenTerminalIn { folder: dir.join("gone") })).is_err());
            w.kill_all_terminals();
        });
        std::fs::remove_dir_all(dir).unwrap();
    }
}
