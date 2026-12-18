//! What a chat asks the window to do for one of its threads: open a file it names, show
//! its changes or a subagent, run a command. A project's chat's is done in the workspace
//! that thread works in as it was when asked, found by the project and the thread, never
//! by what the window shows: one asked of a thread the chat no longer shows by the time
//! its workspace is found shows nothing, and is not done elsewhere; a command runs there
//! whatever shows. A Lead's, whose threads belong to no project, is done in the project
//! holding the thread's folder.

use std::path::{Path, PathBuf};

use agent_chat_ui::panel::agent::AgentView;
use agent_chat_ui::store::AppStore;
use code_code_core::Ide;
use code_code_core::ide::{ResolvedWorkspace, WorkspaceRequest};
use code_code_core::state::ChatProject;
use code_code_core::workspace::Command;
use gpui_kit::*;
use loft_protocol::ThreadId;

use super::Shell;
use super::thread_selection::ShownThread;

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
    Changes(Option<PathBuf>),
    /// A subagent of the thread, in a tab of the editor area.
    Subagent(Entity<AgentView>),
}

impl ChatAction {
    /// What failed, for the error shown when it cannot be done.
    fn failure(&self) -> &'static str {
        match self {
            ChatAction::Show(Showing::File(_)) => "Could not open the file",
            ChatAction::Show(Showing::Changes(_)) => "Could not show the changes",
            ChatAction::Show(Showing::Subagent(_)) => "Could not show the subagent",
            ChatAction::Run { .. } => "Could not open a terminal",
        }
    }
}

/// The thread of a project's chat an action was asked of, as the chat kept it then.
pub(super) struct ChatTarget {
    pub(super) owner: ChatProject,
    pub(super) thread: ThreadId,
    /// Where it worked then.
    pub(super) shown: ShownThread,
}

impl ChatTarget {
    /// The thread `thread` of the chat of `owner`, as its `store` keeps it now.
    pub(super) fn of(owner: ChatProject, thread: &ThreadId, store: &AppStore) -> Self {
        let shown = ShownThread::of(store.workspace.threads.iter().find(|listed| listed.id == *thread));
        Self { owner, thread: thread.clone(), shown }
    }
}

impl Shell {
    /// Do `action`, asked by the chat of a project for its thread `target`, in the
    /// workspace that thread works in.
    pub(super) fn chat_action(&mut self, target: ChatTarget, action: ChatAction, window: &mut Window, cx: &mut Context<Self>) {
        let request = match &target.shown {
            ShownThread::Original => WorkspaceRequest::Original(target.owner.clone()),
            ShownThread::Own(binding) => WorkspaceRequest::Bound { owner: target.owner.clone(), binding: Box::new(binding.clone()) },
            ShownThread::Pending(_) => {
                self.show_error(action.failure(), "This thread's workspace is not made yet: it is once its first message is sent.", cx);
                return;
            }
        };
        let ide = self.ide.clone();
        cx.spawn_in(window, async move |this, cx| {
            let resolved = Ide::resolve_workspace(&ide, request).await;
            let _ = this.update_in(cx, |this, window, cx| match resolved {
                Ok(resolved) => this.act_in(&target, &resolved, action, window, cx),
                Err(error) => this.show_error(action.failure(), &format!("{error:#}"), cx),
            });
        })
        .detach();
    }

    /// Do `action` in `resolved`, the workspace of `target`: a command runs there; what
    /// is shown shows there, the project showing it, while the chat still shows the
    /// thread.
    fn act_in(&mut self, target: &ChatTarget, resolved: &ResolvedWorkspace, action: ChatAction, window: &mut Window, cx: &mut Context<Self>) {
        let showing = match action {
            ChatAction::Run { title, command } => {
                let running = resolved.handle.send(Command::RunInNewTerminal { title, command });
                cx.spawn(async move |this, cx| {
                    if let Err(error) = running.await {
                        let _ = this.update(cx, |this, cx| this.show_error("Could not open a terminal", &format!("{error:#}"), cx));
                    }
                })
                .detach();
                None
            }
            ChatAction::Show(showing) => Some(showing),
        };
        if !self.chat.read(cx).shows_thread(&target.owner, &target.thread, cx) {
            return;
        }
        if self.ide.read().current().map(|handle| handle.id()) != Some(resolved.handle.id()) {
            self.selection += 1;
            if let Err(error) = self.ide.update(|ide| ide.present(resolved)) {
                self.show_error("Could not show the thread's workspace", &format!("{error:#}"), cx);
                return;
            }
            self.notice = None;
            self.sync(window, cx);
        }
        let (Some(showing), Some(view)) = (showing, self.views.get(&resolved.handle.id()).cloned()) else {
            return;
        };
        match showing {
            Showing::File(path) => view.update(cx, |view, cx| view.open_file(path, window, cx)),
            Showing::Changes(first) => view.update(cx, |view, cx| view.show_changes(first, cx)),
            Showing::Subagent(subagent) => view.update(cx, |view, cx| view.show_subagent(subagent, cx)),
        }
    }

    /// Do `action`, asked by the Lead's chat of `machine` (this one for `None`) for a
    /// thread working in `dir`, in the project there that holds that folder.
    pub(super) fn lead_action(&mut self, machine: Option<&str>, dir: &Path, action: ChatAction, window: &mut Window, cx: &mut Context<Self>) {
        match action {
            ChatAction::Show(Showing::File(path)) => self.open_chat_file(machine, dir, path, window, cx),
            ChatAction::Show(Showing::Changes(first)) => self.show_chat_changes(machine, dir, first, window, cx),
            ChatAction::Show(Showing::Subagent(subagent)) => self.open_chat_subagent(machine, dir, subagent, window, cx),
            ChatAction::Run { title, command } => self.run_chat_command(machine, dir, title, command, window, cx),
        }
    }
}
