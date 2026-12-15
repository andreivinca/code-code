//! The terminal panel of a workspace: its tabs (shells, the build, the running
//! apps, and the Debug tab while debugging) and their lifetime. Also the shells of
//! the chats' terminal threads, which the chats show rather than the panel.

use std::path::PathBuf;

use alacritty_terminal::event::Event as TermEvent;
use smol::channel::Receiver;

use super::{Workspace, WorkspaceState as _};
use crate::plugin::{CommandLine, Diagnostic};
use crate::events::{Event, TerminalId};
use crate::runtime;
use crate::terminal::{Exit, Notice, Terminal, TerminalKind, TerminalSize};

/// The shell of a chat's terminal thread.
pub(super) struct ChatTerminal {
    /// The terminal thread whose shell it is.
    pub(super) thread: String,
    pub(super) terminal: Terminal,
}

impl Workspace {
    pub fn terminals(&self) -> &super::TabList<Terminal> {
        &self.terminals
    }

    /// Terminal `id`: a tab of the panel, or the shell of a chat's terminal thread.
    pub fn terminal(&self, id: TerminalId) -> Option<&Terminal> {
        self.terminals.iter().chain(self.chat_terminals.iter().map(|chat| &chat.terminal)).find(|t| t.id() == id)
    }

    fn terminal_mut(&mut self, id: TerminalId) -> Option<&mut Terminal> {
        self.terminals.iter_mut().chain(self.chat_terminals.iter_mut().map(|chat| &mut chat.terminal)).find(|t| t.id() == id)
    }

    /// Start the shell of terminal thread `thread` in `cwd`, a folder of this machine,
    /// unless it runs already.
    pub fn open_chat_terminal(&mut self, thread: &str, cwd: PathBuf) -> anyhow::Result<()> {
        if self.chat_terminals.iter().any(|chat| chat.thread == thread) {
            return Ok(());
        }
        anyhow::ensure!(cwd.is_dir(), "No folder {}", cwd.display());
        let env = self.project.as_ref().map_or(&[][..], |p| p.model().terminal_env());
        let (terminal, events) = Terminal::spawn(TerminalKind::Shell, "Terminal", None, cwd, env)?;
        let id = terminal.id();
        self.pump_terminal(id, events);
        self.chat_terminals.push(ChatTerminal { thread: thread.to_string(), terminal });
        self.changed();
        Ok(())
    }

    /// End the shell of terminal thread `thread`, if it runs.
    pub fn close_chat_terminal(&mut self, thread: &str) {
        let Some(ix) = self.chat_terminals.iter().position(|chat| chat.thread == thread) else {
            return;
        };
        let mut chat = self.chat_terminals.remove(ix);
        chat.terminal.kill();
        self.changed();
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

    /// Open a tab showing a program's output as the debugger reports it.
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
        if let Some(ix) = self.chat_terminals.iter().position(|chat| chat.terminal.id() == id) {
            // The thread stays: its chat offers to start a shell again.
            self.chat_terminals.remove(ix);
            self.changed();
            return;
        }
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
            if self.terminals[ix].kind != TerminalKind::Shell {
                self.close_terminal(ix);
            }
        }
    }

    pub(super) fn kill_all_terminals(&mut self) {
        for terminal in self.terminals.iter_mut().chain(self.chat_terminals.iter_mut().map(|chat| &mut chat.terminal)) {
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
}
