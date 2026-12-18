//! The chats: which project's the Chat panel shows, and the files, changes,
//! subagents and artifacts they and the Lead's open.

use std::collections::HashMap;
use std::path::{Path, PathBuf};

use code_code_core::Ide;
use code_code_core::plugin::remote::{Connection, Opening};
use code_code_core::state::ChatProject;
use code_code_core::workspace::Command;
use agent_chat_ui::panel::agent::AgentView;
use gpui_kit::*;

use super::Shell;
use super::chat_panel::{ShownChat, WhenShown};
use crate::workspace::WorkspaceView;
use crate::ui::prompts;

impl Shell {
    /// Show the project at `ix` with its chat in the Chat panel, or hide the panel for
    /// `None`; remembered.
    pub fn show_chat(&mut self, ix: Option<usize>, cx: &mut Context<Self>) {
        if let Err(error) = self.ide.update(|ide| ide.show_chat(ix, None)) {
            self.show_error("Could not show the chat", &format!("{error:#}"), cx);
        }
    }

    /// Show the project `project` with its chat in the Chat panel, open at `thread`;
    /// remembered.
    pub fn show_chat_thread(&mut self, project: &ChatProject, thread: String, cx: &mut Context<Self>) {
        if let Err(error) = self.ide.update(|ide| ide.owner_index(project).and_then(|ix| ide.show_chat(Some(ix), Some(thread)))) {
            self.show_error("Could not show the thread", &format!("{error:#}"), cx);
        }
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

    /// Open the file at `path` on `machine` (this one for `None`), which the chat of
    /// folder `dir` names, in the editor of the project there that holds the file, else of
    /// the chat's own project (a file outside the projects, like a temporary one), showing
    /// the project.
    pub fn open_chat_file(&mut self, machine: Option<&str>, dir: &Path, path: PathBuf, window: &mut Window, cx: &mut Context<Self>) {
        let holding = {
            let ide = self.ide.read();
            ide.project_holding(machine, &path).or_else(|| ide.chat_project(machine, dir))
        };
        let Some(ix) = holding else {
            self.show_error("Could not open the file", &format!("No project is open on {}", machine.unwrap_or("this computer")), cx);
            return;
        };
        self.activate(ix, window, cx);
        if let Some(view) = self.current_view() {
            view.update(cx, |view, cx| view.open_file(path, window, cx));
        }
    }

    /// Ask the user for a folder of `machine` (this one for `None`), where a chat's new
    /// thread is to work: in the system's dialog here, among the machine's folders in the
    /// palette of the workspace shown for another machine. `None` when they pick none.
    pub fn choose_folder(&mut self, machine: Option<&str>, window: &mut Window, cx: &mut Context<Self>) -> Task<Option<PathBuf>> {
        let title = prompts::dialog_title(Opening::ChooseFolder.label());
        let Some(machine) = machine else {
            let picked = prompts::pick_paths(&title, true, false, cx);
            return cx.spawn(async move |_, _| picked.await.into_iter().next());
        };
        if self.current_view().is_none() {
            self.show_error("Could not choose a folder", &format!("Open a project first: {machine}'s folders show in its palette."), cx);
            return Task::ready(None);
        }
        let (chosen, choice) = smol::channel::bounded(1);
        self.folder_choice = Some(chosen);
        self.start_open_flow(machine, Opening::ChooseFolder, window, cx);
        cx.spawn(async move |_, _| choice.recv().await.ok())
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
    /// for `None`), in a tab of the editor area of the project there that holds the
    /// folder, showing the project; of the project shown when none holds it (the Lead's
    /// home folder).
    pub fn open_chat_subagent(&mut self, machine: Option<&str>, dir: &Path, subagent: Entity<AgentView>, window: &mut Window, cx: &mut Context<Self>) {
        let holding = self.ide.read().project_holding(machine, dir);
        if let Some(ix) = holding {
            self.activate(ix, window, cx);
        }
        match self.current_view() {
            Some(view) => view.update(cx, |view, cx| view.show_subagent(subagent, cx)),
            None => self.show_error("Could not show the subagent", "Open a project first: its editor area shows subagents.", cx),
        }
    }

    /// Open the artifact titled `title` that thread `thread` of a chat on `machine` (this
    /// one for `None`) published, in the system's browser, from code-code's MCP server
    /// here, which follows its newer versions.
    pub fn open_chat_artifact(&mut self, machine: Option<&str>, thread: &str, title: &str, cx: &mut Context<Self>) {
        let port = self.ide.read().state().borrow().mcp_port();
        match code_code_core::artifacts::name_of(title) {
            Ok(name) => cx.open_url(&code_code_mcp::artifact_url(port, machine, thread, &name)),
            Err(error) => self.show_error("Could not open the artifact", &format!("{error:#}"), cx),
        }
    }

    /// Run `command` in a new terminal titled `title` of the project of `machine` (this
    /// one for `None`) that holds `dir`, a chat's folder, else of the first project listed
    /// there (the Lead's home folder), showing the project.
    pub fn run_chat_command(&mut self, machine: Option<&str>, dir: &Path, title: String, command: String, window: &mut Window, cx: &mut Context<Self>) {
        let ix = self.ide.read().chat_project(machine, dir);
        let Some(ix) = ix else {
            self.show_error("Could not open a terminal", &format!("No project is open on {}", machine.unwrap_or("this computer")), cx);
            return;
        };
        self.activate(ix, window, cx);
        let workspace = {
            let ide = self.ide.read();
            ide.projects()[ix].handle(ide.frontend())
        };
        let Some(workspace) = workspace else {
            return;
        };
        let running = workspace.send(Command::RunInNewTerminal { title, command });
        cx.spawn(async move |this, cx| {
            if let Err(error) = running.await {
                let _ = this.update(cx, |this, cx| this.show_error("Could not open a terminal", &format!("{error:#}"), cx));
            }
        })
        .detach();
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

    /// The chat of the project shown, whose switch the title bar shows, and whether the
    /// Chat panel shows it; every project listed, whose chats the panel keeps.
    pub(super) fn chats(&self) -> (Option<ShownChat>, bool, Vec<ChatProject>) {
        let ide = self.ide.read();
        let project = |ix: usize| chat_project(&ide, ix);
        let workspace = ide.current().map(|handle| handle.id());
        let active = ide.active().map(|ix| ShownChat { project: project(ix), kind: ide.projects()[ix].kind().to_string(), dir: ide.projects()[ix].dir().to_string_lossy().into_owned(), index: ix, workspace });
        (active, ide.chat_shown().is_some(), (0..ide.projects().len()).map(project).collect())
    }

    /// Show the Chat panel with the chat of `project`, unless it shows it already.
    pub(super) fn reveal_chat(&mut self, project: &ChatProject, cx: &mut Context<Self>) {
        let ix = {
            let ide = self.ide.read();
            (0..ide.projects().len()).find(|&ix| chat_project(&ide, ix) == *project)
        };
        if let Some(ix) = ix.filter(|&ix| self.ide.read().chat_shown() != Some(ix)) {
            self.show_chat(Some(ix), cx);
        }
    }

    /// Start a new thread in the chat of `project`, showing the project and its chat,
    /// whether it was shown or not.
    pub(super) fn new_chat_thread(&mut self, project: &ChatProject, cx: &mut Context<Self>) {
        if self.chat.update(cx, |panel, cx| panel.start_new_thread(project, cx)) {
            self.reveal_chat(project, cx);
        } else {
            self.open_chat_then(project, WhenShown::NewThread, cx);
        }
    }

    /// Show the Chat panel with the chat of `project`, not open yet, which does `then`
    /// once it shows.
    pub(super) fn open_chat_then(&mut self, project: &ChatProject, then: WhenShown, cx: &mut Context<Self>) {
        self.chat.update(cx, |panel, _| panel.when_shown(project.clone(), then));
        self.reveal_chat(project, cx);
    }

    /// Tell the Chat panel the branch of the workspace `view` shows and how many files
    /// it changed, for the Artifacts menu of the chat whose project shows it.
    pub(super) fn follow_git(&mut self, view: Entity<WorkspaceView>, cx: &mut Context<Self>) {
        let (id, git) = {
            let view = view.read(cx);
            (view.model().id(), view.git(cx))
        };
        self.chat.update(cx, |chat, cx| chat.set_git(id, git, cx));
    }
}

/// How the Chat panel names the chat of project `ix` of `ide`.
pub(super) fn chat_project(ide: &Ide, ix: usize) -> ChatProject {
    ide.projects()[ix].chat_project()
}
