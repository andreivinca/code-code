//! What a chat asks the window to do for one of its threads: open a file it names, show
//! its changes or a subagent, run a command. A project's chat's is done in the workspace
//! that thread works in as it was when asked, found by the project and the thread, never
//! by what the window shows: one asked of a thread the chat no longer shows by the time
//! its workspace is found shows nothing, and is not done elsewhere; a command runs there
//! whatever shows. A Lead's, whose threads belong to no project, is done in the project
//! holding the thread's folder.

use std::path::{Path, PathBuf};

use agent_chat_ui::panel::agent::AgentView;
use agent_chat_ui::store::{AppStore, StoreEvent};
use code_code_chat::changes::{Since, past_turn};
use code_code_chat::shown::ShownThread;
use code_code_core::Ide;
use code_code_core::handle::WorkspaceHandle;
use code_code_core::ide::{ProjectRef, ResolvedWorkspace};
use code_code_core::workspace::Command;
use gpui_kit::*;
use loft_protocol::{ThreadId, TurnId};

use super::selection::shown_thread;
use crate::shell::Shell;
use crate::workspace::WorkspaceView;

/// What a chat asks the window to do.
pub(super) enum ChatAction {
    /// Show something of the thread's workspace.
    Show(Showing),
    /// Run `command` in a new terminal titled `title`.
    Run { title: String, command: String },
}

/// What of a thread's workspace a chat asks to show.
pub(super) enum Showing {
    /// The file at this path, opened in the editor.
    File(PathBuf),
    /// The Changes tab, this file's diff open (the first file's for `None`).
    /// The changes are those since `since`.
    Changes { since: Since, first: Option<PathBuf> },
    /// A subagent of the thread, in a tab of the editor area.
    Subagent(Entity<AgentView>),
}

impl Showing {
    /// Show it in `view`.
    fn show_in(self, view: &Entity<WorkspaceView>, window: &mut Window, cx: &mut App) {
        view.update(cx, |view, cx| match self {
            Showing::File(path) => view.open_file(path, window, cx),
            Showing::Changes { since, first } => view.show_changes(since, first, cx),
            Showing::Subagent(subagent) => view.show_subagent(subagent, cx),
        });
    }
}

impl ChatAction {
    /// What `event` of the chat's `store` asks of one of its threads: that thread and
    /// what to do for it; `None` for an event that asks for nothing of its workspace.
    pub(super) fn asked(event: &StoreEvent, store: &Entity<AppStore>, cx: &mut App) -> Option<(ThreadId, Self)> {
        let folder = |thread: &ThreadId, cx: &App| store.read(cx).thread_cwd(thread, cx).map(PathBuf::from);
        let (thread, action) = match event {
            StoreEvent::OpenFile { thread_id, rel_path } | StoreEvent::OpenTurnDiff { thread_id, path: Some(rel_path), .. } => {
                (thread_id, ChatAction::Show(Showing::File(folder(thread_id, cx)?.join(rel_path))))
            }
            StoreEvent::OpenTurnDiff { thread_id, turn_id, path: None } => {
                let folder = folder(thread_id, cx)?;
                let first = first_change(store, thread_id, turn_id, cx).map(|rel_path| folder.join(rel_path));
                (thread_id, ChatAction::Show(Showing::Changes { since: since_turn(store, thread_id, turn_id, cx), first }))
            }
            StoreEvent::ShowChanges { thread_id } => (thread_id, ChatAction::Show(Showing::Changes { since: Since::Commit, first: None })),
            StoreEvent::OpenAgent { thread_id, item_id } => {
                let subagent = cx.new(|cx| AgentView::new(store.clone(), thread_id.clone(), item_id.clone(), cx));
                (thread_id, ChatAction::Show(Showing::Subagent(subagent)))
            }
            StoreEvent::RunCommand { thread_id, title, command } => (thread_id, ChatAction::Run { title: title.clone(), command: command.clone() }),
            _ => return None,
        };
        Some((thread.clone(), action))
    }

    /// What failed, for the error shown when it cannot be done.
    fn failure(&self) -> &'static str {
        match self {
            ChatAction::Show(Showing::File(_)) => "Could not open the file",
            ChatAction::Show(Showing::Changes { .. }) => "Could not show the changes",
            ChatAction::Show(Showing::Subagent(_)) => "Could not show the subagent",
            ChatAction::Run { .. } => "Could not open a terminal",
        }
    }
}

/// The first file turn `turn` of thread `thread` of `store` changed, relative to the
/// thread's folder, as its changed-files card lists them.
fn first_change(store: &Entity<AppStore>, thread: &ThreadId, turn: &TurnId, cx: &App) -> Option<String> {
    let thread = store.read(cx).threads.get(thread)?.read(cx);
    let turn = thread.model.as_ref()?.turns.iter().find(|listed| listed.id == *turn)?;
    Some(turn.changes.as_ref()?.first()?.path.clone())
}

/// The choice of Changes that shows what turn `turn` of thread `thread` of `store` edited:
/// the last commit for a turn without checkpoints, as outside Git.
fn since_turn(store: &Entity<AppStore>, thread: &ThreadId, turn: &TurnId, cx: &App) -> Since {
    let thread = store.read(cx).threads.get(thread).map(|thread| thread.read(cx));
    let past = thread.and_then(|thread| past_turn(thread.model.as_ref()?, turn));
    past.map_or(Since::Commit, Since::Turn)
}

/// The thread of a project's chat an action was asked of, as the chat kept it then.
pub(super) struct ChatTarget {
    pub(super) owner: ProjectRef,
    pub(super) thread: ThreadId,
    /// Where it worked then.
    pub(super) shown: ShownThread,
    store: WeakEntity<AppStore>,
}

impl ChatTarget {
    /// The thread `thread` of the chat of `owner`, as its `store` keeps it now.
    pub(super) fn of(owner: ProjectRef, thread: &ThreadId, store: &Entity<AppStore>, cx: &App) -> Self {
        let shown = shown_thread(store.read(cx), thread);
        Self { owner, thread: thread.clone(), shown, store: store.downgrade() }
    }
}

impl Shell {
    /// Do `action`, asked by the chat of a project for its thread `target`, in the
    /// workspace that thread works in.
    pub(super) fn chat_action(&mut self, target: ChatTarget, action: ChatAction, window: &mut Window, cx: &mut Context<Self>) {
        let Some(request) = target.shown.request(target.owner.clone()) else {
            self.show_error(action.failure(), "This thread's workspace is not available yet.", cx);
            return;
        };
        let generation = self.ide.read().selection_generation();
        let ide = self.ide.clone();
        cx.spawn_in(window, async move |this, cx| {
            let resolved = Ide::resolve_workspace(&ide, request).await;
            let _ = this.update_in(cx, |this, window, cx| match resolved {
                Ok(resolved) => this.act_in(generation, &target, &resolved, action, window, cx),
                Err(error) => this.show_error(action.failure(), &format!("{error:#}"), cx),
            });
        })
        .detach();
    }

    /// Do `action` in `resolved`, the workspace of `target`: a command runs there; what
    /// is shown shows there, the project showing it, while the chat still shows the
    /// thread.
    fn act_in(&mut self, generation: u64, target: &ChatTarget, resolved: &ResolvedWorkspace, action: ChatAction, window: &mut Window, cx: &mut Context<Self>) {
        let Some(store) = target.store.upgrade() else {
            return;
        };
        if shown_thread(store.read(cx), &target.thread) != target.shown || self.ide.read().validate_workspace(resolved).is_err() {
            self.show_error(action.failure(), "The thread's workspace changed. Try again.", cx);
            return;
        }
        let showing = match action {
            ChatAction::Run { title, command } => {
                self.run_in_terminal(&resolved.handle, title, command, cx);
                return;
            }
            ChatAction::Show(showing) => showing,
        };
        if self.ide.read().selection_generation() != generation
            || self.ide.read().current().map(|handle| handle.id()) != Some(resolved.handle.id())
            || !self.chat.read(cx).shows_thread(&target.owner, &target.thread, cx)
            || store.read(cx).requested_thread() != Some(&target.thread)
        {
            return;
        }
        if let Some(view) = self.views.get(&resolved.handle.id()) {
            showing.show_in(view, window, cx);
        }
    }

    /// Do `action`, asked by the Lead's chat of `machine` (this one for `None`) for a
    /// thread working in `dir`, in a project of that machine, showing the project: the one
    /// that holds the file or the folder. A file outside the projects (like a temporary
    /// one) opens in the project that serves the folder, where a command runs too; a
    /// subagent of a folder no project holds shows beside what the window shows.
    pub(super) fn lead_action(&mut self, machine: Option<&str>, dir: &Path, action: ChatAction, window: &mut Window, cx: &mut Context<Self>) {
        let place = {
            let ide = self.ide.read();
            match &action {
                ChatAction::Show(Showing::File(path)) => ide.project_holding(machine, path).or_else(|| ide.project_serving_chat(machine, dir)),
                ChatAction::Show(_) => ide.project_holding(machine, dir),
                ChatAction::Run { .. } => ide.project_serving_chat(machine, dir),
            }
        };
        match (place, &action) {
            (Some(ix), _) => self.activate(ix, window, cx),
            (None, ChatAction::Show(Showing::Subagent(_))) => {}
            (None, ChatAction::Show(Showing::Changes { .. })) => {
                self.show_error(action.failure(), &format!("{} is in no project open in code-code", dir.display()), cx);
                return;
            }
            (None, _) => {
                self.show_error(action.failure(), &format!("No project is open on {}", machine.unwrap_or("this computer")), cx);
                return;
            }
        }
        match action {
            ChatAction::Show(showing) => {
                if let Some(view) = self.current_view() {
                    showing.show_in(&view, window, cx);
                }
            }
            ChatAction::Run { title, command } => {
                let workspace = {
                    let ide = self.ide.read();
                    place.and_then(|ix| ide.projects()[ix].handle(ide.frontend()))
                };
                if let Some(workspace) = workspace {
                    self.run_in_terminal(&workspace, title, command, cx);
                }
            }
        }
    }

    /// Run `command` in a new terminal of `workspace` titled `title`; a toast says why
    /// when it cannot.
    fn run_in_terminal(&self, workspace: &WorkspaceHandle, title: String, command: String, cx: &mut Context<Self>) {
        let running = workspace.send(Command::RunInNewTerminal { title, command });
        cx.spawn(async move |this, cx| {
            if let Err(error) = running.await {
                let _ = this.update(cx, |this, cx| this.show_error("Could not open a terminal", &format!("{error:#}"), cx));
            }
        })
        .detach();
    }
}
