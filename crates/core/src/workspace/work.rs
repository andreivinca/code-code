//! What would end with a workspace: what runs in it and what is unsaved, for whoever asks
//! the user before closing it.

use super::Workspace;
use crate::process::busy_shells;
use crate::terminal::TerminalKind;

/// What would end with a workspace, as read off it.
#[derive(Default)]
pub(crate) struct Work {
    /// For people, one line each.
    lines: Vec<String>,
    /// The terminals with a shell, by its process: which run a command takes asking the system.
    shells: Vec<(u32, String)>,
}

impl Work {
    /// What would end, for people, one line each. It asks the system about the shells, so
    /// it is for a background thread.
    pub(crate) fn describe(self) -> Vec<String> {
        let Self { mut lines, shells } = self;
        let busy = busy_shells(&shells.iter().map(|(pid, _)| *pid).collect::<Vec<_>>());
        lines.extend(shells.into_iter().filter(|(pid, _)| busy.contains(pid)).map(|(_, title)| format!("A command in the terminal “{title}”")));
        lines
    }
}

impl Workspace {
    /// What would end with the workspace now.
    pub(crate) fn work(&self) -> Work {
        let mut work = Work::default();
        for terminal in self.terminals.iter().filter(|terminal| terminal.is_running()) {
            match &terminal.kind {
                TerminalKind::Shell => work.shells.extend(terminal.process().map(|pid| (pid, terminal.title.clone()))),
                TerminalKind::Build => work.lines.push("The build".to_string()),
                TerminalKind::Run(name) => work.lines.push(format!("The app {name}")),
                TerminalKind::Tests => {}
            }
        }
        work.lines.extend(self.test_runs.active_commands().map(|command| format!("The tests: {command}")));
        work.lines.extend(self.running.as_ref().map(|running| running.what.clone()));
        work.lines.extend(self.buffers().filter(|doc| doc.is_dirty()).map(|doc| format!("Unsaved changes in {}, which are lost", doc.title)));
        work
    }
}
