//! A project's chat whose threads work in the project's workspaces, as the program
//! showing the chat (code-code) binds them: the user's new thread starts bound as the
//! program says ([`NewThreads`]), and one made with the commit of the project's branch
//! pinned may move between the project's checkout, a Git worktree of its own, made as
//! it moves there, and a worktree of the project's repository made before, until its
//! first message, and switch its branch while it does not work.

use agent_chat_connect::WorkIn;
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
    /// yet, work where `work_in` says: a worktree of its own is made at once unless it
    /// was made before, and one left for the project's checkout is kept; the host
    /// refuses once it started.
    pub fn set_thread_workspace(
        &mut self,
        thread: ThreadId,
        work_in: WorkIn,
        cx: &mut Context<Self>,
    ) {
        let request = work_in.request(thread.clone());
        self.request(request, cx, move |store, _, cx| {
            if work_in == WorkIn::NewWorktree {
                store.prepare_thread_workspace(thread, cx);
            }
        });
    }

    /// Have the thread `thread`, made with its project's commit pinned, work on `branch`
    /// while it does not work: its worktree not made yet is made on it (`None`: on a new
    /// one of its own); otherwise its folder switches to it, as `git switch` does.
    pub fn set_thread_branch(
        &mut self,
        thread: ThreadId,
        branch: Option<String>,
        cx: &mut Context<Self>,
    ) {
        let request = Request::SetThreadBranch {
            thread_id: thread,
            branch,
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
