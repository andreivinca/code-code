//! Where the thread a project's chat shows works, as its host says: what a window shows
//! the project with.

use code_code_core::ide::{BindingState, ProjectRef, ThreadBinding, WorkspaceRequest};
use loft_protocol::Thread;

use crate::bindings;

/// Where the thread a project's chat shows works, as the project shows it.
#[derive(Clone, Debug, PartialEq)]
pub enum ShownThread {
    /// The host has not confirmed the destination yet.
    Loading,
    /// The ID is missing or belongs to a different owner.
    Missing,
    /// An unbound legacy conversation, or a closed one.
    Original,
    /// A verified destination, including Local.
    Bound(ThreadBinding),
    Pending(ThreadBinding),
}

impl ShownThread {
    /// Where `thread` works, as the chat lists it; `None` when it does not.
    pub fn of(thread: Option<&Thread>) -> Self {
        let Some(thread) = thread else {
            return Self::Missing;
        };
        match bindings::binding_of(thread) {
            None => Self::Original,
            Some(binding) if binding.state != BindingState::Ready => Self::Pending(binding),
            Some(binding) => Self::Bound(binding),
        }
    }

    pub fn request(&self, owner: ProjectRef) -> Option<WorkspaceRequest> {
        match self {
            Self::Original => Some(WorkspaceRequest::Original(owner)),
            Self::Bound(binding) => Some(WorkspaceRequest::Bound { owner, binding: Box::new(binding.clone()) }),
            Self::Loading | Self::Pending(_) | Self::Missing => None,
        }
    }

    /// Why the thread's workspace cannot show, in place of the project's editors: a title,
    /// and what to know of it; `None` when it can.
    pub fn held_back(&self) -> Option<(String, String)> {
        let ShownThread::Pending(binding) = self else {
            return None;
        };
        match (&binding.state, &binding.checkout) {
            (BindingState::Draft, Some(checkout)) => Some((
                format!("This thread will work in worktree {}", checkout.name),
                format!(
                    "It is made from {} at {}, without the project's uncommitted changes, as soon as it is chosen or the thread's first message is sent.",
                    checkout.base_branch,
                    short(&checkout.base_oid)
                ),
            )),
            (BindingState::Draft, None) => Some(("This thread's workspace is made when its first message is sent".into(), String::new())),
            (BindingState::Unavailable(reason), _) => Some(("This thread's workspace cannot be opened".into(), reason.clone())),
            (BindingState::Ready, _) => None,
        }
    }

    /// Whether the thread waits for a worktree that can be made now.
    pub fn waits_for_worktree(&self) -> bool {
        matches!(self, ShownThread::Pending(ThreadBinding { state: BindingState::Draft, checkout: Some(_), .. }))
    }
}

/// The first characters of commit `oid`, as Git shows it short.
fn short(oid: &str) -> &str {
    oid.get(..7).unwrap_or(oid)
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use code_code_core::ide::ThreadCheckout;
    use code_code_core::plugin::Provisioning;

    use super::*;

    fn binding(state: BindingState, checkout: Option<ThreadCheckout>) -> ThreadBinding {
        ThreadBinding {
            thread: "t1".into(),
            project: PathBuf::from("/src/api"),
            kind: "folder".into(),
            choice: "worktree".into(),
            provisioning: Provisioning::MappedCheckout,
            settings: None,
            label: None,
            cwd: PathBuf::from("/src/api"),
            checkout,
            state,
            revision: 1,
        }
    }

    #[test]
    fn a_thread_the_chat_does_not_list_has_no_workspace() {
        let owner = ProjectRef { path: PathBuf::from("/src/api"), machine: None };
        assert_eq!(ShownThread::of(None), ShownThread::Missing);
        assert!(ShownThread::Missing.request(owner.clone()).is_none());
        assert!(matches!(ShownThread::Original.request(owner), Some(WorkspaceRequest::Original(_))));
    }

    #[test]
    fn only_a_workspace_that_is_ready_is_not_held_back() {
        let unavailable = ShownThread::Pending(binding(BindingState::Unavailable("The branch is gone".into()), None));
        assert_eq!(unavailable.held_back().unwrap().1, "The branch is gone");
        assert!(!unavailable.waits_for_worktree());
        assert!(ShownThread::Pending(binding(BindingState::Draft, None)).held_back().is_some());
        assert!(ShownThread::Bound(binding(BindingState::Ready, None)).held_back().is_none());
    }
}
