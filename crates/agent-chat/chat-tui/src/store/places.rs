//! Where a thread made with its project's commit pinned may work: the worktrees and the
//! branches of its repository, and switching its branch.

use loft_protocol::{ErrorBody, GitWorktree, Request, Response, Thread, ThreadBranch, ThreadId};

use super::{Store, StoreEvent};

/// What the host listed, or why it could not; `None` until it answered.
pub type Listed<T> = Option<Result<Vec<T>, String>>;

/// Where one thread may work.
#[derive(Default)]
pub struct Places {
    /// The thread the host was asked about.
    thread: Option<ThreadId>,
    /// The repository's worktrees made before.
    pub worktrees: Listed<GitWorktree>,
    pub branches: Listed<ThreadBranch>,
}

impl Places {
    /// The branch checked out in the checkout whose top folder is `root`, for people. The
    /// host reports the folders, which may be on another machine.
    pub fn branch_in(&self, root: &str) -> &str {
        match &self.branches {
            Some(Ok(branches)) => {
                let there = branches.iter().find(|branch| branch.checked_out_in.as_deref() == Some(root));
                there.map_or("No branch", |branch| branch.name.as_str())
            }
            Some(Err(_)) => "Unknown",
            None => "…",
        }
    }
}

impl Store {
    /// Ask where the thread `id` may work, for [`Self::places`].
    pub fn list_places(&mut self, id: ThreadId) {
        self.places = Places { thread: Some(id.clone()), ..Places::default() };
        self.list_for(id.clone(), Request::ListThreadWorktrees { thread_id: id.clone() }, |places, result| {
            places.worktrees = Some(match result {
                Ok(Response::GitWorktrees { worktrees }) => Ok(worktrees),
                Ok(_) => Err("The host didn't answer with worktrees".into()),
                Err(error) => Err(error.message),
            });
        });
        self.list_for(id.clone(), Request::ListThreadBranches { thread_id: id }, |places, result| {
            places.branches = Some(match result {
                Ok(Response::ThreadBranches { branches }) => Ok(branches),
                Ok(_) => Err("The host didn't answer with branches".into()),
                Err(error) => Err(error.message),
            });
        });
    }

    /// Ask `request` and have `take` keep the answer, unless another thread than `id` was
    /// asked about meanwhile.
    fn list_for(&self, id: ThreadId, request: Request, take: impl FnOnce(&mut Places, Result<Response, ErrorBody>) + Send + 'static) {
        self.request_result(request, move |store, result| {
            if store.places.thread.as_ref() == Some(&id) {
                take(&mut store.places, result);
            }
        });
    }

    /// Where the thread asked about last may work.
    pub fn places(&self) -> &Places {
        &self.places
    }

    /// Have the thread `id` work on `branch` while it does not work: its worktree not made
    /// yet is made on it (`None`: on a new one of its own); otherwise its folder switches to
    /// it, which whoever shows the chat does: it may have unsaved documents of that folder.
    pub fn set_thread_branch(&mut self, id: ThreadId, branch: Option<String>) {
        let Some(revision) = self.workspace_revision(&id) else {
            return self.fail("Cannot confirm this thread's workspace. Refresh it before switching branches.");
        };
        let is_made = self.thread(&id).is_some_and(|thread| thread.checkout_folder().is_some());
        match branch {
            Some(branch) if is_made => self.ask(StoreEvent::SwitchBranch { thread: id, revision, branch }),
            branch => self.request(Request::SetThreadBranchAt { thread_id: id, expected_revision: revision, branch }),
        }
    }

    /// Whether the last choice of where the thread `id` works failed: its messages are held
    /// back.
    pub fn is_unmoved(&self, id: &ThreadId) -> bool {
        self.unmoved.contains_key(id)
    }

    /// Send the messages of the thread `id` again where it works, at `revision`, after a
    /// choice of another place failed, once the host agrees that it works there.
    pub fn confirm_workspace(&mut self, id: ThreadId, revision: u64) {
        if self.selection_loading(&id) || !self.is_unmoved(&id) {
            return;
        }
        self.request_result(Request::GetThreadWorkspace { thread_id: id.clone() }, move |store, result| match result {
            Ok(Response::Thread { thread }) if store.works_at(&thread, &id, revision) => drop(store.unmoved.remove(&id)),
            Err(error) => store.fail(error.message),
            Ok(_) => store.fail("The workspace changed. Check where this thread works again."),
        });
    }

    /// Whether `told`, as the host has it, is the thread `id` at `revision`, as it is here.
    fn works_at(&self, told: &Thread, id: &ThreadId, revision: u64) -> bool {
        let same = told.id == *id && told.workspace_revision == revision;
        same && self.lists(told) && self.workspace_revision(id) == Some(revision) && !self.selection_loading(id)
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    /// Have `store` know that the host listed `branches` for the thread it shows: the name of
    /// each and the folder it is checked out in.
    pub fn list_branches(store: &mut Store, branches: &[(&str, Option<&str>)]) {
        let listed = branches.iter().map(|(name, folder)| ThreadBranch { name: name.to_string(), checked_out_in: folder.map(str::to_string) });
        store.places = Places { thread: store.selected().cloned(), worktrees: Some(Ok(Vec::new())), branches: Some(Ok(listed.collect())) };
    }

    #[test]
    fn the_branch_of_a_folder_is_the_one_checked_out_in_it() {
        let mut places = Places::default();
        assert_eq!(places.branch_in("/src"), "…");
        places.branches = Some(Ok(vec![ThreadBranch { name: "main".into(), checked_out_in: Some("/src".into()) }]));
        assert_eq!((places.branch_in("/src"), places.branch_in("/other")), ("main", "No branch"));
        places.branches = Some(Err("no".into()));
        assert_eq!(places.branch_in("/src"), "Unknown");
    }
}
