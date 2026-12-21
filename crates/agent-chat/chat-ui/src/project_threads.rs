//! Whose threads a chat lists and makes ([`ChatScope`]), and a project's chat whose
//! threads work in the project's workspaces, as the program showing the chat (code-code)
//! binds them: the user's new thread starts bound as the program says
//! ([`CreationState`]), and one made with the commit of the project's branch pinned may
//! move between the project's checkout, a Git worktree of its own, made as it moves
//! there, and a worktree of the project's repository made before, until its first
//! message, and switch its branch while it does not work. Each move and the first
//! message are asked as of where the thread works as this chat last heard: the host
//! refuses them once another window moved it.

use std::rc::Rc;

use loft_protocol::{HarnessId, IdeBinding, Request, Thread, ThreadId, WorkIn};

use crate::store::{AppStore, StoreEvent};
use gpui_kit::{App, AsyncApp, Context, Task, WeakEntity};
use loft_client::Client;

/// How the program showing a project's chat switches the branch of the folder a thread
/// works in, when the documents it has open of that folder's checkout are to be saved
/// first and read again after (code-code, on the machine of the thread's project);
/// without it the chat asks its host.
pub trait ThreadBranches {
    /// Switch the folder `thread` works in to `branch`, as `git switch` does; done, or
    /// why not, once the task is.
    fn switch(&self, thread: ThreadId, revision: u64, branch: String, cx: &mut App) -> Task<anyhow::Result<()>>;
}

/// Whose threads a chat lists, and how its new threads are made.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ChatScope {
    /// A chat of its folder alone (a window of its own, a client that only watches):
    /// every thread of the folder; a new one is bound to nothing.
    Standalone,
    /// A machine's Lead: the Lead's threads, and those of its folder made before the
    /// host recorded who made them; a new one is the Lead's.
    Lead,
    /// The chat of the IDE project opened as `project_path` (a project file or a
    /// folder), of `kind`: its threads, and those of its folder bound to no project; a
    /// new one is made as its [`CreationState`] says.
    Project { project_path: String, kind: String },
}

impl ChatScope {
    /// Whether the chat lists `thread`, one of its folder.
    pub fn holds(&self, thread: &Thread) -> bool {
        match self {
            ChatScope::Standalone => true,
            ChatScope::Lead => thread.belongs_to_lead(),
            ChatScope::Project { project_path, kind } => {
                thread.belongs_to_project(project_path, Some(kind))
            }
        }
    }
}

/// How the user's new threads of a project's chat are made, as the program showing the
/// chat says.
#[derive(Clone, Debug, PartialEq)]
pub enum CreationState {
    /// The program is finding out: the user's last gesture waits for it.
    Loading,
    /// Bound to `binding`, each with the request id of its gesture. A `pinned` one
    /// works in the project's checkout and may move to a worktree of its own, from the
    /// commit the checkout's branch is at when the thread is made.
    Ready { binding: IdeBinding, pinned: bool },
    /// As the user chooses each time, in the program
    /// ([`StoreEvent::ConfigureThread`]),
    /// which answers [`AppStore::start_configured`].
    Asks,
    /// None can be made now, for this reason; nothing is made in its place.
    Refused(String),
}

/// A user's gesture asking for a new thread: its request id, made as the gesture
/// starts and kept through every retry, so the host makes one thread for it however
/// often it is asked, the folder the thread starts in and the agent it starts with.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NewThreadRequest {
    pub request_id: String,
    pub dir: String,
    pub harness: HarnessId,
}

impl NewThreadRequest {
    /// The request of a gesture starting now, for a thread in `dir` with `harness`.
    pub(crate) fn new(dir: String, harness: HarnessId) -> Self {
        Self {
            request_id: uuid::Uuid::new_v4().to_string(),
            dir,
            harness,
        }
    }
}

/// How the host makes a new thread.
pub(crate) enum Making {
    /// In its folder, bound to nothing.
    Unbound,
    /// The Lead's.
    Lead,
    /// Bound to `binding`; made with the commit of its project's branch pinned when
    /// `pinned`.
    Bound { binding: IdeBinding, pinned: bool },
}

impl Making {
    /// The thread `client`'s host makes for `request` as this says; the same one each
    /// time it is asked again for the same bound request.
    pub(crate) async fn start(
        self,
        client: &Client,
        request: NewThreadRequest,
    ) -> anyhow::Result<ThreadId> {
        let NewThreadRequest {
            request_id,
            dir,
            harness,
        } = request;
        match self {
            Making::Unbound => agent_chat_connect::start_thread(client, dir, harness).await,
            Making::Lead => Ok(agent_chat_connect::start_lead_thread(client, dir, harness)
                .await?
                .id),
            Making::Bound { binding, pinned } => {
                let binding = IdeBinding {
                    request_id,
                    ..binding
                };
                let made = if pinned {
                    agent_chat_connect::start_worktree_thread(client, dir, harness, binding).await
                } else {
                    agent_chat_connect::start_bound_thread(client, dir, harness, binding).await
                };
                Ok(made?.id)
            }
        }
    }
}

/// Waiting for the workspace snapshot or the plugin, asking the user, waiting
/// to deliver their exact choice after reconnect, or waiting for the host's reply.
pub(crate) enum PendingCreation {
    Waiting(NewThreadRequest),
    Configuring(String),
    Configured(NewThreadRequest, Making),
    Starting(String),
}

impl AppStore {
    /// The chat's scope: whose threads it lists and makes.
    pub fn scope(&self) -> &ChatScope {
        &self.scope
    }

    /// The user's new threads of a project's chat are made as `creation` says from now
    /// on; a gesture that waited for it is carried out now.
    pub fn set_creation(&mut self, creation: CreationState, cx: &mut Context<Self>) {
        self.creation = creation;
        self.resume_creation(cx);
        cx.notify();
    }

    /// How the user's new threads are made now.
    pub fn creation(&self) -> &CreationState {
        &self.creation
    }

    /// Only a new snapshot or plugin answer can unblock a waiting gesture.
    /// Neither may repeat a prompt or a request already sent to the host.
    pub(crate) fn resume_creation(&mut self, cx: &mut Context<Self>) {
        if !self.ws_ready {
            return;
        }
        let request = match self.pending.take() {
            Some(PendingCreation::Waiting(request)) => request,
            Some(PendingCreation::Configured(request, making)) => return self.start(request, making, cx),
            other => {
                self.pending = other;
                return;
            }
        };
        let making = match &self.scope {
            ChatScope::Standalone => Making::Unbound,
            ChatScope::Lead => Making::Lead,
            ChatScope::Project { .. } => match &self.creation {
                CreationState::Loading => {
                    self.pending = Some(PendingCreation::Waiting(request));
                    return;
                }
                CreationState::Ready { binding, pinned } => Making::Bound {
                    binding: binding.clone(),
                    pinned: *pinned,
                },
                CreationState::Asks => {
                    self.pending = Some(PendingCreation::Configuring(request.request_id.clone()));
                    cx.emit(StoreEvent::ConfigureThread { request });
                    return;
                }
                CreationState::Refused(why) => {
                    let why = format!("Couldn't start the thread: {why}");
                    self.fail(why, cx);
                    return;
                }
            },
        };
        self.start(request, making, cx);
    }

    /// A slow plugin answer belongs only to the gesture that opened the form.
    pub fn configuring(&self, request: &NewThreadRequest) -> bool {
        matches!(&self.pending, Some(PendingCreation::Configuring(id)) if id == &request.request_id)
    }

    pub fn cancel_configuration(&mut self, request: &NewThreadRequest, cx: &mut Context<Self>) {
        if self.configuring(request) {
            self.pending = None;
            cx.notify();
        }
    }

    /// Make the thread of `request`, bound to `binding`, as the user configured it in
    /// the program showing the chat ([`StoreEvent::ConfigureThread`]); `pinned` as
    /// [`CreationState::Ready`] says.
    pub fn start_configured(
        &mut self,
        request: NewThreadRequest,
        binding: IdeBinding,
        pinned: bool,
        cx: &mut Context<Self>,
    ) {
        if self.configuring(&request) {
            self.pending = Some(PendingCreation::Configured(request, Making::Bound { binding, pinned }));
            self.resume_creation(cx);
        }
    }

    /// Make the thread of `request` as `making` says, then show it with the agent the
    /// user picked last; while the chat is not connected, the gesture waits for it.
    fn start(&mut self, request: NewThreadRequest, making: Making, cx: &mut Context<Self>) {
        let request_id = request.request_id.clone();
        let agent = request.harness.clone();
        let Some(starting) = self.starting(request, making) else {
            return;
        };
        self.pending = Some(PendingCreation::Starting(request_id.clone()));
        cx.spawn(async move |this: WeakEntity<Self>, cx: &mut AsyncApp| {
            let started = starting.await.map_err(anyhow::Error::from).flatten();
            let _ = this.update(cx, |store, cx| {
                if !matches!(&store.pending, Some(PendingCreation::Starting(id)) if id == &request_id) {
                    return;
                }
                store.pending = None;
                match started {
                    Ok((id, default)) => {
                        store.apply_choice(&id, &agent, default, cx);
                        store.select_thread(id.clone(), cx);
                        cx.emit(StoreEvent::ThreadCreated { thread_id: id });
                    }
                    Err(err) => store.fail(format!("Couldn't start the thread: {err:#}"), cx),
                }
            });
        })
        .detach();
    }

    /// Have the thread `thread`, made with its project's commit pinned and not started
    /// yet, work where `work_in` says, as of where this chat last heard it works: a
    /// worktree of its own is made at once unless it was made before, and one left for
    /// the project's checkout is kept; the host refuses once it started or moved.
    /// Refused, the thread's messages are held back until a later choice succeeds, so
    /// that none goes where the user had just chosen it not to work.
    pub fn set_thread_workspace(
        &mut self,
        thread: ThreadId,
        work_in: WorkIn,
        cx: &mut Context<Self>,
    ) {
        let Some(expected_revision) = self.workspace_revision(&thread) else {
            self.fail(
                "The chat's host on this machine is too old to move this thread; update code-code there.",
                cx,
            );
            return;
        };
        if !self.moving.insert(thread.clone()) {
            return;
        }
        self.refresh_selection(cx);
        cx.notify();
        let request = Request::ChooseThreadWorkspace {
            thread_id: thread.clone(),
            expected_revision,
            work_in,
        };
        self.request_result(request, cx, move |store, result, cx| {
            store.moving.remove(&thread);
            match result {
                Ok(loft_protocol::Response::Thread { thread: moved }) => {
                    if let Some(record) = store.workspace.threads.iter_mut().find(|item| item.id == thread)
                        && record.workspace_revision < moved.workspace_revision
                    {
                        *record = moved;
                    }
                    store.unmoved.remove(&thread);
                }
                result => {
                    let reason = result.err().map_or_else(|| "The host did not confirm the workspace".to_owned(), |err| err.message);
                    store.unmoved.insert(thread, reason.clone());
                    store.fail(reason, cx);
                }
            }
            store.refresh_selection(cx);
            cx.notify();
        });
    }

    /// Resume manual sends only after the user and host agree on the same destination.
    /// The composer keeps any held message until the user sends it again.
    pub(crate) fn confirm_workspace(&mut self, thread: ThreadId, revision: u64, cx: &mut Context<Self>) {
        if self.selection_loading(&thread) || self.unmoved(&thread).is_none() {
            return;
        }
        let request = Request::GetThreadWorkspace { thread_id: thread.clone() };
        self.request_result(request, cx, move |store, result, cx| {
            match result {
                Ok(loft_protocol::Response::Thread { thread: current })
                    if current.id == thread && store.lists(&current)
                        && current.workspace_revision == revision
                        && store.workspace_revision(&thread) == Some(revision)
                        && !store.selection_loading(&thread) =>
                {
                    store.unmoved.remove(&thread);
                    cx.notify();
                }
                Err(error) => store.fail(error.message, cx),
                _ => store.fail("The workspace changed. Check where this thread works again.", cx),
            }
        });
    }

    /// The revision of where `thread` works as this chat last heard; `None` when the
    /// host counts none for it (it predates them, or the thread is bound to nothing).
    pub(crate) fn workspace_revision(&self, thread: &ThreadId) -> Option<u64> {
        self.workspace
            .threads
            .iter()
            .find(|listed| &listed.id == thread)
            .map(|listed| listed.workspace_revision)
            .filter(|revision| *revision > 0)
    }

    /// Why a message to `thread` is held back: the last choice of where it works failed.
    pub(crate) fn unmoved(&self, thread: &ThreadId) -> Option<&str> {
        self.unmoved.get(thread).map(String::as_str)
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
        let Some(expected_revision) = self.workspace_revision(&thread) else {
            self.fail("Cannot confirm this thread's workspace. Refresh it before switching branches.", cx);
            return;
        };
        let folder_made = self
            .workspace
            .threads
            .iter()
            .find(|listed| listed.id == thread)
            .is_some_and(|listed| listed.checkout_folder().is_some());
        match (branch, self.thread_branches.clone().filter(|_| folder_made)) {
            (Some(branch), Some(branches)) => {
                let switching = branches.switch(thread, expected_revision, branch, cx);
                cx.spawn(async move |this: WeakEntity<Self>, cx: &mut AsyncApp| {
                    if let Err(error) = switching.await {
                        let _ = this.update(cx, |store, cx| store.fail(format!("{error:#}"), cx));
                    }
                })
                .detach();
            }
            (branch, _) => {
                let request = Request::SetThreadBranchAt {
                    expected_revision,
                    thread_id: thread,
                    branch,
                };
                self.request(request, cx, |_, _, _| {});
            }
        }
    }

    /// Have `branches` switch the branch of the folders this chat's threads work in.
    pub fn set_thread_branches(&mut self, branches: Rc<dyn ThreadBranches>) {
        self.thread_branches = Some(branches);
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

#[cfg(test)]
mod tests {
    use super::*;
    use loft_protocol::ChatRole;

    fn thread(role: Option<ChatRole>, bound_to: Option<(&str, &str)>) -> Thread {
        let mut thread: Thread = serde_json::from_value(serde_json::json!({
            "id": "t", "project_id": "p", "title": "t", "harness": "claude", "cwd": "/src",
            "status": "idle", "created_at_ms": 0, "updated_at_ms": 0,
        }))
        .unwrap();
        thread.role = role;
        thread.ide_binding = bound_to.map(|(project_path, project_kind)| IdeBinding {
            project_path: project_path.into(),
            project_kind: project_kind.into(),
            choice: "local".into(),
            provisioning: "reuse_original".into(),
            settings: None,
            label: None,
            files: true,
            request_id: "r".into(),
            made_as: None,
        });
        thread
    }

    /// Two solutions of one folder list their own threads and those bound to none; the
    /// Lead lists its own and those made before the host recorded who made them, never
    /// a project's.
    #[test]
    fn each_chat_of_a_folder_holds_its_own_threads() {
        let api = ChatScope::Project {
            project_path: "/src/Api.slnx".into(),
            kind: "dotnet".into(),
        };
        let web = ChatScope::Project {
            project_path: "/src/Web.slnx".into(),
            kind: "dotnet".into(),
        };
        let of_api = thread(Some(ChatRole::Project), Some(("/src/Api.slnx", "dotnet")));
        let of_api_as_folder = thread(Some(ChatRole::Project), Some(("/src/Api.slnx", "folder")));
        let unbound = thread(Some(ChatRole::Project), None);
        let legacy = thread(None, None);
        let lead = thread(Some(ChatRole::Lead), None);

        assert!(api.holds(&of_api) && !web.holds(&of_api) && !ChatScope::Lead.holds(&of_api));
        assert!(!api.holds(&of_api_as_folder));
        assert!(api.holds(&unbound) && web.holds(&unbound) && !ChatScope::Lead.holds(&unbound));
        assert!(api.holds(&legacy) && ChatScope::Lead.holds(&legacy));
        assert!(!api.holds(&lead) && ChatScope::Lead.holds(&lead));
        assert!([of_api, unbound, legacy, lead]
            .iter()
            .all(|thread| ChatScope::Standalone.holds(thread)));
    }
}
