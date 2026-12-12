//! The terminal panel of a workspace: its tabs (shells, the build, the running
//! apps, and the Debug tab while debugging) and their lifetime.

use std::path::PathBuf;

use alacritty_terminal::event::Event as TermEvent;
use smol::channel::Receiver;

use super::{Focus, Workspace};
use crate::plugin::Diagnostic;
use crate::events::{Event, TerminalId};
use crate::runtime;
use crate::terminal::{Exit, Notice, Terminal, TerminalKind, TerminalSize};

impl Workspace {
    pub fn terminals(&self) -> &super::TabList<Terminal> {
        &self.terminals
    }

    pub fn terminal(&self, id: TerminalId) -> Option<&Terminal> {
        self.terminals.iter().find(|t| t.id() == id)
    }

    fn terminal_mut(&mut self, id: TerminalId) -> Option<&mut Terminal> {
        self.terminals.iter_mut().find(|t| t.id() == id)
    }

    /// Open a terminal tab running `command` (the default shell when `None`).
    pub(super) fn add_terminal(&mut self, kind: TerminalKind, title: &str, command: Option<(String, Vec<String>)>, cwd: PathBuf) -> Option<TerminalId> {
        let env = self.project.as_ref().map_or(&[][..], |p| p.model().terminal_env());
        let (terminal, events) = match Terminal::spawn(kind, title, command, cwd, env) {
            Ok(spawned) => spawned,
            Err(e) => {
                self.report_error(format!("Could not start terminal: {e:#}"));
                return None;
            }
        };
        let id = terminal.id();
        self.pump_terminal(id, events);
        self.push_terminal(terminal);
        Some(id)
    }

    /// Open a tab showing a program's output as the debugger reports it.
    pub(super) fn add_output_terminal(&mut self, kind: TerminalKind, title: &str) -> TerminalId {
        let terminal = Terminal::output(kind, title);
        let id = terminal.id();
        self.push_terminal(terminal);
        id
    }

    /// Show `terminal` as the active tab.
    fn push_terminal(&mut self, terminal: Terminal) {
        let ix = self.terminals.push(terminal);
        self.terminals.activate(ix);
        self.debug_tab_active = false;
        self.show_terminal = true;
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
            let Some(terminal) = self.terminal_mut(id) else { return false };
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
        let Some(terminal) = self.terminal(id) else { return };
        match terminal.kind.clone() {
            TerminalKind::Build => {
                let diagnostics = self.build_diagnostics(terminal);
                self.on_build_exited(diagnostics, exit);
            }
            TerminalKind::Run(name) => self.on_app_exited(&name, exit),
            TerminalKind::Shell => {
                // Closing the shell (`exit`) closes its tab.
                if let Some(ix) = self.terminals.position(|t| t.id() == id) {
                    self.close_terminal(ix);
                }
            }
        }
        self.changed();
    }

    /// Show the Debug tab of the terminal panel; it is there only while debugging.
    pub fn show_debug_tab(&mut self) {
        if self.debug.is_active() {
            self.debug_tab_active = true;
            self.show_terminal = true;
        }
        self.changed();
    }

    pub(super) fn new_shell(&mut self) -> Option<TerminalId> {
        let title = self.next_shell_title();
        self.add_terminal(TerminalKind::Shell, &title, None, self.base_dir())
    }

    pub fn close_terminal(&mut self, ix: usize) {
        let Some(mut terminal) = self.terminals.remove(ix) else {
            return;
        };
        let running = terminal.is_running();
        terminal.kill();
        self.close_debug_output(terminal.id());
        if running {
            match terminal.kind.clone() {
                TerminalKind::Build => {
                    let diagnostics: Vec<Diagnostic> = self.build_diagnostics(&terminal);
                    self.on_build_exited(diagnostics, Exit::Killed);
                }
                TerminalKind::Run(name) => self.on_app_exited(&name, Exit::Killed),
                TerminalKind::Shell => {}
            }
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
        for terminal in self.terminals.iter_mut() {
            terminal.kill();
        }
    }

    /// The terminal of the last build, if its tab is still there.
    pub(super) fn build_terminal(&self) -> Option<&Terminal> {
        self.terminals.iter().find(|t| t.kind == TerminalKind::Build)
    }

    /// Show the terminal tab at `ix` and give it the keyboard.
    /// Move the terminal tab at `from` to `to`.
    pub fn move_terminal(&mut self, from: usize, to: usize) {
        self.terminals.move_item(from, to);
        self.changed();
    }

    pub fn select_terminal_tab(&mut self, ix: usize) {
        self.terminals.activate(ix);
        self.debug_tab_active = false;
        self.focus_terminal();
        self.changed();
    }

    /// Show or hide the panel; showing it focuses a terminal, starting one if there is none.
    pub fn toggle_terminal_panel(&mut self) {
        self.show_terminal = !self.show_terminal;
        if self.show_terminal {
            if self.terminals.is_empty() {
                self.new_shell();
            }
            self.focus_terminal();
        }
        self.changed();
    }

    /// A new shell in a tab of its own, with the keyboard.
    pub fn new_terminal_tab(&mut self) {
        if self.new_shell().is_some() {
            self.focus_terminal();
        }
    }

    pub(super) fn focus_terminal(&mut self) {
        if let Some(id) = self.terminals.active().map(Terminal::id) {
            self.request_focus(Focus::Terminal(id));
        }
    }

    /// Fit terminal `id`'s grid to the space a frontend gives it. The other frontends
    /// hear of it: the last to fit a shared terminal sizes it for all.
    pub fn resize_terminal(&mut self, id: TerminalId, size: TerminalSize) {
        let Some(terminal) = self.terminal_mut(id) else { return };
        if terminal.size() == size {
            return;
        }
        terminal.resize(size);
        self.changed();
    }
}
