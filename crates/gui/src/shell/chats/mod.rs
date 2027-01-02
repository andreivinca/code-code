//! The chats with coding agents: the panels that show them (`chat_panel.rs` a project's,
//! `lead_panel.rs` a machine's Lead's), a chat both show (`agent_chat.rs`) with the
//! other folders its threads work in (`folders.rs`), the threads of all projects
//! (`project_threads.rs`), and what the window does for a thread: shows the workspace it
//! works in (`selection.rs`) and what of it the chat asks for (`actions.rs`). Here: which chat
//! shows, and what a chat asks of the window itself.

mod actions;
mod agent_chat;
mod agent_watch;
mod branches;
mod chat_panel;
mod closing;
mod folders;
mod lead_panel;
mod project_picker;
mod project_threads;
mod selection;

use std::path::PathBuf;

use agent_chat_ui::store::AppStore;
use code_code_core::ide::{ProjectEntry, ProjectRef};
use code_code_core::plugin::remote::Opening;
use gpui_kit::*;
use loft_protocol::ThreadId;

pub use chat_panel::ChatPanel;
pub use lead_panel::LeadPanel;
pub use project_threads::{ProjectThreads, ThreadOwner};

pub(super) use lead_panel::ShownLead;

use super::Shell;
use chat_panel::ShownChat;
use crate::ui::prompts;
use crate::workspace::WorkspaceView;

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
    pub fn show_chat_thread(&mut self, project: &ProjectRef, thread: String, cx: &mut Context<Self>) {
        if let Err(error) = self.ide.update(|ide| ide.index_of(project).and_then(|ix| ide.show_chat(Some(ix), Some(thread)))) {
            self.show_error("Could not show the thread", &format!("{error:#}"), cx);
        }
    }

    /// Hide the Chat panel while it shows a chat, else show the chat of the project shown,
    /// which resumes its last conversation when the project shows no thread's workspace.
    pub fn toggle_chat_panel(&mut self, cx: &mut Context<Self>) {
        let (shown, active) = {
            let ide = self.ide.read();
            (ide.chat_shown(), ide.active())
        };
        match (shown, active) {
            (Some(_), _) => self.show_chat(None, cx),
            (None, Some(active)) => {
                if let Err(error) = self.ide.update(|ide| ide.resume_chat(active)) {
                    self.show_error("Could not show the chat", &format!("{error:#}"), cx);
                }
            }
            (None, None) => self.show_error("No chat to show", "Open a project first: its chat's agents work in its folder.", cx),
        }
    }

    /// Ask the user for a folder of `machine` (this one for `None`), where a chat's new
    /// thread is to work: in the system's dialog here, among the machine's folders in a
    /// palette for another machine. `None` when they pick none.
    pub fn choose_folder(&mut self, machine: Option<&str>, window: &mut Window, cx: &mut Context<Self>) -> Task<Option<PathBuf>> {
        let title = prompts::dialog_title(Opening::ChooseFolder.label());
        let Some(machine) = machine else {
            let picked = prompts::pick_paths(&title, true, false, cx);
            return cx.spawn(async move |_, _| picked.await.into_iter().next());
        };
        self.choose_folder_on(machine, window, cx)
    }

    /// Open the artifact titled `title` that thread `thread` of a chat on `machine` (this
    /// one for `None`) published, in the system's browser, from code-code's MCP server
    /// here, which follows its newer versions.
    pub fn open_chat_artifact(&mut self, machine: Option<&str>, thread: &str, title: &str, cx: &mut Context<Self>) {
        let port = self.ide.read().mcp_port();
        match code_code_core::artifacts::name_of(title) {
            Ok(name) => cx.open_url(&code_code_mcp::artifact_url(port, machine, thread, &name)),
            Err(error) => self.show_error("Could not open the artifact", &format!("{error:#}"), cx),
        }
    }

    /// The chat of the project shown, whose switch the title bar shows, and whether the
    /// Chat panel shows it; every project listed, whose chats the panel keeps. A copy tests
    /// run on has none.
    pub(super) fn chats(&self) -> (Option<ShownChat>, bool, Vec<ProjectRef>) {
        let ide = self.ide.read();
        let active = ide.active().map(|ix| (ix, &ide.projects()[ix])).filter(|(_, project)| project.tests_of().is_none());
        let active = active.map(|(index, project)| ShownChat { project: project.reference(), dir: project.dir().to_string_lossy().into_owned(), index });
        let listed = ide.projects().iter().filter(|project| project.tests_of().is_none());
        (active, ide.chat_shown().is_some(), listed.map(ProjectEntry::reference).collect())
    }

    /// Show the Chat panel with the chat of `project`, unless it shows it already.
    pub(super) fn reveal_chat(&mut self, project: &ProjectRef, cx: &mut Context<Self>) {
        let hidden = {
            let ide = self.ide.read();
            ide.index_of(project).ok().filter(|&ix| ide.chat_shown() != Some(ix))
        };
        if let Some(ix) = hidden {
            self.show_chat(Some(ix), cx);
        }
    }

    /// Start a new thread in the chat of `project`, showing the project and its chat,
    /// whether it was shown or not.
    pub(super) fn new_chat_thread(&mut self, project: &ProjectRef, cx: &mut Context<Self>) {
        self.chat.update(cx, |panel, cx| {
            if !panel.start_new_thread(project, cx) {
                panel.new_when_shown(project.clone(), None);
            }
        });
        self.reveal_chat(project, cx);
    }

    /// The thread `closed`, which the chat of `project` showed, closes, and its `store`
    /// shows none: show another of its active threads, else the first of the other projects,
    /// once the chat's update is over.
    fn after_thread_closed(&mut self, project: &ProjectRef, closed: &ThreadId, store: &Entity<AppStore>, cx: &mut Context<Self>) {
        let shown = {
            let ide = self.ide.read();
            ide.chat_shown().map(|ix| ide.projects()[ix].reference())
        };
        if shown.as_ref() != Some(project) || store.read(cx).selected.is_some() {
            return;
        }
        let next = store.read(cx).active_threads().first().map(|(active, _)| active.id.clone());
        match next {
            Some(next) => store.update(cx, |store, cx| store.select_next(next, cx)),
            None => {
                let (threads, project, closed, store) = (self.threads.clone(), project.clone(), closed.clone(), store.clone());
                cx.defer(move |cx| threads.update(cx, |threads, cx| threads.show_after(&project, &closed, &store, cx)));
            }
        }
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
