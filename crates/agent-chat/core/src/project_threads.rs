//! The threads code-code makes for a machine's Lead and for its projects' chats: who
//! started each (its role), the IDE workspace code-code bound a project's thread to,
//! and, for a thread that will work in a worktree of its own, where that worktree
//! starts (pinned when the thread is made, made when its first message is sent).
//!
//! A project's thread is made once per gesture: asking again with the same request id
//! answers the thread made for it, so a request whose answer was lost can be sent again.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use loft_protocol::{
    ChatRole, CheckoutOrigin, ErrorBody, ErrorCode, Event, HarnessId, IdeBinding, MAPPED_CHECKOUT,
    MadeAs, NEW_INSTANCE, ProjectId, REUSE_ORIGINAL, Response, Thread, ThreadId, ThreadWorkspace,
    WorktreeBase,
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
        if let Some(thread) = self.thread_made_for(&project_id, &binding, false)? {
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
        bind(&mut thread, binding);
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
        if let Some(thread) = self.thread_made_for(&project_id, &binding, true)? {
            return Ok(Response::Thread { thread });
        }
        let in_worktree = binding.provisioning == MAPPED_CHECKOUT;
        if !(in_worktree || binding.provisioning == REUSE_ORIGINAL) || !binding.files {
            return Err(bad_request(
                "A worktree thread needs a project of files bound to a worktree of its own or to the project",
            ));
        }
        let root = self.project_root(&project_id)?;
        let project = check_project_path(&binding, &root)?;
        let worktrees_dir = self.opts().worktrees_dir.clone();
        let pinned = tokio::task::spawn_blocking(move || worktrees::pin(&project, &worktrees_dir))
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
        bind(&mut thread, binding);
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

    /// The worktrees of the repository the thread `id`'s own worktree is made from that
    /// it may work in instead (`worktrees::list`).
    pub(crate) async fn list_thread_worktrees(&self, id: &ThreadId) -> CoreResult<Response> {
        let root = self.opts().worktrees_dir.clone();
        let worktrees = self
            .with_pinned(id, move |origin| worktrees::list(&root, &origin))
            .await?;
        Ok(Response::GitWorktrees { worktrees })
    }

    /// The branches of the repository of the thread `id` (`worktrees::branches`).
    pub(crate) async fn list_thread_branches(&self, id: &ThreadId) -> CoreResult<Response> {
        let branches = self
            .with_pinned(id, |origin| worktrees::branches(&origin))
            .await?;
        Ok(Response::ThreadBranches { branches })
    }

    /// How many files the Git checkout each of `ids` works in has changed, for those
    /// working in a checkout of files now: not those whose worktree is not made, nor
    /// those of a workspace without files. A checkout several of them work in is
    /// counted once, and each of them has its count, whichever agent changed them; a
    /// thread whose folder is in no checkout has none, which is not a count of 0.
    pub(crate) async fn count_thread_changes(&self, ids: Vec<ThreadId>) -> CoreResult<Response> {
        let mut folders: Vec<(ThreadId, PathBuf)> = Vec::new();
        for id in ids {
            let Some(thread) = self.with_store(|s| s.thread(&id))? else {
                continue;
            };
            let has_files = thread.ide_binding.as_ref().is_none_or(|binding| binding.files);
            if let Some(folder) = thread.checkout_folder().filter(|_| has_files) {
                folders.push((id, PathBuf::from(folder)));
            }
        }
        let (changed_files, branches) = tokio::task::spawn_blocking(move || {
            let mut checkouts: BTreeMap<PathBuf, Vec<ThreadId>> = BTreeMap::new();
            for (id, folder) in folders {
                if let Some(root) = worktrees::checkout_root(&folder) {
                    checkouts.entry(root).or_default().push(id);
                }
            }
            let mut counts = BTreeMap::new();
            let mut branches = BTreeMap::new();
            for (root, ids) in checkouts {
                if let Some((branch, count)) = worktrees::checkout_status(&root) {
                    for id in ids {
                        counts.insert(id.clone(), count);
                        branches.insert(id, branch.clone());
                    }
                }
            }
            (counts, branches)
        })
        .await
        .map_err(internal)?;
        Ok(Response::ThreadChanges { changed_files, branches })
    }

    /// What `read` finds, off the async threads, of the repository of the thread `id`,
    /// made with its project's commit pinned.
    async fn with_pinned<T: Send + 'static>(
        &self,
        id: &ThreadId,
        read: impl FnOnce(CheckoutOrigin) -> anyhow::Result<T> + Send + 'static,
    ) -> CoreResult<T> {
        let thread = self
            .with_store(|s| s.thread(id))?
            .ok_or_else(|| ErrorBody::new(ErrorCode::NotFound, "thread not found"))?;
        let origin = thread.checkout_origin.ok_or_else(|| {
            ErrorBody::new(
                ErrorCode::Conflict,
                "This thread was not made with its project's commit pinned",
            )
        })?;
        tokio::task::spawn_blocking(move || read(origin))
            .await
            .map_err(internal)?
            .map_err(|error| ErrorBody::new(ErrorCode::Conflict, format!("{error:#}")))
    }

    /// The thread made for the gesture of `binding` before, if one was: the same one,
    /// for a request sent again; an error when that gesture made a thread of another
    /// project, choice or settings, or `pinned` (with its project's commit pinned) when
    /// it was not, or the other way round. Where the thread moved since does not count.
    fn thread_made_for(
        &self,
        project_id: &ProjectId,
        binding: &IdeBinding,
        pinned: bool,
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
        let same = made
            .ide_binding
            .as_ref()
            .is_some_and(|made| made.made_by(binding));
        if &made.project_id != project_id || !same || made.checkout_origin.is_some() != pinned {
            return Err(ErrorBody::new(
                ErrorCode::Conflict,
                "This request already made another thread",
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

/// The project `binding` names, made canonical, when it is in the folder `root` of the
/// host's project: the folder itself, or a project file in it.
fn check_project_path(binding: &IdeBinding, root: &Path) -> CoreResult<PathBuf> {
    let path = loft_config::canonicalize(&binding.project_path)
        .map_err(|error| bad_request(format!("{}: {error}", binding.project_path)))?;
    let dir = if path.is_dir() {
        path.as_path()
    } else {
        path.parent().unwrap_or(&path)
    };
    let root = loft_config::canonicalize(root).map_err(internal)?;
    if dir != root {
        return Err(bad_request(format!(
            "{} is not a project of {}",
            binding.project_path,
            root.display()
        )));
    }
    Ok(path)
}

/// Make `thread` a project chat's thread bound to `binding`, as first made, at the first
/// revision of where it works.
fn bind(thread: &mut Thread, mut binding: IdeBinding) {
    binding.made_as = Some(Box::new(MadeAs {
        choice: binding.choice.clone(),
        provisioning: binding.provisioning.clone(),
    }));
    thread.role = Some(ChatRole::Project);
    thread.ide_binding = Some(binding);
    thread.workspace_revision = 1;
}

fn bad_request(message: impl Into<String>) -> ErrorBody {
    ErrorBody::new(ErrorCode::BadRequest, message.into())
}

/// What a list of threads and a thread's outcome say of where it works: the IDE project
/// it is bound to, its choice, and for a worktree its name, its branch and where it
/// started. `branch` is a branch the thread's worktree is on, as last seen; the branch
/// a worktree not made yet will be on is only `proposed_branch`, and the project's
/// checkout's branch, which the host does not read here, is never said.
pub(crate) fn workspace_json(thread: &Thread) -> serde_json::Value {
    let binding = thread.ide_binding.as_ref();
    let origin = thread.checkout_origin.as_ref();
    let worktree_name = match &thread.workspace {
        ThreadWorkspace::Worktree { path, .. } => Path::new(path)
            .file_name()
            .map(|name| name.to_string_lossy().into_owned()),
        _ => origin.map(|origin| origin.worktree_name.clone()),
    };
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
        "branch": thread.workspace.branch(),
        "proposed_branch": thread.workspace.is_new_worktree().then(|| origin.map(CheckoutOrigin::branch)).flatten(),
        "workspace_revision": thread.workspace_revision,
        "worktree_name": worktree_name,
        "base_branch": origin.map(|origin| &origin.base_branch),
        "base_oid": origin.map(|origin| &origin.base_oid),
    })
}

#[cfg(test)]
mod tests {
    use std::path::{Path, PathBuf};
    use std::sync::{Arc, Mutex};

    use loft_harness::fake::FakeHarness;
    use loft_harness::{Harness, SessionConfig, SessionHandle};
    use loft_protocol::{
        ChatRole, ErrorCode, HarnessId, IdeBinding, ItemBody, MAPPED_CHECKOUT, NEW_INSTANCE,
        ProjectId, REUSE_ORIGINAL, Request, Response, Thread, ThreadId, ThreadStatus,
        ThreadWorkspace, WorkIn,
    };

    use crate::thread::ThreadCmd;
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
                made_as: None,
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

        /// Have the thread `id` work where `work_in` says, as of `expected`.
        async fn choose(&self, id: &ThreadId, expected: u64, work_in: WorkIn) -> CoreResult<Thread> {
            thread(
                self.core
                    .handle(Request::ChooseThreadWorkspace {
                        thread_id: id.clone(),
                        expected_revision: expected,
                        work_in,
                    })
                    .await,
            )
        }

        /// Send `text` to the thread `id` as of the revision `revision` of where it works.
        async fn send_at(&self, id: &ThreadId, revision: u64, text: &str) -> CoreResult<Response> {
            self.core
                .handle(Request::SendMessageAt {
                    thread_id: id.clone(),
                    text: text.into(),
                    attachments: Vec::new(),
                    workspace_revision: revision,
                })
                .await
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

        /// Wait until the thread `id` stops working, for at most a few seconds.
        async fn idle(&self, id: &ThreadId) {
            for _ in 0..250 {
                if self.stored(id).await.status == ThreadStatus::Idle {
                    return;
                }
                tokio::time::sleep(std::time::Duration::from_millis(20)).await;
            }
            panic!("the thread kept working");
        }

        async fn set_branch(&self, id: &ThreadId, branch: Option<&str>) -> CoreResult<Thread> {
            thread(
                self.core
                    .handle(Request::SetThreadBranchAt {
                        expected_revision: self.stored(id).await.workspace_revision,
                        thread_id: id.clone(),
                        branch: branch.map(str::to_owned),
                    })
                    .await,
            )
        }

        /// Switch to `branch` for the agent of the thread `id`, at work.
        async fn switch_in_turn(&self, id: &ThreadId, branch: &str) -> CoreResult<Thread> {
            let request = Request::SwitchBranchInTurn { thread_id: id.clone(), branch: branch.into() };
            thread(self.core.handle(request).await)
        }

        /// The branch checked out in `dir`'s checkout.
        fn checked_out(&self, dir: &Path) -> String {
            self.fixture
                .git(&[
                    "-C",
                    dir.to_str().unwrap(),
                    "symbolic-ref",
                    "--short",
                    "HEAD",
                ])
                .trim()
                .to_owned()
        }

        /// The commit checked out in `dir`'s checkout.
        fn head_of(&self, dir: &Path) -> String {
            self.fixture
                .git(&["-C", dir.to_str().unwrap(), "rev-parse", "HEAD"])
                .trim()
                .to_owned()
        }

        fn assert_agent_started_in(&self, expected: &Path) {
            let dirs = self.agent.cwds.lock().unwrap();
            assert_eq!(dirs.len(), 1);
            assert_eq!(canonical(&dirs[0]), canonical(expected));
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
            config_file: Some(home.join("config.toml")),
            chats_dir: home.join("chats"),
            attachments_dir: home.join("attachments"),
            worktrees_dir: fixture.worktrees.clone(),
            ..CoreOptions::default()
        };
        Core::new(store, vec![agent], opts)
    }

    /// A worktree of the thread's own, on its own branch.
    fn own() -> WorkIn {
        WorkIn::NewWorktree { branch: None }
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
        loft_config::canonicalize(path).unwrap()
    }

    #[tokio::test]
    async fn reconnect_keeps_the_thread_and_resumes_only_after_the_turn_finishes() {
        let host = Host::new().await;
        let thread = host.project_thread(host.binding(REUSE_ORIGINAL, "reconnect")).await.unwrap();
        let reconnect = || Request::ReconnectAgent { thread_id: thread.id.clone() };
        host.send(&thread.id, "slow").await.unwrap();
        assert_eq!(host.core.handle(reconnect()).await.unwrap_err().code, ErrorCode::Conflict);
        host.idle(&thread.id).await;
        let before = host.stored(&thread.id).await;
        assert!(before.native_session_id.is_some());
        host.core.handle(reconnect()).await.unwrap();
        assert_eq!(host.agent.cwds.lock().unwrap().len(), 1);
        host.send(&thread.id, "again").await.unwrap();
        host.idle(&thread.id).await;
        assert_eq!(host.agent.cwds.lock().unwrap().len(), 2);
        assert_eq!(host.stored(&thread.id).await.native_session_id, before.native_session_id);
    }

    #[tokio::test]
    async fn the_title_a_user_gave_is_not_replaced_by_one_made_for_the_thread() {
        let host = Host::new().await;
        let rename = |id: &ThreadId, title: &str| Request::RenameThread { thread_id: id.clone(), title: title.into() };
        let generated = |placeholder: &str| ThreadCmd::GeneratedTitle { placeholder: placeholder.into(), title: "Generated".into() };
        let before = host.project_thread(host.binding(REUSE_ORIGINAL, "before")).await.unwrap().id;
        host.core.handle(rename(&before, " Mine ")).await.unwrap();
        host.send(&before, "hello").await.unwrap();
        host.idle(&before).await;
        assert_eq!(host.stored(&before).await.title, "Mine");

        let after = host.project_thread(host.binding(REUSE_ORIGINAL, "after")).await.unwrap().id;
        host.send(&after, "hello").await.unwrap();
        host.idle(&after).await;
        let placeholder = host.stored(&after).await.title;
        host.core.handle(rename(&after, "Mine too")).await.unwrap();
        assert!(host.core.thread_handle(&after).unwrap().send(generated(&placeholder)).is_ok());
        assert_eq!(host.core.handle(rename(&after, "")).await.unwrap_err().code, ErrorCode::BadRequest);
        host.send(&after, "again").await.unwrap();
        host.idle(&after).await;
        assert_eq!(host.stored(&after).await.title, "Mine too");
    }

    #[tokio::test]
    async fn reconnect_refuses_to_stop_background_agents_after_a_turn() {
        let host = Host::new().await;
        let thread = host.project_thread(host.binding(REUSE_ORIGINAL, "background")).await.unwrap();
        host.send(&thread.id, "bgagents").await.unwrap();
        host.idle(&thread.id).await;
        let result = host.core.handle(Request::ReconnectAgent { thread_id: thread.id }).await;
        assert_eq!(result.unwrap_err().code, ErrorCode::Conflict);
        host.core.shutdown().await;
    }

    #[tokio::test]
    async fn the_last_model_is_kept_on_its_host_across_restarts() {
        let host = Host::new().await;
        let key = loft_protocol::DEFAULT_MODEL_SETTING;
        for model in ["first", "last"] {
            host.core.handle(Request::ChangeSetting {
                key: key.into(),
                value: serde_json::json!({ "agent": fake(), "model": model }),
                from: None,
            }).await.unwrap();
        }
        let host = host.restarted().await;
        let other = Host::new().await;
        for (host, expected) in [(&host, Some("last")), (&other, None)] {
            let Response::Json { value } = host.core.handle(Request::GetSettings).await.unwrap() else {
                panic!()
            };
            assert_eq!(value[key]["model"].as_str(), expected);
        }
    }

    #[tokio::test]
    async fn the_last_permission_mode_is_kept_on_its_host_across_restarts() {
        async fn kept(host: &Host) -> Option<serde_json::Value> {
            let Response::Json { value } = host.core.handle(Request::GetSettings).await.unwrap() else {
                panic!()
            };
            value.get(loft_protocol::DEFAULT_PERMISSION_MODE_SETTING).cloned()
        }
        let mut host = Host::new().await;
        assert_eq!(kept(&host).await, None);
        for mode in [serde_json::json!("full-access"), serde_json::Value::Null] {
            let key = loft_protocol::DEFAULT_PERMISSION_MODE_SETTING.to_owned();
            host.core.handle(Request::ChangeSetting { key, value: mode.clone(), from: None }).await.unwrap();
            host = host.restarted().await;
            assert_eq!(kept(&host).await, Some(mode));
        }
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
        host.assert_agent_started_in(&worktree.join("backend"));
        assert_eq!(
            canonical(Path::new(&ready.cwd)),
            canonical(&worktree.join("backend"))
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
    async fn each_thread_counts_the_files_changed_in_the_checkout_where_it_works() {
        let host = Host::new().await;
        let local = host.pinned_thread(REUSE_ORIGINAL, "plus-1").await.unwrap();
        let unmade = host.worktree_thread("plus-2").await.unwrap();
        let made = host.worktree_thread("plus-3").await.unwrap();
        let sharing = host.pinned_thread(REUSE_ORIGINAL, "plus-4").await.unwrap();
        let without_files = IdeBinding {
            files: false,
            choice: "scratch".into(),
            ..host.binding(NEW_INSTANCE, "plus-5")
        };
        let model = host.project_thread(without_files).await.unwrap();
        thread(
            host.core
                .handle(Request::PrepareThreadWorkspace {
                    thread_id: made.id.clone(),
                })
                .await,
        )
        .unwrap();
        std::fs::write(
            host.fixture.backend().join("Shop.slnx"),
            "<Solution></Solution>",
        )
        .unwrap();
        let counted = host
            .core
            .handle(Request::CountThreadChanges {
                thread_ids: vec![
                    local.id.clone(),
                    unmade.id.clone(),
                    made.id.clone(),
                    sharing.id.clone(),
                    model.id.clone(),
                ],
            })
            .await;
        let Ok(Response::ThreadChanges { changed_files, branches }) = counted else {
            panic!("no counts: {counted:?}");
        };
        assert_eq!(branches[&local.id], "develop");
        assert_eq!(branches[&sharing.id], "develop");
        assert!(branches[&made.id].starts_with("code-code/"));
        assert_eq!(
            changed_files,
            std::collections::BTreeMap::from([(local.id, 1), (made.id, 0), (sharing.id, 1)]),
            "a worktree not made yet and a workspace without files work in no checkout"
        );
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
        assert_eq!(draft.workspace_revision, 1);

        let local = host.choose(&draft.id, 1, WorkIn::Local).await.unwrap();
        assert_eq!(
            (local.workspace.clone(), local.cwd.as_str(), local.workspace_revision),
            (
                ThreadWorkspace::Local,
                canonical(&host.fixture.backend()).to_string_lossy().as_ref(),
                2
            )
        );
        assert_eq!(
            local.ide_binding.as_ref().map(|b| b.provisioning.as_str()),
            Some(REUSE_ORIGINAL)
        );
        assert_eq!(local.checkout_origin, draft.checkout_origin);
        let back = host.choose(&draft.id, 2, own()).await.unwrap();
        assert!(matches!(back.workspace, ThreadWorkspace::Worktree { .. }));
        assert_eq!(canonical(Path::new(&back.cwd)), canonical(Path::new(&draft.cwd)));
        let local = host.choose(&draft.id, 3, WorkIn::Local).await.unwrap();

        host.send_at(&local.id, 4, "hello").await.unwrap();
        host.assert_agent_started_in(&host.fixture.backend());
        assert!(host.worktree_of(&draft).exists(), "the worktree made is kept");
        assert_eq!(
            host.choose(&draft.id, 4, own()).await.unwrap_err().code,
            ErrorCode::Conflict
        );
        let based = host
            .core
            .handle(Request::SetThreadWorkspace {
                thread_id: draft.id.clone(),
                worktree: true,
                base: Some(loft_protocol::WorktreeBase {
                    branch: "main".into(),
                    remote: None,
                }),
                path: None,
            })
            .await;
        assert_eq!(based.unwrap_err().code, ErrorCode::BadRequest);
    }

    #[tokio::test]
    async fn a_pinned_thread_moves_between_the_project_folder_and_its_worktree_until_it_starts() {
        let host = Host::new().await;
        let pinned = host.fixture.head();
        let local = host.pinned_thread(REUSE_ORIGINAL, "plus-1").await.unwrap();
        assert_eq!(
            (local.workspace.clone(), local.cwd.as_str()),
            (
                ThreadWorkspace::Local,
                canonical(&host.fixture.backend()).to_string_lossy().as_ref()
            )
        );
        assert!(local.checkout_origin.is_some());
        assert!(!host.worktree_of(&local).exists() && host.branches().is_empty());
        host.fixture.git(&["switch", "-q", "-c", "release"]);
        host.fixture.commit("on release");

        let made = host.choose(&local.id, 1, own()).await.unwrap();
        assert!(matches!(made.workspace, ThreadWorkspace::Worktree { .. }));
        assert_eq!(
            made.ide_binding.as_ref().map(|b| b.provisioning.as_str()),
            Some(MAPPED_CHECKOUT)
        );
        assert_eq!(made.workspace_revision, 2);
        assert_eq!(host.head_of(&host.worktree_of(&local)), pinned);

        let back = host.choose(&local.id, 2, WorkIn::Local).await.unwrap();
        assert_eq!(
            (back.workspace, back.cwd.as_str()),
            (
                ThreadWorkspace::Local,
                canonical(&host.fixture.backend()).to_string_lossy().as_ref()
            )
        );
        assert!(
            host.worktree_of(&local).exists(),
            "moving back removed the worktree"
        );
        let again = host.choose(&local.id, 3, own()).await.unwrap();
        assert_eq!(
            (again.workspace, again.cwd, again.workspace_revision),
            (made.workspace.clone(), made.cwd.clone(), 4)
        );
        assert_eq!(host.branches().lines().count(), 1);
        host.send_at(&local.id, 4, "hello").await.unwrap();
        assert_eq!(
            host.choose(&local.id, 4, WorkIn::Local).await.unwrap_err().code,
            ErrorCode::Conflict
        );
        let refused = host.pinned_thread(NEW_INSTANCE, "plus-2").await;
        assert_eq!(refused.unwrap_err().code, ErrorCode::BadRequest);
    }

    #[tokio::test]
    async fn a_choice_or_first_message_made_as_of_an_older_revision_changes_nothing() {
        let host = Host::new().await;
        let draft = host.pinned_thread(REUSE_ORIGINAL, "plus-1").await.unwrap();
        host.core
            .handle(Request::SetDraft {
                thread_id: draft.id.clone(),
                text: "the task".into(),
            })
            .await
            .unwrap();
        let moved = host.choose(&draft.id, 1, own()).await.unwrap();

        let stale = host.choose(&draft.id, 1, WorkIn::Local).await.unwrap_err();
        assert_eq!(stale.code, ErrorCode::Conflict);
        let stale = host.send_at(&draft.id, 1, "the task").await.unwrap_err();
        assert_eq!(stale.code, ErrorCode::Conflict);
        let kept = host.stored(&draft.id).await;
        assert_eq!(
            (kept.workspace.clone(), kept.workspace_revision, kept.draft.as_deref()),
            (moved.workspace.clone(), 2, Some("the task"))
        );
        assert!(!kept.is_started() && host.agent.cwds.lock().unwrap().is_empty());

        host.send_at(&draft.id, 2, "the task").await.unwrap();
        assert_eq!(
            host.agent.cwds.lock().unwrap().as_slice(),
            [PathBuf::from(&moved.cwd)]
        );
    }

    #[tokio::test]
    async fn a_worktree_left_by_a_host_stopped_while_making_it_is_taken_as_made() {
        let host = Host::new().await;
        let draft = host.pinned_thread(REUSE_ORIGINAL, "plus-1").await.unwrap();
        let origin = draft.checkout_origin.clone().unwrap();
        crate::worktrees::prepare(&host.fixture.worktrees, &origin).unwrap();

        let host = host.restarted().await;
        let adopted = host.choose(&draft.id, 1, own()).await.unwrap();
        assert!(matches!(adopted.workspace, ThreadWorkspace::Worktree { .. }));
        assert_eq!(host.branches().lines().count(), 1);
    }

    #[tokio::test]
    async fn a_project_file_missing_where_the_thread_would_work_is_refused_before_its_agent_starts()
    {
        let host = Host::new().await;
        let other = host.fixture.backend().join("Other.slnx");
        std::fs::write(&other, "<Solution />").unwrap();
        let mut binding = host.binding(REUSE_ORIGINAL, "plus-1");
        binding.project_path = other.to_string_lossy().into_owned();
        let draft = thread(
            host.core
                .handle(Request::CreateWorktreeThread {
                    project_id: host.project.clone(),
                    harness: fake(),
                    ide_binding: binding,
                })
                .await,
        )
        .unwrap();
        assert_eq!(
            draft.checkout_origin.as_ref().unwrap().project_file.as_deref(),
            Some("Other.slnx")
        );

        let refused = host.choose(&draft.id, 1, own()).await.unwrap_err();
        assert_eq!(refused.code, ErrorCode::Conflict);
        assert!(refused.message.contains("Other.slnx"), "{}", refused.message);
        assert!(!host.worktree_of(&draft).exists() && host.branches().is_empty());
        assert_eq!(host.stored(&draft.id).await.workspace_revision, 1);

        let siblings = host.fixture.repo.parent().unwrap();
        let feature = siblings.join("feature");
        host.fixture
            .git(&["worktree", "add", "-q", "-b", "feature", feature.to_str().unwrap()]);
        let refused = host
            .choose(
                &draft.id,
                1,
                WorkIn::Existing {
                    path: feature.to_string_lossy().into_owned(),
                },
            )
            .await
            .unwrap_err();
        assert_eq!(refused.code, ErrorCode::Conflict);

        std::fs::remove_file(&other).unwrap();
        assert_eq!(
            host.send_at(&draft.id, 1, "hello").await.unwrap_err().code,
            ErrorCode::Conflict
        );
        assert!(host.agent.cwds.lock().unwrap().is_empty());
    }

    #[tokio::test]
    async fn a_request_sent_again_after_its_thread_moved_answers_it_and_no_other_request_does() {
        let host = Host::new().await;
        let made = host.pinned_thread(REUSE_ORIGINAL, "plus-1").await.unwrap();
        host.choose(&made.id, 1, own()).await.unwrap();
        let again = host.pinned_thread(REUSE_ORIGINAL, "plus-1").await.unwrap();
        assert_eq!(again.id, made.id);

        let other_choice = host.worktree_thread("plus-1").await.unwrap_err();
        assert_eq!(other_choice.code, ErrorCode::Conflict);
        let unpinned = host
            .project_thread(host.binding(REUSE_ORIGINAL, "plus-1"))
            .await
            .unwrap_err();
        assert_eq!(unpinned.code, ErrorCode::Conflict);
        let mut settings = host.binding(REUSE_ORIGINAL, "plus-1");
        settings.settings = Some(loft_protocol::BindingSettings {
            version: 1,
            value: "sandbox".into(),
        });
        let settings = host
            .core
            .handle(Request::CreateWorktreeThread {
                project_id: host.project.clone(),
                harness: fake(),
                ide_binding: settings,
            })
            .await;
        assert_eq!(settings.unwrap_err().code, ErrorCode::Conflict);
    }

    #[tokio::test]
    async fn a_pinned_thread_works_in_a_worktree_made_before_on_the_branch_it_has() {
        let host = Host::new().await;
        let local = host.pinned_thread(REUSE_ORIGINAL, "plus-1").await.unwrap();
        let siblings = host.fixture.repo.parent().unwrap();
        let feature = siblings.join("feature");
        let detached = siblings.join("detached");
        host.fixture.git(&[
            "worktree",
            "add",
            "-q",
            "-b",
            "feature",
            feature.to_str().unwrap(),
        ]);
        host.fixture.git(&[
            "worktree",
            "add",
            "-q",
            "--detach",
            detached.to_str().unwrap(),
        ]);
        thread(
            host.core
                .handle(Request::PrepareThreadWorkspace {
                    thread_id: host.worktree_thread("plus-2").await.unwrap().id,
                })
                .await,
        )
        .unwrap();
        let existing = |path: &Path| WorkIn::Existing {
            path: path.to_string_lossy().into_owned(),
        };
        let Ok(Response::GitWorktrees { worktrees }) = host
            .core
            .handle(Request::ListThreadWorktrees {
                thread_id: local.id.clone(),
            })
            .await
        else {
            panic!("no worktrees");
        };
        let found: Vec<&str> = worktrees.iter().map(|w| w.branch.as_str()).collect();
        assert_eq!(found.len(), 2, "{found:?}");
        assert!(found[0].starts_with("code-code/") && found[1] == "feature");

        let moved = host.choose(&local.id, 1, existing(&feature)).await.unwrap();
        assert_eq!(
            (moved.workspace.clone(), moved.cwd.clone()),
            (
                ThreadWorkspace::Worktree {
                    path: feature.to_string_lossy().into_owned(),
                    branch: "feature".into(),
                    base: "develop".into(),
                },
                feature.join("backend").to_string_lossy().into_owned()
            )
        );
        assert_eq!(
            moved.ide_binding.as_ref().map(|b| b.provisioning.as_str()),
            Some(MAPPED_CHECKOUT)
        );
        for refused in [&host.fixture.repo, &detached, &host.worktree_of(&local)] {
            assert_eq!(
                host.choose(&local.id, 2, existing(refused)).await.unwrap_err().code,
                ErrorCode::Conflict
            );
        }
        let legacy = host
            .core
            .handle(Request::SetThreadWorkspace {
                thread_id: local.id.clone(),
                worktree: false,
                base: None,
                path: Some(feature.to_string_lossy().into_owned()),
            })
            .await;
        assert_eq!(legacy.unwrap_err().code, ErrorCode::BadRequest);
        let own_made = host.choose(&local.id, 2, own()).await.unwrap();
        assert!(matches!(own_made.workspace, ThreadWorkspace::Worktree { .. }));
        assert_ne!(own_made.cwd, moved.cwd);
        host.choose(&local.id, 3, existing(&feature)).await.unwrap();

        host.send_at(&local.id, 4, "hello").await.unwrap();
        assert_eq!(
            host.agent.cwds.lock().unwrap().as_slice(),
            [feature.join("backend")]
        );
        assert_eq!(host.checked_out(&feature), "feature");
        assert_eq!(host.stored(&local.id).await.workspace, moved.workspace);
        assert_eq!(
            host.choose(&local.id, 4, WorkIn::Local).await.unwrap_err().code,
            ErrorCode::Conflict
        );
    }

    #[tokio::test]
    async fn a_pinned_thread_switches_its_branch_while_it_does_not_work() {
        let host = Host::new().await;
        host.fixture.git(&["branch", "feature"]);
        host.fixture.git(&["branch", "other"]);
        host.fixture.git(&["branch", "pending"]);
        let thread_of = host.pinned_thread(REUSE_ORIGINAL, "plus-1").await.unwrap();
        let id = thread_of.id.clone();
        let Ok(Response::ThreadBranches { branches }) = host
            .core
            .handle(Request::ListThreadBranches {
                thread_id: id.clone(),
            })
            .await
        else {
            panic!("no branches");
        };
        let develop = branches.iter().find(|b| b.name == "develop").unwrap();
        assert_eq!(
            develop.checked_out_in.as_deref().map(Path::new),
            Some(host.fixture.repo.as_path())
        );
        assert!(
            branches
                .iter()
                .any(|b| b.name == "feature" && b.checked_out_in.is_none())
        );

        host.set_branch(&id, Some("feature")).await.unwrap();
        assert_eq!(host.checked_out(&host.fixture.repo), "feature");
        let switched_back = host.set_branch(&id, Some("develop")).await.unwrap();
        assert_eq!(switched_back.workspace_revision, 1, "a branch is not a move");
        assert_eq!(
            host.set_branch(&id, None).await.unwrap_err().code,
            ErrorCode::BadRequest
        );
        assert_eq!(
            host.set_branch(&id, Some("nowhere"))
                .await
                .unwrap_err()
                .code,
            ErrorCode::Conflict
        );

        let on = |branch: &str| WorkIn::NewWorktree {
            branch: Some(branch.to_owned()),
        };
        assert_eq!(
            host.choose(&id, 1, on("develop")).await.unwrap_err().code,
            ErrorCode::Conflict,
            "develop is checked out in the project"
        );
        let chosen = host.choose(&id, 1, on("feature")).await.unwrap();
        assert_eq!(
            chosen.checkout_origin.unwrap().worktree_branch.as_deref(),
            Some("feature")
        );
        let worktree = host.worktree_of(&thread_of);
        assert_eq!(host.checked_out(&worktree), "feature");
        host.send_at(&id, 2, "hello").await.unwrap();
        host.idle(&id).await;
        assert!(host.branches().is_empty(), "no branch of its own was made");

        let switched = host.set_branch(&id, Some("other")).await.unwrap();
        assert_eq!(switched.workspace.branch(), Some("other"));
        assert_eq!(host.checked_out(&worktree), "other");
        assert_eq!(host.checked_out(&host.fixture.repo), "develop");
        host.send(&id, "again").await.unwrap();
        host.idle(&id).await;
        assert_eq!(host.stored(&id).await.workspace.branch(), Some("other"));
        assert_eq!(host.agent.cwds.lock().unwrap().len(), 1);

        let pending = host.worktree_thread("plus-2").await.unwrap();
        let chosen = host.set_branch(&pending.id, Some("pending")).await.unwrap();
        assert_eq!(
            chosen.checkout_origin.unwrap().worktree_branch.as_deref(),
            Some("pending")
        );
        let made = thread(
            host.core
                .handle(Request::PrepareThreadWorkspace {
                    thread_id: pending.id.clone(),
                })
                .await,
        )
        .unwrap();
        assert_eq!(made.workspace.branch(), Some("pending"));
    }

    /// Two threads of one checkout: one's branch switch is refused while the other's
    /// agent works there, and that agent hears at its next turn that the branch changed.
    #[tokio::test]
    async fn a_shared_checkout_switches_while_no_agent_works_there_and_its_agents_hear_of_it() {
        let host = Host::new().await;
        host.fixture.git(&["branch", "feature"]);
        let first = host.pinned_thread(REUSE_ORIGINAL, "plus-1").await.unwrap();
        let second = host.pinned_thread(REUSE_ORIGINAL, "plus-2").await.unwrap();
        host.send(&first.id, "hello").await.unwrap();
        host.idle(&first.id).await;
        let seen = host.stored(&first.id).await.seen_branch;
        assert_eq!(seen.as_deref(), Some("develop"));

        let root = crate::worktrees::checkout_root(&host.fixture.repo).unwrap();
        let working = crate::checkout_gates::enter_turn(root).unwrap();
        let refused = host.set_branch(&second.id, Some("feature")).await.unwrap_err();
        assert_eq!(refused.code, ErrorCode::Conflict);
        assert_eq!(host.checked_out(&host.fixture.repo), "develop");
        drop(working);
        host.set_branch(&second.id, Some("feature")).await.unwrap();
        assert_eq!(host.checked_out(&host.fixture.repo), "feature");

        host.send(&first.id, "again").await.unwrap();
        host.idle(&first.id).await;
        let seen = host.stored(&first.id).await.seen_branch;
        assert_eq!(seen.as_deref(), Some("feature"));
        let items = host.core.with_store(|s| s.items(&first.id)).unwrap();
        assert!(items.iter().any(|item| matches!(
            &item.body,
            ItemBody::Notice { text, .. } if text.contains("from develop to feature")
        )));
        let root = crate::worktrees::checkout_root(&host.fixture.repo).unwrap();
        drop(crate::checkout_gates::enter_switch(root).unwrap());
    }

    /// An agent at work switches the checkout its turn holds, unless another works there too,
    /// and is not told later that somebody else did.
    #[tokio::test]
    async fn an_agent_switches_the_checkout_it_works_in_while_no_other_does() {
        let host = Host::new().await;
        host.fixture.git(&["branch", "feature"]);
        let first = host.pinned_thread(REUSE_ORIGINAL, "plus-1").await.unwrap();
        let second = host.pinned_thread(REUSE_ORIGINAL, "plus-2").await.unwrap();
        host.send(&first.id, "approve").await.unwrap();

        let switched = host.switch_in_turn(&first.id, "feature").await.unwrap();
        assert_eq!(host.checked_out(&host.fixture.repo), "feature");
        assert_eq!(switched.seen_branch.as_deref(), Some("feature"));
        assert_eq!(switched.workspace_revision, first.workspace_revision);
        let refused = host.set_branch(&second.id, Some("develop")).await.unwrap_err();
        assert_eq!(refused.code, ErrorCode::Conflict, "the first still works there");
        let refused = host.switch_in_turn(&first.id, "missing").await.unwrap_err();
        assert!(refused.message.contains("no branch missing"), "{}", refused.message);

        host.send(&second.id, "approve").await.unwrap();
        let refused = host.switch_in_turn(&first.id, "develop").await.unwrap_err();
        assert!(refused.message.contains("another agent works there"), "{}", refused.message);
        assert_eq!(host.checked_out(&host.fixture.repo), "feature");
        let items = host.core.with_store(|s| s.items(&first.id)).unwrap();
        assert!(!items.iter().any(|item| matches!(&item.body, ItemBody::Notice { .. })));
    }

    #[tokio::test]
    async fn a_close_survives_restart_and_a_stale_clients_import() {
        use loft_protocol::ThreadActivity::{Close, Import, Open};

        let host = Host::new().await;
        let draft = host.worktree_thread("activity").await.unwrap();
        let change = |activity| Request::SetThreadActive { thread_id: draft.id.clone(), activity, stop: false };
        host.core.handle(change(Open)).await.unwrap();
        let opened = host.stored(&draft.id).await;
        assert!(opened.active_at_ms.is_some_and(|at| at > 0));
        assert_eq!(opened.updated_at_ms, draft.updated_at_ms);
        host.core.handle(change(Close)).await.unwrap();
        let host = host.restarted().await;
        host.core.handle(change(Import)).await.unwrap();
        let closed = host.stored(&draft.id).await;
        assert_eq!(closed.active_at_ms, Some(0));
        assert_eq!(closed.updated_at_ms, draft.updated_at_ms);
        host.core.handle(change(Open)).await.unwrap();
        assert!(host.stored(&draft.id).await.active_at_ms.is_some_and(|at| at > 0));
    }

    #[tokio::test]
    async fn refusing_to_delete_a_worktree_keeps_its_agent_alive() {
        let host = Host::new().await;
        let draft = host.worktree_thread("keep-agent").await.unwrap();
        host.send(&draft.id, "slow").await.unwrap();
        let result = host.core.handle(Request::DeleteThread { thread_id: draft.id.clone() }).await;
        assert_eq!(result.unwrap_err().code, ErrorCode::Conflict);
        host.idle(&draft.id).await;
        host.send(&draft.id, "again").await.unwrap();
        host.idle(&draft.id).await;
        host.assert_agent_started_in(&host.worktree_of(&draft).join("backend"));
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
            (stored.role, stored.ide_binding.clone(), stored.workspace_revision),
            (Some(ChatRole::Project), draft.ide_binding.clone(), ready.workspace_revision)
        );
        assert_eq!(host.worktree_thread("plus-1").await.unwrap().id, draft.id);

        // A background Git process can briefly hold the directory open on Windows.
        let worktree = host.worktree_of(&draft);
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
        while let Err(error) = std::fs::remove_dir_all(&worktree) {
            if !cfg!(windows) || error.raw_os_error() != Some(32) || std::time::Instant::now() >= deadline {
                panic!("could not remove worktree: {error}");
            }
            tokio::time::sleep(std::time::Duration::from_millis(50)).await;
        }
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

        let lead_threads = listed(host.core.handle(Request::ListChatThreads {
            project_id: host.project.clone(),
            owner: None,
            elsewhere: vec![mine.id.0.clone()],
        }).await);
        assert!(lead_threads.contains(&lead.id.0) && lead_threads.contains(&legacy.id.0));
        assert!(!lead_threads.contains(&mine.id.0) && !lead_threads.contains(&theirs.id.0));

        // A busy sibling in the same folder cannot crowd out this project's history.
        let newer = (0..201).map(|i| {
            let mut thread = theirs.clone();
            thread.id = ThreadId::new();
            thread.updated_at_ms = legacy.updated_at_ms + i + 1;
            thread.ide_binding.as_mut().unwrap().request_id = format!("other-{i}");
            loft_protocol::Event::ThreadCreated { thread }
        });
        host.core.commit(newer.collect()).unwrap();
        let owner = mine.ide_binding.clone().unwrap().project_path;
        let chats = listed(host.core.handle(Request::ListChatThreads {
            project_id: host.project.clone(),
            owner: Some(owner.clone()),
            elsewhere: Vec::new(),
        }).await);
        assert!(chats.contains(&mine.id.0) && chats.contains(&legacy.id.0));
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

    #[tokio::test]
    async fn a_draft_cannot_adopt_an_unrelated_checkout_at_its_reserved_path() {
        let host = Host::new().await;
        let draft = host.pinned_thread(REUSE_ORIGINAL, "plus-1").await.unwrap();
        let path = host.worktree_of(&draft);
        host.fixture
            .git(&["worktree", "add", "-b", "unrelated", path.to_str().unwrap()]);
        let answer = host.choose(&draft.id, 1, own()).await;
        assert!(answer.is_err(), "adopted {:?}", answer.unwrap().workspace);
    }

    #[tokio::test]
    async fn a_switch_refuses_all_three_ways_to_start_a_turn() {
        let host = Host::new().await;
        let draft = host.pinned_thread(REUSE_ORIGINAL, "plus-1").await.unwrap();
        let root = crate::worktrees::checkout_root(Path::new(&draft.cwd)).unwrap();
        let _busy = crate::checkout_gates::enter_switch(root).unwrap();
        assert!(host.send_at(&draft.id, 1, "composer").await.is_err());
        assert!(host.core.handle(Request::Steer {
            thread_id: draft.id.clone(),
            text: "MCP".into(),
            attachments: Vec::new(),
        }).await.is_err());
        let reply = host
            .core
            .handle(Request::Enqueue {
                thread_id: draft.id,
                text: "MCP".into(),
                attachments: Vec::new(),
            })
            .await;
        assert!(
            reply.is_err(),
            "MCP started during branch switch, harness cwd={:?}",
            host.agent.cwds.lock().unwrap()
        );
    }

    #[tokio::test]
    async fn a_delayed_branch_switch_cannot_follow_a_draft_back_to_local() {
        let host = Host::new().await;
        host.fixture.git(&["branch", "feature"]);
        let draft = host.pinned_thread(REUSE_ORIGINAL, "plus-1").await.unwrap();
        let worktree = host.choose(&draft.id, 1, own()).await.unwrap();
        let delayed = Request::SetThreadBranchAt {
            expected_revision: worktree.workspace_revision,
            thread_id: draft.id.clone(),
            branch: Some("feature".into()),
        };
        host.choose(&draft.id, worktree.workspace_revision, WorkIn::Local)
            .await
            .unwrap();
        let legacy = Request::SetThreadBranch {
            thread_id: draft.id.clone(),
            branch: Some("feature".into()),
        };
        assert!(host.core.handle(legacy).await.is_err());
        let reply = host.core.handle(delayed).await;
        assert!(reply.is_err());
        assert_eq!(
            host.checked_out(&host.fixture.repo),
            "develop",
            "switch intended for W was applied to Local, request accepted={}",
            reply.is_ok()
        );
    }
}
