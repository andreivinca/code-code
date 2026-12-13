//! The chats: which project's the Chat panel shows, and the files, changes and
//! subagents they and the Lead's open.

use std::collections::HashMap;
use std::path::{Path, PathBuf};

use code_code_core::plugin::remote::Connection;
use code_code_core::state::ChatProject;
use code_code_core::workspace::Command;
use agent_chat_ui::panel::agent::AgentView;
use gpui_kit::*;

use super::Shell;
use super::chat_panel::ShownChat;

impl Shell {
    /// Show the project at `ix` with its chat in the Chat panel, or hide the panel for
    /// `None`; remembered.
    pub fn show_chat(&mut self, ix: Option<usize>, cx: &mut Context<Self>) {
        if let Err(error) = self.ide.update(|ide| ide.show_chat(ix, None)) {
            self.show_error("Could not show the chat", &format!("{error:#}"), cx);
        }
    }

    /// Show the chat of the project at `ix`, or hide it while it shows.
    pub fn toggle_chat(&mut self, ix: usize, cx: &mut Context<Self>) {
        let shown = self.ide.read().chat_shown();
        self.show_chat((shown != Some(ix)).then_some(ix), cx);
    }

    /// Hide the Chat panel while it shows a chat, else show the chat of the project shown.
    pub fn toggle_chat_panel(&mut self, cx: &mut Context<Self>) {
        let (shown, active) = {
            let ide = self.ide.read();
            (ide.chat_shown(), ide.active())
        };
        match (shown, active) {
            (Some(_), _) => self.show_chat(None, cx),
            (None, Some(active)) => self.show_chat(Some(active), cx),
            (None, None) => self.show_error("No chat to show", "Open a project first: its chat's agents work in its folder.", cx),
        }
    }

    /// Open the file at `path` on `machine` (this one for `None`), which a chat names,
    /// in the editor of the project there that holds it, showing the project.
    pub fn open_chat_file(&mut self, machine: Option<&str>, path: PathBuf, window: &mut Window, cx: &mut Context<Self>) {
        let Some(ix) = self.ide.read().project_holding(machine, &path) else {
            self.show_error("Could not open the file", &format!("{} is in no project open in code-code", path.display()), cx);
            return;
        };
        self.activate(ix, window, cx);
        let workspace = {
            let ide = self.ide.read();
            ide.projects()[ix].handle(ide.frontend())
        };
        if let Some(workspace) = workspace {
            drop(workspace.send(Command::OpenFile { path, focus: true }));
        }
    }

    /// Show the Changes tab of the project of `machine` (this one for `None`) that holds
    /// `dir`, a chat's folder, with the file at `first` selected and its diff open (the
    /// tab's first file when `first` is `None` or not among the changes), showing the
    /// project.
    pub fn show_chat_changes(&mut self, machine: Option<&str>, dir: &Path, first: Option<PathBuf>, window: &mut Window, cx: &mut Context<Self>) {
        let Some(ix) = self.ide.read().project_holding(machine, dir) else {
            self.show_error("Could not show the changes", &format!("{} is in no project open in code-code", dir.display()), cx);
            return;
        };
        self.activate(ix, window, cx);
        if let Some(view) = self.current_view() {
            view.update(cx, |view, cx| view.show_changes(first, cx));
        }
    }

    /// Show `subagent`, of a chat's thread working in folder `dir` on `machine` (this one
    /// for `None`), in a tab of the terminal panel of the project there that holds the
    /// folder, showing the project; of the project shown when none holds it (the Lead's
    /// home folder).
    pub fn open_chat_subagent(&mut self, machine: Option<&str>, dir: &Path, subagent: Entity<AgentView>, window: &mut Window, cx: &mut Context<Self>) {
        let holding = self.ide.read().project_holding(machine, dir);
        if let Some(ix) = holding {
            self.activate(ix, window, cx);
        }
        match self.current_view() {
            Some(view) => view.update(cx, |view, cx| view.show_subagent(subagent, window, cx)),
            None => self.show_error("Could not show the subagent", "Open a project first: its terminal panel shows subagents.", cx),
        }
    }

    /// Run `command` in a new terminal titled `title` of the project of `machine` (this
    /// one for `None`) that holds `dir`, a chat's folder, else of the first project listed
    /// there (the Lead's home folder), showing the project.
    pub fn run_chat_command(&mut self, machine: Option<&str>, dir: &Path, title: String, command: String, window: &mut Window, cx: &mut Context<Self>) {
        let ix = {
            let ide = self.ide.read();
            ide.project_holding(machine, dir)
                .or_else(|| ide.projects().iter().position(|project| project.remote().map(|remote| remote.location()).as_deref() == machine))
        };
        let Some(ix) = ix else {
            self.show_error("Could not open a terminal", &format!("No project is open on {}", machine.unwrap_or("this computer")), cx);
            return;
        };
        self.activate(ix, window, cx);
        let workspace = {
            let ide = self.ide.read();
            ide.projects()[ix].handle(ide.frontend())
        };
        if let Some(workspace) = workspace {
            drop(workspace.send(Command::RunInNewTerminal { title, command }));
        }
    }

    /// A folder of a project listed on each machine with projects, where the Projects
    /// panel hears of the agents at work on that machine.
    /// Only machines connected already: hearing of their agents connects to none.
    pub(super) fn agent_folders(&self) -> HashMap<Option<String>, String> {
        let ide = self.ide.read();
        let is_online = |name: &str| ide.machine(name).is_some_and(|machine| machine.connection() == Connection::Online);
        let mut folders = HashMap::new();
        for project in ide.projects() {
            let machine = project.remote().map(|remote| remote.location());
            if machine.as_deref().is_some_and(|name| !is_online(name)) {
                continue;
            }
            folders.entry(machine).or_insert_with(|| project.dir().to_string_lossy().into_owned());
        }
        folders
    }

    /// The chat the Chat panel shows, the project shown's while it shows, and every project
    /// listed, whose chats the panel keeps.
    pub(super) fn chats(&self) -> (Option<ShownChat>, Vec<ChatProject>) {
        let ide = self.ide.read();
        let project = |ix: usize| {
            let entry = &ide.projects()[ix];
            ChatProject { path: entry.path().to_path_buf(), machine: entry.remote().map(|remote| remote.location()) }
        };
        let shown = ide.chat_shown().map(|ix| ShownChat { project: project(ix), dir: ide.projects()[ix].dir().to_string_lossy().into_owned() });
        (shown, (0..ide.projects().len()).map(project).collect())
    }
}
