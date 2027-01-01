//! What the chats ask the window to do, and what is done with their threads from outside
//! them: opening a file an agent names, starting, showing and closing threads.

use std::collections::VecDeque;
use std::path::{Path, PathBuf};
use std::time::Duration;

use agent_chat_model::closing::Question;
use agent_chat_model::renaming::new_title;
use agent_chat_tui::{Action as ChatAction, PopupOf, StoreEvent};
use code_code_chat::branches;
use code_code_core::Ide;
use code_code_core::ide::{ProjectRef, ResolvedWorkspace};
use code_code_core::runtime;
use code_code_core::state::RightPanelTab;
use code_code_core::workspace::Command;
use loft_protocol::ThreadId;

use super::{App, Message};
use crate::chats::{ChatOf, Chats, shown_thread};
use crate::layout::Panel;
use crate::overlays::{MenuOf, Prompt};

/// What of a thread's workspace a chat asks to show.
#[derive(Clone)]
enum Showing {
    /// The file at this path.
    File(PathBuf),
    /// The Changes tab.
    Changes,
}

impl App {
    pub fn chats(&mut self) -> &mut Chats {
        &mut self.chats
    }

    /// Do what the chats asked for since the last time; whether they asked for anything.
    pub(super) fn follow_chats(&mut self) -> bool {
        let asked = self.chats.take_events();
        let any = !asked.is_empty();
        for (of, event) in asked {
            self.do_for_chat(of, event);
        }
        any
    }

    /// Draw again when what a chat shows changes by itself: how long a turn takes.
    pub(super) fn wake_for_chats(&mut self) {
        let panels: Vec<Panel> = self.layout.panels.iter().map(|(panel, _)| *panel).collect();
        self.wake = self.chats.wake_after(panels.into_iter()).map(|after: Duration| {
            let messages = self.messages.clone();
            runtime::spawn(async move {
                runtime::sleep(after).await;
                let _ = messages.send(Message::Redraw).await;
            })
        });
    }

    fn do_for_chat(&mut self, of: ChatOf, event: StoreEvent) {
        match event {
            StoreEvent::ActiveThreadClosed(id) => self.show_after_closing(&of, &id),
            StoreEvent::CloseThread(id) => self.close_thread(of, id),
            StoreEvent::CloseIdle(threads) => {
                // The chat may have come back to one since it asked.
                let shown = self.chats.chat(&of).and_then(|chat| chat.store.selected().cloned());
                let left = threads.into_iter().filter(|id| Some(id) != shown.as_ref());
                self.close_idle_threads(left.map(|id| (of.clone(), id)).collect());
            }
            StoreEvent::ShowThreadMenu(id, at) => self.show_menu(MenuOf::Thread(of, id), at),
            StoreEvent::SelectWorkspace(id) => {
                if let ChatOf::Project(project) = of {
                    self.show_thread_workspace(project, id);
                }
            }
            StoreEvent::ConfigureThread(request) => {
                if let ChatOf::Project(project) = of {
                    self.configure_thread(project, request);
                }
            }
            StoreEvent::OpenFile { thread, path } => {
                let folder = self.folder_of(&of, &thread);
                if let Some(folder) = folder {
                    self.show_of_thread(of, thread, folder.clone(), Showing::File(folder.join(path)));
                }
            }
            StoreEvent::ShowChanges(thread) => {
                let folder = self.folder_of(&of, &thread);
                if let Some(folder) = folder {
                    self.show_of_thread(of, thread, folder, Showing::Changes);
                }
            }
            StoreEvent::SwitchBranch { thread, revision, branch } => self.switch_branch(&of, thread, revision, branch),
            StoreEvent::OpenArtifact { thread, title } => self.offer_artifact(&of, &thread, &title),
            StoreEvent::OpenThread { thread, project_path } => {
                let project = ProjectRef { path: project_path.into(), machine: of.machine().clone() };
                self.show_thread(ChatOf::Project(project), thread);
            }
            StoreEvent::Notify { message, error: true } => self.tell("The chat reports a problem", message),
            StoreEvent::Notify { message, error: false } => self.tell("Chat", message),
            StoreEvent::Copy(text) => self.copy(text),
            // The chat puts these back in its composer itself.
            StoreEvent::Unsent(_) => {}
        }
    }

    /// The folder the thread `id` of the chat of `of` works in.
    fn folder_of(&mut self, of: &ChatOf, id: &ThreadId) -> Option<PathBuf> {
        self.chats.chat(of)?.store.thread(id).map(|thread| PathBuf::from(&thread.cwd))
    }

    /// Switch the folder `thread` of the chat of `of` works in to `branch`, unless a document
    /// of it open here has unsaved changes.
    fn switch_branch(&mut self, of: &ChatOf, thread: ThreadId, revision: u64, branch: String) {
        let ChatOf::Project(project) = of else {
            return;
        };
        let ix = self.ide.read().index_of(project);
        let Ok(ix) = ix else {
            return;
        };
        self.after(branches::thread_branch(&self.ide, ix, thread, revision, branch), |app, switched| {
            if let Err(error) = switched {
                app.tell("Could not switch the branch", format!("{error:#}"));
            }
        });
    }

    /// Show `showing` of `thread`, which works in `folder`: of a project's chat, in the
    /// workspace that thread works in; of a Lead's, in the project that holds it.
    fn show_of_thread(&mut self, of: ChatOf, thread: ThreadId, folder: PathBuf, showing: Showing) {
        match of {
            ChatOf::Project(project) => self.show_in_thread_workspace(project, thread, showing),
            ChatOf::Lead(machine) => self.show_for_lead(machine.as_deref(), &folder, showing),
        }
    }

    fn show_in_thread_workspace(&mut self, project: ProjectRef, thread: ThreadId, showing: Showing) {
        let of = ChatOf::Project(project.clone());
        let request = self.chats.chat(&of).and_then(|chat| shown_thread(&chat.store, &thread).request(project));
        let Some(request) = request else {
            return self.tell("Could not show it", "This thread's workspace is not available yet.");
        };
        let generation = self.ide.read().selection_generation();
        let ide = self.ide.clone();
        let resolving = async move { Ide::resolve_workspace(&ide, request).await };
        self.after(resolving, move |app, resolved| match resolved {
            Ok(resolved) if app.still_shows(generation, &of, &thread, &resolved) => app.show(showing),
            Ok(_) => {}
            Err(error) => app.tell("Could not show it", format!("{error:#}")),
        });
    }

    /// Whether the window still shows `thread` of the chat of `of` with its workspace,
    /// `resolved`, as it did at `generation`.
    fn still_shows(&mut self, generation: u64, of: &ChatOf, thread: &ThreadId, resolved: &ResolvedWorkspace) -> bool {
        let requested = self.chats.chat(of).is_some_and(|chat| chat.store.requested_thread() == Some(thread));
        let ide = self.ide.read();
        requested && ide.selection_generation() == generation && ide.current().map(|handle| handle.id()) == Some(resolved.handle.id())
    }

    /// Show `showing`, asked for by the Lead of `machine` for a thread working in `folder`,
    /// in the project of that machine that holds it. A file outside the projects opens in
    /// the one that serves the folder.
    fn show_for_lead(&mut self, machine: Option<&str>, folder: &Path, showing: Showing) {
        let place = {
            let ide = self.ide.read();
            match &showing {
                Showing::File(path) => ide.project_holding(machine, path).or_else(|| ide.project_serving_chat(machine, folder)),
                Showing::Changes => ide.project_holding(machine, folder),
            }
        };
        let Some(ix) = place else {
            return self.tell("Could not show it", format!("{} is in no project open in code-code", folder.display()));
        };
        if self.ide.read().active() != Some(ix) {
            let activated = self.ide.update(|ide| ide.activate(ix));
            if let Err(error) = activated {
                return self.tell("Could not open the project", format!("{error:#}"));
            }
            self.sync();
        }
        self.show(showing);
    }

    fn show(&mut self, showing: Showing) {
        match showing {
            Showing::File(path) => self.send(Command::OpenFile { path, focus: true }),
            Showing::Changes => self.show_right_tab(RightPanelTab::Changes),
        }
    }

    /// Say where the artifact `title` that `thread` published opens, and copy it: a browser
    /// opened here may be on another machine than the user.
    fn offer_artifact(&mut self, of: &ChatOf, thread: &ThreadId, title: &str) {
        let port = self.ide.read().mcp_port();
        match code_code_core::artifacts::name_of(title) {
            Ok(name) => {
                let url = code_code_mcp::artifact_url(port, of.machine().as_deref(), &thread.0, &name);
                self.copy(url.clone());
                self.tell(format!("{title}: its address is copied"), url);
            }
            Err(error) => self.tell("Could not open the artifact", format!("{error:#}")),
        }
    }

    // The threads.

    /// Close the thread `id` of the chat of `of` with everything it started, asking first when
    /// something of it still runs. It leaves the lists at once, and comes back when it stays
    /// open.
    pub(super) fn close_thread(&mut self, of: ChatOf, id: ThreadId) {
        self.chats.starts_closing(&of, &id);
        self.closing(of, id, false, |app, of, id, running| {
            if running.is_empty() {
                return;
            }
            let question = Question::new(&app.chats.title_of(&of, &id), running);
            let lines = question.running.iter().map(|line| format!("• {line}"));
            let detail: Vec<String> = std::iter::once(question.detail.to_string()).chain(lines).collect();
            app.ask(Prompt::confirm(question.title, &detail.join("\n"), &["Close Thread", "Keep Open"], move |app, button| {
                if button == 0 {
                    app.chats.starts_closing(&of, &id);
                    app.closing(of, id, true, |_, _, _, _| {});
                }
            }));
        });
    }

    /// Ask for a new title of the thread `id` of the chat of `of`, open here or not.
    pub(super) fn ask_for_new_title(&mut self, of: ChatOf, id: ThreadId) {
        let current = self.chats.title_of(&of, &id);
        let question = format!("Rename {current}");
        self.ask(Prompt::text(question, &current.clone(), move |app, typed| {
            if let Some(title) = new_title(&current, &typed) {
                app.rename_thread(of, id, title);
            }
        }));
    }

    /// Call the thread `id` of the chat of `of` `title`, which the lists show at once; it has
    /// its title of before again when its host does not take that.
    fn rename_thread(&mut self, of: ChatOf, id: ThreadId, title: String) {
        let Some(renaming) = self.chats.rename_thread(&of, &id, title) else {
            return self.tell("Could not rename the thread", "Its machine is not connected.");
        };
        self.after(renaming, move |app, answer| {
            app.chats.answered_rename(&of, &id, answer.is_ok());
            if let Err(error) = answer {
                app.tell("Could not rename the thread", error);
            }
        });
    }

    /// Close `threads`, which leave the lists together and close one after the other: two may
    /// share a workspace, which ends with the last. One of which something still runs stays
    /// open.
    pub(super) fn close_idle_threads(&mut self, threads: VecDeque<(ChatOf, ThreadId)>) {
        for (of, id) in &threads {
            self.chats.starts_closing(of, id);
        }
        self.close_next_idle(threads);
    }

    /// Close the first of `threads`, whose closes started, then the others; one opened again
    /// meanwhile stays open.
    fn close_next_idle(&mut self, mut threads: VecDeque<(ChatOf, ThreadId)>) {
        while let Some((of, id)) = threads.pop_front() {
            if self.chats.close_is_wanted(&of, &id) {
                return self.closing(of, id, false, move |app, _, _, _| app.close_next_idle(threads));
            }
            self.chats.answered_close(&of, &id, false);
        }
    }

    /// Close the thread `id` of the chat of `of`, whose close started, on its machine, ending
    /// what still runs of it when `stop`; `then` runs with what still does, for which it stays
    /// open.
    fn closing(&mut self, of: ChatOf, id: ThreadId, stop: bool, then: impl FnOnce(&mut App, ChatOf, ThreadId, Vec<String>) + 'static) {
        let Some(closing) = self.chats.close_thread(&of, &id, stop) else {
            self.chats.answered_close(&of, &id, false);
            return then(self, of, id, Vec::new());
        };
        self.after(closing, move |app, answer| {
            app.chats.answered_close(&of, &id, answer.as_ref().is_ok_and(Vec::is_empty));
            if let Some((of, id)) = app.chats.stays_open() {
                app.show_thread(of, id);
            }
            let running = answer.unwrap_or_else(|error| {
                app.tell("Could not close the thread", format!("{error:#}"));
                Vec::new()
            });
            then(app, of, id, running);
        });
    }

    /// The thread `closed` of the chat of `of` was closed, or is to. When that chat is the one in its
    /// panel and shows none now, show another of its active threads, else one of the other
    /// projects, or hide the panel. A Lead's chat lists all its threads instead.
    fn show_after_closing(&mut self, of: &ChatOf, closed: &ThreadId) {
        let is_shown = matches!(of, ChatOf::Lead(_)) || self.chats.shown_in(Panel::Chat).as_ref() == Some(of);
        let Some(chat) = self.chats.chat(of).filter(|chat| is_shown && chat.store.selected().is_none()) else {
            return;
        };
        if let Some(next) = chat.store.used_last(closed) {
            chat.store.select_thread(next.clone());
            return self.chats.stands_in(of.clone(), closed.clone(), Some((of.clone(), next)));
        }
        if matches!(of, ChatOf::Lead(_)) {
            chat.perform(ChatAction::Open(PopupOf::Threads));
            return self.chats.stands_in(of.clone(), closed.clone(), None);
        }
        // The host may still list here those that closed with it, which the chat heard of.
        let mut rows = self.chats.active_threads();
        if let Some(chat) = self.chats.chat(of) {
            let is_closed = |id: &ThreadId| chat.store.thread(id).is_some_and(|thread| thread.active_at_ms == Some(0));
            rows.retain(|row| row.of.machine() != of.machine() || (row.dot.id != *closed && !is_closed(&row.dot.id)));
        }
        let next = rows.into_iter().find(|row| matches!(row.of, ChatOf::Project(_))).map(|row| (row.of, row.dot.id));
        self.chats.stands_in(of.clone(), closed.clone(), next.clone());
        match next {
            Some((of, id)) => self.show_thread(of, id),
            None => self.show_chat(None),
        }
    }

    /// Show the thread `id` of the chat of `of`, in its panel.
    pub(super) fn show_thread(&mut self, of: ChatOf, id: ThreadId) {
        let panel = match of {
            ChatOf::Lead(_) => Panel::Lead,
            ChatOf::Project(_) => Panel::Chat,
        };
        self.chats.chose(&of);
        let shown = match of {
            ChatOf::Lead(machine) => self.chats.show_in_lead(&machine, id).and_then(|()| self.ide.update(|ide| ide.show_lead(machine.as_deref()))),
            ChatOf::Project(project) => self.ide.update(|ide| ide.index_of(&project).and_then(|ix| ide.show_chat(Some(ix), Some(id.0)))),
        };
        if let Err(error) = shown {
            self.tell("Could not show the thread", format!("{error:#}"));
        }
        self.sync();
        self.focus_panel(panel);
    }

    /// Show the chat of the project at `ix`, or hide the Chat panel for `None`.
    pub(super) fn show_chat(&mut self, ix: Option<usize>) {
        let changed = self.ide.update(|ide| ide.show_chat(ix, None));
        if let Err(error) = changed {
            self.tell("Could not show the chat", format!("{error:#}"));
        }
        self.sync();
    }

    /// Show the chat of the project at `ix` at its last conversation.
    pub(super) fn resume_chat(&mut self, ix: usize) {
        let shown = self.ide.update(|ide| ide.resume_chat(ix));
        if let Err(error) = shown {
            self.tell("Could not show the chat", format!("{error:#}"));
        }
        self.sync();
    }

    /// Start a new thread in the chat of `project`, showing both.
    pub(super) fn new_thread(&mut self, project: ProjectRef) {
        let ix = self.ide.read().index_of(&project);
        let Ok(ix) = ix else {
            return;
        };
        if self.ide.read().chat_shown() != Some(ix) {
            self.show_chat(Some(ix));
        }
        if let Some(chat) = self.chats.chat(&ChatOf::Project(project)) {
            chat.store.new_thread();
        }
        self.focus_panel(Panel::Chat);
    }

    pub(super) fn show_lead(&mut self, machine: Option<&str>) {
        let shown = self.ide.update(|ide| ide.show_lead(machine));
        if let Err(error) = shown {
            self.tell("Could not show the Lead", format!("{error:#}"));
        }
        self.sync();
        self.focus_panel(Panel::Lead);
    }
}
