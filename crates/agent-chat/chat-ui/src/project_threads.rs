//! A project's chat whose threads work in the project's workspaces, as the program
//! showing the chat (code-code) binds them: the user's new thread starts bound as the
//! program says ([`NewThreads`]), and one made with the commit of the project's branch
//! pinned may move between the project's checkout and a Git worktree of its own, or
//! have its worktree made, until its first message.

use loft_protocol::{IdeBinding, Request, ThreadId};

use crate::store::AppStore;
use gpui_kit::Context;

/// How the user's new threads of a project's chat are made.
#[derive(Clone, Debug, PartialEq)]
pub enum NewThreads {
    /// Bound to `binding`, each with a request id of its own. A `pinned` one works in
    /// the project's checkout and may move to a worktree of its own, from the commit
    /// the checkout's branch is at when the thread is made.
    Bound { binding: IdeBinding, pinned: bool },
    /// None can be made now, for this reason; nothing is made in its place.
    Refused(String),
}

impl AppStore {
    /// The user's new threads are made as `new` says from now on; in the chat's
    /// folder, bound to nothing, for `None`.
    pub fn set_new_threads(&mut self, new: Option<NewThreads>) {
        self.new_threads = new;
    }

    /// Have the thread `thread`, made with its project's commit pinned and not started
    /// yet, work in a worktree of its own (`worktree`) or in its project's checkout;
    /// the host refuses once it started.
    pub fn set_thread_workspace(
        &mut self,
        thread: ThreadId,
        worktree: bool,
        cx: &mut Context<Self>,
    ) {
        let request = Request::SetThreadWorkspace {
            thread_id: thread,
            worktree,
            base: None,
        };
        self.request(request, cx, |_, _, _| {});
    }

    /// Have the worktree of the thread `thread` made now, before its first message.
    pub fn prepare_thread_workspace(&mut self, thread: ThreadId, cx: &mut Context<Self>) {
        self.request(
            Request::PrepareThreadWorkspace { thread_id: thread },
            cx,
            |_, _, _| {},
        );
    }
}
