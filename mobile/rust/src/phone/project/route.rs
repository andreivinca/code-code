//! Where a project's pages act, as its chat shows its threads: the project's own
//! workspace, or the one the thread shown works in, as of the revision the chat
//! heard. A thread its host has not listed yet, or whose workspace cannot be opened
//! (made when its first message is sent, gone), leaves the pages acting nowhere,
//! saying why, rather than on the project beside a thread that works elsewhere.

use code_code_chat::bindings;
use code_code_core::ide::BindingState;
use code_code_core::plugin::remote::RemoteProjectInfo;
use loft_protocol::{Thread, ThreadId};

use crate::tools::{Target, WorkingThread};

/// Where the pages of a project act.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum Route {
    /// Not known yet: the chat shows this thread, which its host has not listed yet.
    Loading(String),
    /// The project's own workspace: while the chat lists its threads, or for one made
    /// before threads worked in workspaces of their own, which works in its folder.
    Original,
    /// The workspace this thread works in, as of the revision the chat heard.
    Bound(WorkingThread),
    /// Nowhere: the workspace of this thread cannot be opened now, for `reason`.
    Unavailable { thread: String, reason: String },
}

impl Route {
    /// Where the thread `id` the chat shows works, as its store keeps it: `thread`,
    /// `None` while it does not list it.
    pub(super) fn of(id: &ThreadId, thread: Option<&Thread>) -> Self {
        let Some(thread) = thread else {
            return Route::Loading(id.to_string());
        };
        let Some(binding) = bindings::binding_of(thread) else {
            return Route::Original;
        };
        match binding.state {
            BindingState::Ready => Route::Bound(WorkingThread { id: binding.thread, dir: thread.cwd.clone(), revision: binding.revision }),
            BindingState::Draft => Route::Unavailable { thread: binding.thread, reason: "Its workspace is made when its first message is sent.".into() },
            BindingState::Unavailable(reason) => Route::Unavailable { thread: binding.thread, reason },
        }
    }

    /// What the pages' tools act on, of `project`; `None` while they act nowhere.
    pub(super) fn target(&self, project: RemoteProjectInfo) -> Option<Target> {
        match self {
            Route::Original => Some(Target::project(project)),
            Route::Bound(thread) => Some(Target { project, thread: Some(thread.clone()) }),
            Route::Loading(_) | Route::Unavailable { .. } => None,
        }
    }

    /// What a page says in place of what it shows while it acts nowhere: a title,
    /// and why.
    pub(super) fn notice(&self) -> Option<(&'static str, String)> {
        match self {
            Route::Loading(_) => Some(("Opening this thread's workspace", String::new())),
            Route::Unavailable { reason, .. } => Some(("This thread's workspace cannot be opened", reason.clone())),
            Route::Original | Route::Bound(_) => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use loft_protocol::{HarnessId, IdeBinding, ProjectId, REUSE_ORIGINAL, ThreadStatus, ThreadWorkspace};

    use super::*;

    /// The thread `t1` of the folder `/src/api`, made in the project there when
    /// `bound`, at `revision` of where it works, working in `workspace`.
    fn thread(bound: bool, revision: u64, workspace: ThreadWorkspace) -> Thread {
        let mut thread: Thread = serde_json::from_value(serde_json::json!({
            "id": "t1", "project_id": ProjectId::new(), "title": "t", "harness": HarnessId(HarnessId::FAKE.into()),
            "cwd": "/src/api", "status": ThreadStatus::Idle, "created_at_ms": 0, "updated_at_ms": 0,
        }))
        .unwrap();
        thread.workspace = workspace;
        thread.workspace_revision = revision;
        thread.ide_binding = bound.then(|| IdeBinding {
            project_path: "/src/api".into(),
            project_kind: "folder".into(),
            choice: "local".into(),
            provisioning: REUSE_ORIGINAL.into(),
            settings: None,
            label: None,
            files: true,
            request_id: "r".into(),
            made_as: None,
        });
        thread
    }

    #[test]
    fn pages_act_where_the_thread_works_as_heard_and_nowhere_while_it_cannot() {
        let id = ThreadId("t1".into());
        assert_eq!(Route::of(&id, None), Route::Loading("t1".into()), "not listed yet is not the project");
        assert_eq!(Route::of(&id, Some(&thread(false, 0, ThreadWorkspace::default()))), Route::Original, "an older thread works in the folder");

        let Route::Bound(working) = Route::of(&id, Some(&thread(true, 3, ThreadWorkspace::default()))) else {
            panic!("a bound thread acts where it works");
        };
        assert_eq!((working.id.as_str(), working.revision), ("t1", 3));
        let project = RemoteProjectInfo { name: "api".into(), path: "/src/api".into(), dir: "/src/api".into(), kind: "folder".into(), detail: String::new(), tests_of: None };
        assert!(Route::Loading("t1".into()).target(project.clone()).is_none());
        assert_eq!(Route::Bound(working.clone()).target(project).and_then(|target| target.thread), Some(working));

        let released = thread(true, 4, ThreadWorkspace::Released { path: "/w/gone".into(), branch: "gone".into(), base: "main".into(), tip: None });
        assert!(matches!(Route::of(&id, Some(&released)), Route::Unavailable { .. }));
    }
}
