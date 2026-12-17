//! Which workspace a project shows with the thread its chat shows: the thread's own,
//! when its chat bound it to one, else the project's original. A thread whose
//! workspace cannot show yet (its worktree is made when its first message is sent) or
//! at all shows a notice in place of the project's editors, never the original's files
//! beside it. A new thread working in the original, which may still move to a worktree
//! of its own, shows a bar above the editors that moves it. The chat says which thread it shows; the window alone decides what the
//! project shows, so a thread's work in the background never takes the user there.

use std::rc::Rc;

use agent_chat_ui::store::AppStore;
use code_code_chat::bindings;
use code_code_core::ide::{BindingState, ThreadBinding};
use code_code_core::state::ChatProject;
use gpui_kit::*;
use loft_protocol::{ThreadId, ThreadWorkspace};

use super::Shell;
use super::chat::chat_project;
use crate::workspace::{NoticeAction, ThreadNotice};

/// Where the thread a project's chat shows works, as the project shows it.
#[derive(Clone, Debug, PartialEq)]
pub(super) enum ShownThread {
    /// In the project's original workspace: the chat shows its list, or a thread bound
    /// to none or to the original.
    Original,
    /// In the project's original workspace, until its first message, when it may move
    /// to a worktree of its own from the commit pinned when it was made.
    Movable(ThreadBinding),
    /// In the workspace of its own its chat bound it to.
    Own(ThreadBinding),
    /// In one that cannot show now: a worktree made when its first message is sent, or
    /// a workspace that cannot be opened.
    Pending(ThreadBinding),
}

impl ShownThread {
    /// Where `thread`, as the chat's host keeps it, works; the original's for none.
    pub(super) fn of(thread: Option<&loft_protocol::Thread>) -> Self {
        let Some(thread) = thread else {
            return ShownThread::Original;
        };
        let movable = thread.checkout_origin.is_some() && thread.started_at_ms.is_none() && thread.workspace == ThreadWorkspace::Local;
        match bindings::binding_of(thread) {
            None => ShownThread::Original,
            Some(binding) if binding.state != BindingState::Ready => ShownThread::Pending(binding),
            Some(binding) if binding.shares_original() && movable => ShownThread::Movable(binding),
            Some(binding) if binding.shares_original() => ShownThread::Original,
            Some(binding) => ShownThread::Own(binding),
        }
    }

    /// What shows in place of the project's editors while the thread's workspace cannot
    /// show, or above them while it may move to a worktree; its buttons ask the chat's
    /// `store` to make the worktree now, or to have the thread work in the project or in
    /// a worktree instead.
    pub(super) fn notice(&self, store: &Entity<AppStore>) -> Option<Rc<ThreadNotice>> {
        let binding = match self {
            ShownThread::Original | ShownThread::Own(_) => return None,
            ShownThread::Movable(binding) | ShownThread::Pending(binding) => binding,
        };
        let thread = ThreadId(binding.thread.clone());
        let notice = match (&binding.state, &binding.checkout) {
            (BindingState::Ready, Some(checkout)) => ThreadNotice {
                title: format!("This thread works in the project's files, on {}", checkout.base_branch).into(),
                detail: format!("Until its first message it can work in worktree {} instead, made from {} at {}.", checkout.name, checkout.base_branch, short(&checkout.base_oid)).into(),
                actions: vec![action("Work in a Worktree Instead", store, thread, |store, thread, cx| store.set_thread_workspace(thread, true, cx))],
                replaces_editors: false,
            },
            (BindingState::Draft, Some(checkout)) => ThreadNotice {
                title: format!("This thread will work in worktree {}", checkout.name).into(),
                detail: format!(
                    "It is made from {} at {} when the thread's first message is sent, without the project's uncommitted changes.",
                    checkout.base_branch,
                    short(&checkout.base_oid)
                )
                .into(),
                actions: vec![
                    action("Open IDE", store, thread.clone(), |store, thread, cx| store.prepare_thread_workspace(thread, cx)),
                    action("Work in the Project Instead", store, thread, |store, thread, cx| store.set_thread_workspace(thread, false, cx)),
                ],
                replaces_editors: true,
            },
            (BindingState::Draft, None) => {
                ThreadNotice { title: "This thread's workspace is made when its first message is sent".into(), detail: SharedString::default(), actions: Vec::new(), replaces_editors: true }
            }
            (BindingState::Unavailable(reason), _) => ThreadNotice { title: "This thread's workspace cannot be opened".into(), detail: reason.clone().into(), actions: Vec::new(), replaces_editors: true },
            (BindingState::Ready, None) => return None,
        };
        Some(Rc::new(notice))
    }
}

/// A button that has `store` do `run` with `thread`.
fn action(label: &'static str, store: &Entity<AppStore>, thread: ThreadId, run: fn(&mut AppStore, ThreadId, &mut Context<AppStore>)) -> NoticeAction {
    let store = store.downgrade();
    NoticeAction {
        label: label.into(),
        run: Rc::new(move |cx| {
            let _ = store.update(cx, |store, cx| run(store, thread.clone(), cx));
        }),
    }
}

/// The first characters of commit `oid`, as Git shows it short.
fn short(oid: &str) -> &str {
    oid.get(..7).unwrap_or(oid)
}

impl Shell {
    /// The chat of `project` shows a thread that works in `shown`: while the project
    /// shows, show it with that workspace, `notice` in place of its editors while that
    /// workspace cannot show.
    pub(super) fn follow_chat_thread(&mut self, project: &ChatProject, shown: ShownThread, notice: Option<Rc<ThreadNotice>>, cx: &mut Context<Self>) {
        let ix = {
            let ide = self.ide.read();
            ide.active().filter(|&ix| chat_project(&ide, ix) == *project)
        };
        let Some(ix) = ix else {
            return;
        };
        let selected = self.ide.read().selected_thread().map(str::to_string);
        let switched = match &shown {
            ShownThread::Own(binding) if selected.as_deref() != Some(binding.thread.as_str()) => self.ide.update(|ide| ide.select_thread(ix, binding)),
            ShownThread::Original | ShownThread::Movable(_) | ShownThread::Pending(_) if selected.is_some() => self.ide.update(|ide| ide.show_original(ix)),
            _ => Ok(()),
        };
        if let Err(error) = switched {
            self.show_error("Could not show the thread's workspace", &format!("{error:#}"), cx);
        }
        let original = self.ide.read().projects().get(ix).and_then(|entry| entry.handle(self.ide.read().frontend())).map(|handle| handle.id());
        self.notice = original.zip(notice);
        self.show_notice(cx);
    }

    /// Show the notice where it belongs: in place of the editors of its project's
    /// original workspace; nowhere else.
    pub(super) fn show_notice(&self, cx: &mut Context<Self>) {
        for (id, view) in &self.views {
            let notice = self.notice.as_ref().filter(|(owner, _)| owner == id).map(|(_, notice)| notice.clone());
            view.update(cx, |view, cx| view.set_notice(notice, cx));
        }
    }
}
