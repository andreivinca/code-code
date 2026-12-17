//! The threads code-code makes for a machine's Lead and for its projects' chats: who
//! started each (its role), the IDE workspace code-code bound a project's thread to,
//! and, for a thread that will work in a worktree of its own, where that worktree
//! starts (pinned when the thread is made, made when its first message is sent).
//!
//! A project's thread is made once per gesture: asking again with the same request id
//! answers the thread made for it, so a request whose answer was lost can be sent again.

use std::path::{Path, PathBuf};

use loft_protocol::{
    ChatRole, ErrorBody, ErrorCode, Event, HarnessId, IdeBinding, MAPPED_CHECKOUT, NEW_INSTANCE,
    ProjectId, REUSE_ORIGINAL, Response, Thread, ThreadId, ThreadWorkspace, WorktreeBase,
};

use crate::{Core, CoreResult, internal, worktrees};

impl Core {
    /// A thread of a machine's Lead in the folder of `project_id`.
    pub(crate) fn create_lead_thread(
        &self,
        project_id: ProjectId,
        harness: HarnessId,
    ) -> CoreResult<Response> {
        let mut thread = self.new_thread(project_id, harness, None)?;
        thread.role = Some(ChatRole::Lead);
        self.commit(vec![Event::ThreadCreated {
            thread: thread.clone(),
        }])?;
        Ok(Response::Thread { thread })
    }

    /// A project chat's thread bound to `binding`: the original project, or a model of
    /// its own. One whose project is not its folder's files (a server's settings) works
    /// in an empty folder of its own, away from the project's settings.
    pub(crate) async fn create_project_thread(
        &self,
        project_id: ProjectId,
        harness: HarnessId,
        binding: IdeBinding,
    ) -> CoreResult<Response> {
        let _creating = self.creating.lock().await;
        if let Some(thread) = self.thread_made_for(&project_id, &binding)? {
            return Ok(Response::Thread { thread });
        }
        if ![REUSE_ORIGINAL, NEW_INSTANCE].contains(&binding.provisioning.as_str()) {
            return Err(bad_request(format!(
                "A project thread cannot be made for `{}`",
                binding.provisioning
            )));
        }
        let root = self.project_root(&project_id)?;
        check_project_path(&binding, &root)?;
        let mut thread = self.new_thread(project_id, harness, None)?;
        if !binding.files {
            let own = self.opts().chats_dir.join(thread.id.as_str());
            std::fs::create_dir_all(&own).map_err(internal)?;
            thread.cwd = own.to_string_lossy().into_owned();
        }
        thread.role = Some(ChatRole::Project);
        thread.ide_binding = Some(binding);
        self.commit(vec![Event::ThreadCreated {
            thread: thread.clone(),
        }])?;
        Ok(Response::Thread { thread })
    }

    /// A project chat's thread that may work in a worktree of its own: the branch
    /// checked out in the project's folder and its commit are pinned now, with the
    /// worktree's name, in the one event that makes the thread. Bound to a mapped
    /// checkout, it works in that worktree; bound to the original, in the project's
    /// folder, until it moves to the worktree before its first message.
    pub(crate) async fn create_worktree_thread(
        &self,
        project_id: ProjectId,
        harness: HarnessId,
        binding: IdeBinding,
    ) -> CoreResult<Response> {
        let _creating = self.creating.lock().await;
        if let Some(thread) = self.thread_made_for(&project_id, &binding)? {
            return Ok(Response::Thread { thread });
        }
        let in_worktree = binding.provisioning == MAPPED_CHECKOUT;
        if !(in_worktree || binding.provisioning == REUSE_ORIGINAL) || !binding.files {
            return Err(bad_request(
                "A worktree thread needs a project of files bound to a worktree of its own or to the project",
            ));
        }
        let root = self.project_root(&project_id)?;
        check_project_path(&binding, &root)?;
        let worktrees_dir = self.opts().worktrees_dir.clone();
        let pinned = tokio::task::spawn_blocking(move || worktrees::pin(&root, &worktrees_dir))
            .await
            .map_err(internal)?;
        let origin =
            pinned.map_err(|error| ErrorBody::new(ErrorCode::Conflict, format!("{error:#}")))?;
        let mut thread = self.new_thread(project_id, harness, None)?;
        if in_worktree {
            thread.cwd = worktrees::mapped_dir(
                &worktrees::worktree_path(&self.opts().worktrees_dir, &origin),
                &origin,
            )
            .to_string_lossy()
            .into_owned();
            thread.workspace = ThreadWorkspace::NewWorktree {
                base: Some(WorktreeBase {
                    branch: origin.base_branch.clone(),
                    remote: None,
                }),
            };
        }
        thread.role = Some(ChatRole::Project);
        thread.ide_binding = Some(binding);
        thread.checkout_origin = Some(origin);
        self.commit(vec![Event::ThreadCreated {
            thread: thread.clone(),
        }])?;
        Ok(Response::Thread { thread })
    }

    /// The thread `id` as the store keeps it, without starting its agent.
    pub(crate) fn get_thread_workspace(&self, id: &ThreadId) -> CoreResult<Response> {
        let thread = self
            .with_store(|s| s.thread(id))?
            .ok_or_else(|| ErrorBody::new(ErrorCode::NotFound, "thread not found"))?;
        Ok(Response::Thread {
            thread: thread.without_commands(),
        })
    }

    /// The thread made for the gesture of `binding` before, if one was: the same one,
    /// for a request sent again; an error when that gesture made a thread of another
    /// project or choice.
    fn thread_made_for(
        &self,
        project_id: &ProjectId,
        binding: &IdeBinding,
    ) -> CoreResult<Option<Thread>> {
        if binding.request_id.trim().is_empty() {
            return Err(bad_request(
                "A project thread needs the id of the request that makes it",
            ));
        }
        let threads = self.with_store(|s| s.threads())?;
        let Some(made) = threads.into_iter().find(|thread| {
            thread
                .ide_binding
                .as_ref()
                .is_some_and(|made| made.request_id == binding.request_id)
        }) else {
            return Ok(None);
        };
        let same = made.ide_binding.as_ref().is_some_and(|made| {
            made.project_path == binding.project_path && made.project_kind == binding.project_kind
        });
        if &made.project_id != project_id || !same {
            return Err(ErrorBody::new(
                ErrorCode::Conflict,
                "This request already made a thread of another project",
            ));
        }
        Ok(Some(made))
    }

    /// The folder of the project `id`.
    fn project_root(&self, id: &ProjectId) -> CoreResult<PathBuf> {
        let project = self
            .with_store(|s| s.project(id))?
            .ok_or_else(|| ErrorBody::new(ErrorCode::NotFound, "project not found"))?;
        Ok(PathBuf::from(project.root_path))
    }
}

/// Fail unless the project `binding` names is in the folder `root` of the host's
/// project: the folder itself, or a project file in it.
fn check_project_path(binding: &IdeBinding, root: &Path) -> CoreResult<()> {
    let path = std::fs::canonicalize(&binding.project_path)
        .map_err(|error| bad_request(format!("{}: {error}", binding.project_path)))?;
    let dir = if path.is_dir() {
        path.as_path()
    } else {
        path.parent().unwrap_or(&path)
    };
    let root = std::fs::canonicalize(root).map_err(internal)?;
    if dir != root {
        return Err(bad_request(format!(
            "{} is not a project of {}",
            binding.project_path,
            root.display()
        )));
    }
    Ok(())
}

fn bad_request(message: impl Into<String>) -> ErrorBody {
    ErrorBody::new(ErrorCode::BadRequest, message.into())
}

/// What a list of threads and a thread's outcome say of where it works: the IDE project
/// it is bound to, its choice, and for a worktree its branch and where it started.
pub(crate) fn workspace_json(thread: &Thread) -> serde_json::Value {
    let binding = thread.ide_binding.as_ref();
    let origin = thread.checkout_origin.as_ref();
    let kind = match &thread.workspace {
        ThreadWorkspace::Local => "local",
        ThreadWorkspace::NewWorktree { .. } => "new_worktree",
        ThreadWorkspace::Worktree { .. } => "worktree",
        ThreadWorkspace::Released { .. } => "released",
    };
    serde_json::json!({
        "kind": kind,
        "role": thread.role,
        "project_path": binding.map(|binding| &binding.project_path),
        "project_kind": binding.map(|binding| &binding.project_kind),
        "choice": binding.map(|binding| &binding.choice),
        "label": binding.and_then(|binding| binding.label.as_ref()),
        "branch": thread.workspace.branch().map(str::to_owned).or_else(|| origin.map(worktrees::branch)),
        "worktree_name": origin.map(|origin| &origin.worktree_name),
        "base_branch": origin.map(|origin| &origin.base_branch),
        "base_oid": origin.map(|origin| &origin.base_oid),
    })
}

/// Whether `thread` is listed among those of the IDE project `owner`: bound to it, or
/// bound to none (every project of its folder shares those), and not the Lead's.
pub(crate) fn belongs_to(thread: &Thread, owner: &str) -> bool {
    match &thread.ide_binding {
        Some(binding) => binding.project_path == owner,
        None => thread.role != Some(ChatRole::Lead),
    }
}

#[cfg(test)]
mod tests {
    use std::path::{Path, PathBuf};
    use std::sync::{Arc, Mutex};

    use loft_harness::fake::FakeHarness;
    use loft_harness::{Harness, SessionConfig, SessionHandle};
    use loft_protocol::{
        ChatRole, ErrorCode, HarnessId, IdeBinding, MAPPED_CHECKOUT, NEW_INSTANCE, ProjectId,
        REUSE_ORIGINAL, Request, Response, Thread, ThreadId, ThreadWorkspace,
    };

    use crate::worktrees::tests::Fixture;
    use crate::{Core, CoreOptions, CoreResult};

    /// The fake agent, telling the folders its sessions were opened in.
    #[derive(Default)]
    struct Recording {
        cwds: Mutex<Vec<PathBuf>>,
    }

    impl Harness for Recording {
        fn id(&self) -> HarnessId {
            FakeHarness.id()
        }

        fn capabilities(&self) -> loft_harness::Capabilities {
            FakeHarness.capabilities()
        }

        fn open_session(&self, cfg: SessionConfig) -> anyhow::Result<SessionHandle> {
            self.cwds.lock().unwrap().push(cfg.cwd.clone());
            FakeHarness.open_session(cfg)
        }
    }

    /// A host with the fake agent over the repository of a [`Fixture`], its `backend`
    /// folder added as a project, its store kept in the fixture's folder.
    struct Host {
        core: Arc<Core>,
        agent: Arc<Recording>,
        project: ProjectId,
        fixture: Fixture,
    }

    impl Host {
        async fn new() -> Self {
            Self::over(Fixture::new()).await
        }

        async fn over(fixture: Fixture) -> Self {
            let agent = Arc::new(Recording::default());
            let core = core(&fixture, agent.clone());
            let added = core
                .handle(Request::AddProject {
                    path: fixture.backend().to_string_lossy().into_owned(),
                    name: None,
                })
                .await;
            let Ok(Response::Project { project }) = added else {
                panic!("no project: {added:?}");
            };
            Self {
                core,
                agent,
                project: project.id,
                fixture,
            }
        }

        /// The host made again over the same store, as after a restart.
        async fn restarted(self) -> Self {
            self.core.shutdown().await;
            let Self {
                project, fixture, ..
            } = self;
            let agent = Arc::new(Recording::default());
            Self {
                core: core(&fixture, agent.clone()),
                agent,
                project,
                fixture,
            }
        }

        fn binding(&self, provisioning: &str, request_id: &str) -> IdeBinding {
            IdeBinding {
                project_path: self
                    .fixture
                    .backend()
                    .join("Shop.slnx")
                    .to_string_lossy()
                    .into_owned(),
                project_kind: "dotnet".into(),
                choice: if provisioning == MAPPED_CHECKOUT {
                    "worktree"
                } else {
                    "local"
                }
                .into(),
                provisioning: provisioning.into(),
                settings: None,
                label: None,
                files: true,
                request_id: request_id.into(),
            }
        }

        async fn worktree_thread(&self, request_id: &str) -> CoreResult<Thread> {
            self.pinned_thread(MAPPED_CHECKOUT, request_id).await
        }

        /// A thread made with `CreateWorktreeThread`, bound as `provisioning` says.
        async fn pinned_thread(&self, provisioning: &str, request_id: &str) -> CoreResult<Thread> {
            let binding = self.binding(provisioning, request_id);
            thread(
                self.core
                    .handle(Request::CreateWorktreeThread {
                        project_id: self.project.clone(),
                        harness: fake(),
                        ide_binding: binding,
                    })
                    .await,
            )
        }

        async fn project_thread(&self, binding: IdeBinding) -> CoreResult<Thread> {
            thread(
                self.core
                    .handle(Request::CreateProjectThread {
                        project_id: self.project.clone(),
                        harness: fake(),
                        ide_binding: binding,
                    })
                    .await,
            )
        }

        async fn send(&self, id: &ThreadId, text: &str) -> CoreResult<Response> {
            self.core
                .handle(Request::SendMessage {
                    thread_id: id.clone(),
                    text: text.into(),
                    attachments: Vec::new(),
                })
                .await
        }

        async fn stored(&self, id: &ThreadId) -> Thread {
            thread(
                self.core
                    .handle(Request::GetThreadWorkspace {
                        thread_id: id.clone(),
                    })
                    .await,
            )
            .unwrap()
        }

        fn worktree_of(&self, thread: &Thread) -> PathBuf {
            self.fixture
                .worktrees
                .join(&thread.checkout_origin.as_ref().unwrap().worktree_name)
        }

        fn branches(&self) -> String {
            self.fixture.git(&["branch", "--list", "code-code/*"])
        }
    }

    fn core(fixture: &Fixture, agent: Arc<Recording>) -> Arc<Core> {
        let home = fixture.worktrees.parent().unwrap().join("home");
        std::fs::create_dir_all(&home).unwrap();
        let store = loft_store::Store::open(&home.join("store.db")).unwrap();
        let opts = CoreOptions {
            chats_dir: home.join("chats"),
            attachments_dir: home.join("attachments"),
            worktrees_dir: fixture.worktrees.clone(),
            ..CoreOptions::default()
        };
        Core::new(store, vec![agent], opts)
    }

    fn fake() -> HarnessId {
        HarnessId(HarnessId::FAKE.into())
    }

    fn thread(response: CoreResult<Response>) -> CoreResult<Thread> {
        match response? {
            Response::Thread { thread } => Ok(thread),
            other => panic!("not a thread: {other:?}"),
        }
    }

    fn listed(response: CoreResult<Response>) -> Vec<String> {
        let Ok(Response::Json { value }) = response else {
            panic!("not a list: {response:?}");
        };
        value
            .as_array()
            .unwrap()
            .iter()
            .map(|row| row["thread_id"].as_str().unwrap().to_owned())
            .collect()
    }

    fn canonical(path: &Path) -> PathBuf {
        std::fs::canonicalize(path).unwrap()
    }

    #[tokio::test]
    async fn a_worktree_thread_starts_its_agent_in_a_worktree_made_from_the_pinned_commit() {
        let host = Host::new().await;
        let pinned = host.fixture.head();
        let draft = host.worktree_thread("plus-1").await.unwrap();
        let worktree = host.worktree_of(&draft);
        assert_eq!(draft.role, Some(ChatRole::Project));
        assert!(
            matches!(&draft.workspace, ThreadWorkspace::NewWorktree { base: Some(base) } if base.branch == "develop")
        );
        assert_eq!(PathBuf::from(&draft.cwd), worktree.join("backend"));
        assert!(!worktree.exists() && host.branches().is_empty());

        host.fixture.git(&["switch", "-q", "-c", "release"]);
        host.fixture.commit("on release");
        host.send(&draft.id, "hello").await.unwrap();

        let ready = host.stored(&draft.id).await;
        assert_eq!(
            host.agent.cwds.lock().unwrap().as_slice(),
            [canonical(&worktree.join("backend"))]
        );
        assert_eq!(
            ready.cwd,
            canonical(&worktree.join("backend")).to_string_lossy()
        );
        assert!(
            matches!(&ready.workspace, ThreadWorkspace::Worktree { branch, base, .. } if branch.starts_with("code-code/") && base == "develop")
        );
        assert_eq!(ready.checkout_origin, draft.checkout_origin);
        let head = std::process::Command::new("git")
            .arg("-C")
            .arg(&worktree)
            .args(["rev-parse", "HEAD"])
            .output()
            .unwrap();
        assert_eq!(String::from_utf8_lossy(&head.stdout).trim(), pinned);
        assert_eq!(
            host.fixture
                .git(&["symbolic-ref", "--short", "HEAD"])
                .trim(),
            "release"
        );
    }

    #[tokio::test]
    async fn a_request_sent_again_answers_the_thread_it_made() {
        let host = Host::new().await;
        let (first, again) = tokio::join!(
            host.worktree_thread("plus-1"),
            host.worktree_thread("plus-1")
        );
        let (first, again) = (first.unwrap(), again.unwrap());
        assert_eq!(first.id, again.id);
        assert_eq!(first.checkout_origin, again.checkout_origin);
        let second = host.worktree_thread("plus-2").await.unwrap();
        assert_ne!(second.id, first.id);
        assert_ne!(
            second.checkout_origin.unwrap().worktree_name,
            first.checkout_origin.unwrap().worktree_name
        );

        let mut other = host.binding(MAPPED_CHECKOUT, "plus-1");
        other.project_path = host
            .fixture
            .backend()
            .join("Other.slnx")
            .to_string_lossy()
            .into_owned();
        let mismatched = host
            .core
            .handle(Request::CreateWorktreeThread {
                project_id: host.project.clone(),
                harness: fake(),
                ide_binding: other,
            })
            .await;
        assert_eq!(mismatched.unwrap_err().code, ErrorCode::Conflict);
    }

    #[tokio::test]
    async fn preparing_while_the_first_message_is_sent_makes_one_worktree() {
        let host = Host::new().await;
        let draft = host.worktree_thread("plus-1").await.unwrap();
        let prepare = || {
            host.core.handle(Request::PrepareThreadWorkspace {
                thread_id: draft.id.clone(),
            })
        };
        let (one, two, sent) = tokio::join!(prepare(), prepare(), host.send(&draft.id, "hello"));
        let (one, two) = (thread(one).unwrap(), thread(two).unwrap());
        sent.unwrap();
        assert_eq!(one.workspace, two.workspace);
        assert_eq!(host.branches().lines().count(), 1);
        assert_eq!(
            host.fixture
                .git(&["worktree", "list", "--porcelain"])
                .matches("worktree ")
                .count(),
            2
        );
        assert_eq!(host.agent.cwds.lock().unwrap().len(), 1);
    }

    #[tokio::test]
    async fn a_worktree_that_cannot_be_made_starts_no_agent_and_keeps_the_draft() {
        let host = Host::new().await;
        let draft = host.worktree_thread("plus-1").await.unwrap();
        std::fs::create_dir_all(host.worktree_of(&draft)).unwrap();
        std::fs::write(host.worktree_of(&draft).join("mine.txt"), "mine").unwrap();
        host.core
            .handle(Request::SetDraft {
                thread_id: draft.id.clone(),
                text: "the task".into(),
            })
            .await
            .unwrap();

        let refused = host.send(&draft.id, "the task").await.unwrap_err();
        assert_eq!(refused.code, ErrorCode::Conflict);
        let info = host
            .core
            .handle(Request::AgentInfo {
                thread_id: draft.id.clone(),
                kind: loft_protocol::AgentInfoKind::Context,
            })
            .await;
        assert_eq!(info.unwrap_err().code, ErrorCode::Conflict);
        assert!(host.agent.cwds.lock().unwrap().is_empty());
        let kept = host.stored(&draft.id).await;
        assert!(matches!(
            kept.workspace,
            ThreadWorkspace::NewWorktree { .. }
        ));
        assert_eq!(kept.draft.as_deref(), Some("the task"));
        assert_eq!(
            std::fs::read_to_string(host.worktree_of(&draft).join("mine.txt")).unwrap(),
            "mine"
        );
        assert!(host.branches().is_empty());
    }

    #[tokio::test]
    async fn a_draft_works_in_the_project_folder_and_back_and_keeps_its_pin() {
        let host = Host::new().await;
        let draft = host.worktree_thread("plus-1").await.unwrap();
        let moved = |worktree| {
            host.core.handle(Request::SetThreadWorkspace {
                thread_id: draft.id.clone(),
                worktree,
                base: None,
            })
        };

        let local = thread(moved(false).await).unwrap();
        assert_eq!(
            (local.workspace.clone(), local.cwd.as_str()),
            (
                ThreadWorkspace::Local,
                host.fixture.backend().to_string_lossy().as_ref()
            )
        );
        assert_eq!(
            local.ide_binding.as_ref().map(|b| b.provisioning.as_str()),
            Some(REUSE_ORIGINAL)
        );
        assert_eq!(local.checkout_origin, draft.checkout_origin);
        let back = thread(moved(true).await).unwrap();
        assert_eq!(
            (back.workspace.clone(), back.cwd.clone()),
            (draft.workspace.clone(), draft.cwd.clone())
        );
        let local = thread(moved(false).await).unwrap();

        host.send(&local.id, "hello").await.unwrap();
        assert_eq!(
            host.agent.cwds.lock().unwrap().as_slice(),
            [host.fixture.backend()]
        );
        assert!(!host.worktree_of(&draft).exists() && host.branches().is_empty());
        assert_eq!(moved(true).await.unwrap_err().code, ErrorCode::Conflict);
        let based = host
            .core
            .handle(Request::SetThreadWorkspace {
                thread_id: draft.id.clone(),
                worktree: true,
                base: Some(loft_protocol::WorktreeBase {
                    branch: "main".into(),
                    remote: None,
                }),
            })
            .await;
        assert_eq!(based.unwrap_err().code, ErrorCode::BadRequest);
    }

    #[tokio::test]
    async fn a_pinned_thread_starts_in_the_project_folder_and_may_move_to_its_worktree() {
        let host = Host::new().await;
        let local = host.pinned_thread(REUSE_ORIGINAL, "plus-1").await.unwrap();
        assert_eq!(
            (local.workspace.clone(), local.cwd.as_str()),
            (
                ThreadWorkspace::Local,
                host.fixture.backend().to_string_lossy().as_ref()
            )
        );
        assert!(local.checkout_origin.is_some());
        assert!(!host.worktree_of(&local).exists() && host.branches().is_empty());

        let moved = thread(
            host.core
                .handle(Request::SetThreadWorkspace {
                    thread_id: local.id.clone(),
                    worktree: true,
                    base: None,
                })
                .await,
        )
        .unwrap();
        assert!(matches!(
            moved.workspace,
            ThreadWorkspace::NewWorktree { .. }
        ));
        assert_eq!(
            moved.ide_binding.as_ref().map(|b| b.provisioning.as_str()),
            Some(MAPPED_CHECKOUT)
        );
        let refused = host.pinned_thread(NEW_INSTANCE, "plus-2").await;
        assert_eq!(refused.unwrap_err().code, ErrorCode::BadRequest);
    }

    #[tokio::test]
    async fn a_restarted_host_knows_its_threads_and_checks_their_worktrees() {
        let host = Host::new().await;
        let draft = host.worktree_thread("plus-1").await.unwrap();
        host.send(&draft.id, "hello").await.unwrap();
        let ready = host.stored(&draft.id).await;

        let host = host.restarted().await;
        let stored = host.stored(&draft.id).await;
        assert_eq!(
            (
                stored.workspace.clone(),
                stored.cwd.clone(),
                stored.checkout_origin.clone()
            ),
            (
                ready.workspace.clone(),
                ready.cwd.clone(),
                ready.checkout_origin.clone()
            )
        );
        assert_eq!(
            (stored.role, stored.ide_binding.clone()),
            (Some(ChatRole::Project), draft.ide_binding.clone())
        );
        assert_eq!(host.worktree_thread("plus-1").await.unwrap().id, draft.id);

        std::fs::remove_dir_all(host.worktree_of(&draft)).unwrap();
        assert_eq!(
            host.send(&draft.id, "again").await.unwrap_err().code,
            ErrorCode::Conflict
        );
        assert!(host.agent.cwds.lock().unwrap().is_empty());
        assert_eq!(
            host.core
                .handle(Request::DeleteThread {
                    thread_id: draft.id.clone()
                })
                .await
                .unwrap_err()
                .code,
            ErrorCode::Conflict
        );
    }

    #[tokio::test]
    async fn a_project_lists_its_own_threads_and_those_bound_to_none() {
        let host = Host::new().await;
        let mine = host
            .project_thread(host.binding(REUSE_ORIGINAL, "a"))
            .await
            .unwrap();
        let mut theirs = host.binding(REUSE_ORIGINAL, "b");
        theirs.project_path = host.fixture.backend().to_string_lossy().into_owned();
        theirs.project_kind = "folder".into();
        let theirs = host.project_thread(theirs).await.unwrap();
        let legacy = thread(
            host.core
                .handle(Request::CreateThread {
                    project_id: host.project.clone(),
                    harness: fake(),
                    title: None,
                })
                .await,
        )
        .unwrap();
        let lead = thread(
            host.core
                .handle(Request::CreateLeadThread {
                    project_id: host.project.clone(),
                    harness: fake(),
                })
                .await,
        )
        .unwrap();
        assert_eq!((lead.role, lead.ide_binding), (Some(ChatRole::Lead), None));

        let owner = mine.ide_binding.clone().unwrap().project_path;
        let listed = listed(
            host.core
                .handle(Request::ListProjectThreads {
                    project_id: host.project.clone(),
                    owner,
                    query: None,
                })
                .await,
        );
        assert!(listed.contains(&mine.id.to_string()) && listed.contains(&legacy.id.to_string()));
        assert!(!listed.contains(&theirs.id.to_string()) && !listed.contains(&lead.id.to_string()));
    }

    #[tokio::test]
    async fn a_thread_of_a_project_that_is_no_files_works_in_a_folder_of_its_own() {
        let host = Host::new().await;
        let mut binding = host.binding(NEW_INSTANCE, "a");
        binding.files = false;
        binding.choice = "session".into();
        let own = host.project_thread(binding).await.unwrap();
        assert!(own.cwd.ends_with(own.id.as_str()) && Path::new(&own.cwd).is_dir());
        assert!(!Path::new(&own.cwd).starts_with(host.fixture.backend()));

        let mut elsewhere = host.binding(REUSE_ORIGINAL, "b");
        elsewhere.project_path = host.fixture.repo.to_string_lossy().into_owned();
        assert_eq!(
            host.project_thread(elsewhere).await.unwrap_err().code,
            ErrorCode::BadRequest
        );
        assert_eq!(
            host.project_thread(host.binding(MAPPED_CHECKOUT, "c"))
                .await
                .unwrap_err()
                .code,
            ErrorCode::BadRequest
        );
    }
}
