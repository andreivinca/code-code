//! The chats' terminal threads: shells in a chat's folder, listed among its threads,
//! where the user runs an agent's own CLI (`claude --remote-control`). The engine keeps
//! the list; the shells are terminals of the project that serves the chat
//! ([`Ide::chat_project`]), outside its terminal panel.

use std::path::Path;

use super::Ide;
use crate::state::TerminalThread;
use crate::workspace::Command;

impl Ide {
    /// The terminal threads of the chat of folder `dir` on `machine` (this one for
    /// `None`), oldest first.
    pub fn terminal_threads(&self, machine: Option<&str>, dir: &str) -> Vec<TerminalThread> {
        self.state.borrow().terminal_threads(machine, dir)
    }

    /// Add a terminal thread to the chat of folder `dir` on `machine`; remembered. Its
    /// shell starts once a frontend shows the thread.
    pub fn add_terminal_thread(&mut self, machine: Option<&str>, dir: &str) -> TerminalThread {
        let now_ms = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |since| since.as_millis() as i64);
        let thread = {
            let mut state = self.state.borrow_mut();
            let thread = state.add_terminal_thread(machine, dir, now_ms);
            state.save_or_report(&self.events);
            thread
        };
        self.added_terminal_threads.insert(thread.id.clone());
        self.changed();
        thread
    }

    /// Whether terminal thread `thread` is closed: its shell ended with an earlier run of
    /// the engine, so there is nothing to show again. One added since runs, or starts
    /// once shown.
    pub fn is_terminal_thread_closed(&self, thread: &TerminalThread) -> bool {
        !self.added_terminal_threads.contains(&thread.id) && !self.terminal_thread_runs(thread)
    }

    /// Whether the shell of terminal thread `thread` runs, in the project serving its chat.
    fn terminal_thread_runs(&self, thread: &TerminalThread) -> bool {
        let workspace = self.chat_project(thread.machine.as_deref(), Path::new(&thread.dir)).and_then(|ix| self.projects[ix].handle(self.frontend));
        workspace.is_some_and(|workspace| workspace.read().chat_terminals().iter().any(|chat| chat.thread == thread.id))
    }

    /// Close terminal thread `id`: its shell ends and the thread leaves its chat.
    pub fn close_terminal_thread(&mut self, id: &str) -> anyhow::Result<()> {
        let thread = {
            let mut state = self.state.borrow_mut();
            let thread = state.remove_terminal_thread(id).ok_or_else(|| anyhow::anyhow!("No terminal thread {id}"))?;
            state.save_or_report(&self.events);
            thread
        };
        let workspace = self.chat_project(thread.machine.as_deref(), Path::new(&thread.dir)).and_then(|ix| self.projects[ix].handle(self.frontend));
        if let Some(workspace) = workspace {
            drop(workspace.send(Command::CloseChatTerminal { thread: thread.id }));
        }
        self.changed();
        Ok(())
    }
}
