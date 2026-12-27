//! What the chat's host keeps of a thread bound to an IDE workspace, in the engine's
//! words ([`ThreadBinding`]), and who its agent is (its [`ChatRole`]); making a project's
//! thread bound to the workspace its plugin offered. The host's records stay in the
//! host's protocol; the engine reads the plain values made of them here.

use std::future::Future;
use std::path::{Path, PathBuf};
use std::rc::Rc;

use agent_chat_connect::{start_bound_thread, thread_workspace};
use code_code_core::Ide;
use code_code_core::chat::ChatLink;
use code_code_core::ide::{BindingState, ThreadBinding, ThreadCheckout};
use code_code_core::plugin::remote::RemoteWorkspace;
use code_code_core::plugin::view::{FormValues, PluginFuture};
use code_code_core::plugin::{PreparedThread, Provisioning, Requester, ThreadChoices, ThreadSettings};
use code_code_core::runtime::{LocalFuture, Model};
use loft_client::Client;
use loft_protocol::{BindingSettings, ChatRole, ForkKind, HarnessId, IdeBinding, Thread, ThreadId, ThreadWorkspace};

use crate::runtime;
use crate::threads::connect;

/// What the host keeps of a thread that tells code-code where its agent works.
#[derive(Clone, Debug, PartialEq)]
pub struct ThreadRecord {
    pub thread: String,
    /// Who made the thread: a machine's Lead, or a project's chat; `None` for a thread
    /// made before the host recorded it.
    pub role: Option<ChatRole>,
    /// The folder its agent works in.
    pub cwd: PathBuf,
    /// The IDE workspace it is bound to; `None` for a thread bound to none, which works
    /// in its folder as every thread did before.
    pub binding: Option<ThreadBinding>,
    /// The thread whose agent started it, if one of its host's did.
    pub spawned_by: Option<String>,
}

/// The project a new thread is made for, as the engine lists it.
pub struct Owner {
    /// What was opened: a project file or a folder.
    pub path: PathBuf,
    /// The folder holding it, where the project's chat is.
    pub dir: PathBuf,
    /// The kind of project: its plugin's, or `folder`.
    pub kind: String,
    /// Whether the project is its folder's files.
    pub files: bool,
}

/// The project at `ix` of `ide` as a new thread is made for it, and the workspaces its
/// plugin offers its threads, as they are when the future is ready.
pub fn owner_and_choices(ide: &Ide, ix: usize) -> anyhow::Result<(Owner, PluginFuture<ThreadChoices>)> {
    let project = ide.projects().get(ix).ok_or_else(|| anyhow::anyhow!("No project {ix}"))?;
    let owner = Owner { path: project.path().to_path_buf(), dir: project.dir().to_path_buf(), kind: project.kind().to_string(), files: ide.plugins().works_in_files(project.kind()) };
    let listing = ide.plugins().thread_choices(&owner.path, &owner.kind);
    Ok((owner, listing))
}

/// The workspace a new thread of `requester` of the project at `ix` of `ide`, open
/// here, works in, once the future is ready: the choice `explicit` names, else the
/// requester's default, as its plugin offers it then, checked and set up with `values`
/// of its form. Fails, saying why, when that choice cannot be had now; it never falls
/// back to another one.
pub fn prepare(ide: &Model<Ide>, ix: usize, requester: Requester, explicit: Option<String>, values: FormValues) -> anyhow::Result<LocalFuture<anyhow::Result<PreparedThread>>> {
    let (owner, listing) = owner_and_choices(&ide.read(), ix)?;
    let ide = ide.clone();
    Ok(Box::pin(async move {
        let choices = listing.await?;
        let choice = choices.choose(requester, explicit.as_deref())?.clone();
        let configuring = ide.read().plugins().configure_thread(&owner.path, &owner.kind, &choices, &choice.id, &values);
        let configured = configuring.await?;
        let pinned = requester == Requester::Person && choices.pins(&choice.id);
        Ok(PreparedThread { project: owner.path, kind: owner.kind, files: owner.files, choice: choice.id, provisioning: choice.provisioning, configured, pinned })
    }))
}

/// The workspaces a new thread of the project at `ix` of `ide` can work in, once the
/// future is ready: as its plugin offers them here, or on the machine a remote project
/// is on.
pub fn thread_choices(ide: &Model<Ide>, ix: usize) -> anyhow::Result<LocalFuture<anyhow::Result<ThreadChoices>>> {
    if let Some(remote) = remote_of(ide, ix) {
        return Ok(remote.thread_choices());
    }
    let (_, listing) = owner_and_choices(&ide.read(), ix)?;
    Ok(listing)
}

/// The workspace of a person's new thread of the project at `ix` of `ide`, of the
/// choice `choice`, set up with `values` of its form, once the future is ready; on the
/// machine a remote project is on.
pub fn configure_thread(ide: &Model<Ide>, ix: usize, choice: String, values: FormValues) -> anyhow::Result<LocalFuture<anyhow::Result<PreparedThread>>> {
    match remote_of(ide, ix) {
        Some(remote) => Ok(remote.configure_thread(choice, values)),
        None => prepare(ide, ix, Requester::Person, Some(choice), values),
    }
}

/// The remote project at `ix` of `ide`, if it is one.
fn remote_of(ide: &Model<Ide>, ix: usize) -> Option<Rc<dyn RemoteWorkspace>> {
    ide.read().projects().get(ix).and_then(|project| project.remote().cloned())
}

/// What a person's new thread of a project is made with: the binding the chat's host
/// is told of.
#[derive(Clone, Debug, PartialEq)]
pub struct PersonThread {
    /// What it is bound to, without the request id each thread gets.
    pub binding: IdeBinding,
    /// Whether it works in the original project but may move to a worktree of its own
    /// until its first message: the commit the project's branch is at is pinned when it
    /// is made.
    pub pinned: bool,
}

impl PersonThread {
    /// A person's new thread working where `prepared` says.
    pub fn of(prepared: &PreparedThread) -> Self {
        Self { binding: ide_binding(prepared, String::new()), pinned: prepared.pinned }
    }
}

/// How a person's new thread of a project is made.
#[derive(Clone, Debug, PartialEq)]
pub enum Proposal {
    /// At once, as this says.
    Made(PersonThread),
    /// As the person chooses among these, each time ([`ThreadChoices::chooser`]).
    Asks(ThreadChoices),
}

/// How a person's new thread of a project is made, its `choices` known: at once, in the
/// default choice `configure` sets up, when [`ThreadChoices::starts_at_once`]; else as
/// the person chooses.
pub async fn proposal<C>(choices: ThreadChoices, configure: impl FnOnce(String) -> C) -> anyhow::Result<Proposal>
where
    C: Future<Output = anyhow::Result<PreparedThread>>,
{
    if !choices.starts_at_once() {
        return Ok(Proposal::Asks(choices));
    }
    let prepared = configure(choices.default.clone()).await?;
    Ok(Proposal::Made(PersonThread::of(&prepared)))
}

/// How a person's new thread of the project at `ix` of `ide` is made, once the future
/// is ready, as [`proposal`] says; for a remote project, as the machine it is on says.
/// Fails, saying why, when the default workspace cannot be had now; it never falls back
/// to another one.
pub fn person_thread(ide: &Model<Ide>, ix: usize) -> anyhow::Result<LocalFuture<anyhow::Result<Proposal>>> {
    let generation = ide.read().projects().get(ix).ok_or_else(|| anyhow::anyhow!("No project {ix}"))?.generation();
    let listing = thread_choices(ide, ix)?;
    let ide = ide.clone();
    Ok(Box::pin(async move {
        let choices = listing.await?;
        let ix = ide.read().project_by_generation(generation)?;
        let configure = |choice| async {
            configure_thread(&ide, ix, choice, FormValues::new())?.await
        };
        let proposed = proposal(choices, configure).await?;
        ide.read().project_by_generation(generation)?;
        Ok(proposed)
    }))
}

/// What the host keeps of the thread `thread`, its agent left as it is.
pub async fn record(link: ChatLink, thread: String) -> anyhow::Result<ThreadRecord> {
    runtime::run(async move {
        let client = connect(link).await?;
        let kept = thread_workspace(&client, ThreadId(thread)).await?;
        Ok(record_of(&kept))
    })
    .await
}

/// Make the bound thread for this request on the caller's existing connection.
pub(crate) async fn make(client: &Client, dir: String, agent: HarnessId, prepared: &PreparedThread, request: String) -> anyhow::Result<Thread> {
    start_bound_thread(client, dir, agent, ide_binding(prepared, request)).await
}

/// What the host is told of a new thread working where `prepared` says, made by the
/// gesture `request` names.
fn ide_binding(prepared: &PreparedThread, request: String) -> IdeBinding {
    IdeBinding {
        project_path: prepared.project.to_string_lossy().into_owned(),
        project_kind: prepared.kind.clone(),
        choice: prepared.choice.clone(),
        provisioning: provisioning_name(prepared.provisioning),
        settings: prepared.configured.settings.as_ref().map(|settings| BindingSettings { version: settings.version, value: settings.value.clone() }),
        label: prepared.configured.label.clone(),
        files: prepared.files,
        request_id: request,
        made_as: None,
    }
}

/// What the host keeps of `thread`, in the engine's words.
pub fn record_of(thread: &Thread) -> ThreadRecord {
    ThreadRecord { thread: thread.id.to_string(), role: thread.role, cwd: PathBuf::from(&thread.cwd), binding: binding_of(thread), spawned_by: spawned_by(thread) }
}

/// The thread whose agent started `thread`, if one did.
fn spawned_by(thread: &Thread) -> Option<String> {
    thread.parent.as_ref().filter(|parent| parent.kind == ForkKind::Spawned).map(|parent| parent.thread_id.to_string())
}

/// The binding of `thread`, when it has one: where it works, and whether that can be
/// opened. One the engine cannot read is unavailable, never taken for another.
pub fn binding_of(thread: &Thread) -> Option<ThreadBinding> {
    let bound = thread.ide_binding.as_ref()?;
    let provisioning = provisioning_of(&bound.provisioning);
    let origin = thread.checkout_origin.as_ref();
    let worktree = match &thread.workspace {
        ThreadWorkspace::Worktree { path, .. } => Some(PathBuf::from(path)),
        _ => None,
    };
    let checkout = origin.map(|origin| ThreadCheckout {
        name: worktree.as_deref().and_then(Path::file_name).map_or_else(|| origin.worktree_name.clone(), |name| name.to_string_lossy().into_owned()),
        worktree: worktree.clone().unwrap_or_default(),
        branch: thread.workspace.branch().map_or_else(|| origin.branch(), str::to_string),
        base_branch: origin.base_branch.clone(),
        base_oid: origin.base_oid.clone(),
    });
    let state = match (&provisioning, &thread.workspace) {
        (None, _) => BindingState::Unavailable(format!("code-code cannot open a workspace made as {}", bound.provisioning)),
        (_, ThreadWorkspace::NewWorktree { .. }) => BindingState::Draft,
        (Some(Provisioning::MappedCheckout), ThreadWorkspace::Worktree { .. }) => BindingState::Ready,
        (Some(Provisioning::MappedCheckout), _) => BindingState::Unavailable("its worktree is not where it works".to_string()),
        (_, ThreadWorkspace::Released { .. }) => BindingState::Unavailable("its worktree was removed".to_string()),
        _ => BindingState::Ready,
    };
    Some(ThreadBinding {
        thread: thread.id.to_string(),
        project: PathBuf::from(&bound.project_path),
        kind: bound.project_kind.clone(),
        choice: bound.choice.clone(),
        provisioning: provisioning.unwrap_or(Provisioning::ReuseOriginal),
        settings: bound.settings.as_ref().map(|settings| ThreadSettings { version: settings.version, value: settings.value.clone() }),
        label: bound.label.clone(),
        cwd: PathBuf::from(&thread.cwd),
        checkout: checkout.filter(|_| worktree.is_some() || matches!(thread.workspace, ThreadWorkspace::NewWorktree { .. })),
        state,
        revision: thread.workspace_revision,
    })
}

/// The provisioning the host spells `name`; `None` for one this code-code does not know.
fn provisioning_of(name: &str) -> Option<Provisioning> {
    serde_json::from_value(serde_json::Value::String(name.to_string())).ok()
}

/// How the host spells `provisioning`.
fn provisioning_name(provisioning: Provisioning) -> String {
    serde_json::to_value(provisioning).ok().and_then(|value| value.as_str().map(str::to_string)).unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use code_code_core::Ide;
    use code_code_core::ide::BindingState;
    use code_code_core::plugin::fixture::{self, NotebookPlugin};
    use code_code_core::plugin::view::FormValues;
    use code_code_core::plugin::{Plugins, Provisioning};
    use code_code_core::runtime;
    use code_code_core::testing::{Scratch, git};
    use loft_protocol::{
        CheckoutOrigin, HarnessId, IdeBinding, MAPPED_CHECKOUT, NEW_INSTANCE, ProjectId, REUSE_ORIGINAL, Thread, ThreadId, ThreadStatus, ThreadWorkspace, WorktreeBase,
    };

    use super::{PersonThread, Proposal, binding_of, configure_thread, person_thread, provisioning_name};

    fn thread(provisioning: &str, workspace: ThreadWorkspace) -> Thread {
        let mut thread: Thread = serde_json::from_value(serde_json::json!({
            "id": ThreadId::new(), "project_id": ProjectId::new(), "title": "t", "harness": HarnessId(HarnessId::FAKE.into()),
            "cwd": "/w/cedar/backend", "status": ThreadStatus::Idle, "created_at_ms": 0, "updated_at_ms": 0,
        }))
        .unwrap();
        thread.workspace = workspace;
        thread.ide_binding = Some(IdeBinding {
            project_path: "/src/shop/backend/Shop.slnx".into(),
            project_kind: "dotnet".into(),
            choice: "worktree".into(),
            provisioning: provisioning.into(),
            settings: None,
            label: None,
            files: true,
            request_id: "r".into(),
            made_as: None,
        });
        thread.checkout_origin = Some(CheckoutOrigin {
            base_branch: "develop".into(),
            repo_root: "/src/shop".into(),
            common_dir: "/src/shop/.git".into(),
            relative_path: "backend".into(),
            project_file: Some("Shop.slnx".into()),
            base_oid: "a81bc42".into(),
            worktree_name: "cedar".into(),
            worktree_branch: None,
        });
        thread
    }

    #[test]
    fn the_engine_reads_where_a_thread_works_and_whether_it_can_open() {
        let draft = thread(MAPPED_CHECKOUT, ThreadWorkspace::NewWorktree { base: Some(WorktreeBase { branch: "develop".into(), remote: None }) });
        let binding = binding_of(&draft).unwrap();
        assert_eq!((binding.provisioning, binding.state), (Provisioning::MappedCheckout, BindingState::Draft));
        assert_eq!(binding.checkout.unwrap().base_oid, "a81bc42");

        let ready = thread(MAPPED_CHECKOUT, ThreadWorkspace::Worktree { path: "/w/cedar".into(), branch: "code-code/cedar".into(), base: "develop".into() });
        let checkout = binding_of(&ready).unwrap().checkout.unwrap();
        assert_eq!((checkout.worktree.to_str(), checkout.branch.as_str()), (Some("/w/cedar"), "code-code/cedar"));
        let made_before = thread(MAPPED_CHECKOUT, ThreadWorkspace::Worktree { path: "/src/shop-feature".into(), branch: "feature".into(), base: "develop".into() });
        let checkout = binding_of(&made_before).unwrap().checkout.unwrap();
        assert_eq!((checkout.name.as_str(), checkout.branch.as_str()), ("shop-feature", "feature"));

        let local = thread(REUSE_ORIGINAL, ThreadWorkspace::Local);
        let binding = binding_of(&local).unwrap();
        assert_eq!((binding.provisioning, binding.state, binding.checkout), (Provisioning::ReuseOriginal, BindingState::Ready, None));
        assert_eq!(binding_of(&thread(NEW_INSTANCE, ThreadWorkspace::Local)).unwrap().provisioning, Provisioning::NewInstance);
        assert!(matches!(binding_of(&thread(MAPPED_CHECKOUT, ThreadWorkspace::Local)).unwrap().state, BindingState::Unavailable(_)));
        assert!(matches!(binding_of(&thread("teleport", ThreadWorkspace::Local)).unwrap().state, BindingState::Unavailable(_)));

        let mut unbound = local;
        unbound.ide_binding = None;
        assert_eq!(binding_of(&unbound), None);
        assert_eq!(provisioning_name(Provisioning::MappedCheckout), MAPPED_CHECKOUT);
    }

    #[test]
    fn a_pending_proposal_follows_a_reordered_project_but_not_a_reopened_one() {
        let first = Scratch::new("proposal-first");
        let second = Scratch::new("proposal-second");
        let ide = Ide::in_memory(Plugins::new(Vec::new(), Vec::new()));
        let ix = ide.update(|ide| ide.open_project(first.0.clone())).unwrap().index;
        let other = ide.update(|ide| ide.open_project(second.0.clone())).unwrap().index;
        let owner = ide.read().projects()[ix].reference();
        let pending = person_thread(&ide, ix).unwrap();
        ide.update(|ide| ide.move_project(ix, other));
        let Proposal::Made(made) = runtime::block_on(pending).unwrap() else {
            panic!("a folder should use the default workspace");
        };
        assert_eq!(made.binding.project_path, owner.path.to_string_lossy());

        let ix = ide.read().index_of(&owner).unwrap();
        let pending = person_thread(&ide, ix).unwrap();
        ide.update(|ide| ide.close_local_project(ix, true)).unwrap();
        ide.update(|ide| ide.open_project(first.0.clone())).unwrap();
        assert!(runtime::block_on(pending).is_err());
    }

    #[test]
    fn a_persons_new_thread_of_a_git_project_works_in_it_pinned_and_unpinned_without_a_branch() {
        let scratch = Scratch::new("person");
        git(&scratch.0, &["init", "-q", "-b", "develop"]);
        git(&scratch.0, &["commit", "-q", "--allow-empty", "-m", "first"]);
        let ide = Ide::in_memory(Plugins::new(Vec::new(), Vec::new()));
        let ix = ide.update(|ide| ide.open_project(scratch.0.clone())).unwrap().index;
        let proposed = || match runtime::block_on(person_thread(&ide, ix).unwrap()).unwrap() {
            Proposal::Made(made) => made,
            Proposal::Asks(choices) => panic!("a Git project's + asked among {choices:?}"),
        };

        let made = proposed();
        assert_eq!((made.binding.choice.as_str(), made.binding.provisioning.as_str(), made.pinned), ("local", loft_protocol::REUSE_ORIGINAL, true));
        assert!(made.binding.request_id.is_empty());

        git(&scratch.0, &["checkout", "-q", "--detach"]);
        let made = proposed();
        assert_eq!((made.binding.choice.as_str(), made.pinned), ("local", false));
    }

    /// A person's + of a project whose plugin offers workspaces of its own asks which;
    /// the one chosen is checked and set up as its plugin says, its required settings
    /// first, never another one in its place.
    #[test]
    fn a_persons_new_thread_of_a_plugins_project_is_chosen_and_set_up_as_asked() {
        let scratch = Scratch::new("person-notebook");
        std::fs::write(scratch.0.join(fixture::MARKER), "").unwrap();
        let ide = Ide::in_memory(Plugins::new(vec![Box::new(NotebookPlugin)], Vec::new()));
        let ix = ide.update(|ide| ide.open_project(scratch.0.clone())).unwrap().index;

        let Proposal::Asks(choices) = runtime::block_on(person_thread(&ide, ix).unwrap()).unwrap() else {
            panic!("a plugin with settings started a thread without asking");
        };
        assert_eq!(choices.chooser().unwrap().fields[0].value, fixture::SCRATCH);
        let configure = |choice: &str, values: FormValues| runtime::block_on(configure_thread(&ide, ix, choice.into(), values).unwrap());
        let missing = configure(fixture::SANDBOX, FormValues::new()).unwrap_err();
        assert!(format!("{missing:#}").contains("Label is required"), "{missing:#}");
        assert!(configure("worktree", FormValues::new()).is_err());
        let values = FormValues::from([(fixture::LABEL_FIELD.to_string(), "mine".to_string()), (fixture::KEY_FIELD.to_string(), "s3cret".to_string())]);
        let prepared = configure(fixture::SANDBOX, values).unwrap();
        assert_eq!((prepared.choice.as_str(), prepared.provisioning, prepared.pinned), (fixture::SANDBOX, Provisioning::NewInstance, false));
        let made = PersonThread::of(&prepared);
        for snapshot in [serde_json::to_string(&prepared).unwrap(), serde_json::to_string(&made.binding).unwrap()] {
            assert!(!snapshot.contains("s3cret"), "a password went into {snapshot}");
        }
        assert_eq!((made.binding.label.as_deref(), made.binding.settings.map(|settings| settings.value)), (Some("mine"), Some("mine".to_string())));
    }
}
