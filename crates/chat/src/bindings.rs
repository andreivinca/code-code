//! What the chat's host keeps of a thread bound to an IDE workspace, in the engine's
//! words ([`ThreadBinding`]), and who its agent is (its [`ChatRole`]); making a project's
//! thread bound to the workspace its plugin offered. The host's records stay in the
//! host's protocol; the engine reads the plain values made of them here.

use std::path::{Path, PathBuf};

use agent_chat_connect::{start_bound_thread, start_lead_thread, thread_workspace};
use code_code_core::Ide;
use code_code_core::chat::ChatLink;
use code_code_core::ide::{BindingState, ThreadBinding, ThreadCheckout};
use code_code_core::plugin::remote::LocalFuture;
use code_code_core::plugin::view::{FormValues, PluginFuture};
use code_code_core::plugin::{ConfiguredThread, Provisioning, Requester, ThreadChoice, ThreadChoices, ThreadSettings};
use code_code_core::runtime::Model;
use loft_client::Client;
use loft_protocol::{BindingSettings, ChatRole, HarnessId, IdeBinding, Thread, ThreadId, ThreadWorkspace};
use serde::{Deserialize, Serialize};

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

/// What a person's new thread of a project is made with; the machine a remote project
/// is on sends it as JSON.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct PersonThread {
    /// What it is bound to, without the request id each thread gets.
    pub binding: IdeBinding,
    /// Whether it works in the original project but may move to a worktree of its own
    /// until its first message: the commit the project's branch is at is pinned when it
    /// is made.
    pub pinned: bool,
}

/// What a person's new thread of the project at `ix` of `ide` is made with, once the
/// future is ready: the workspace its plugin proposes to a person, set up with no
/// settings; for a remote project, as the machine it is on proposes it. Fails, saying
/// why, when that workspace cannot be had now; it never falls back to another one.
pub fn person_thread(ide: &Model<Ide>, ix: usize) -> anyhow::Result<LocalFuture<anyhow::Result<PersonThread>>> {
    let remote = ide.read().projects().get(ix).and_then(|project| project.remote().cloned());
    if let Some(remote) = remote {
        let asking = remote.new_thread();
        return Ok(Box::pin(async move { Ok(serde_json::from_value(asking.await?)?) }));
    }
    let (owner, listing) = owner_and_choices(&ide.read(), ix)?;
    let ide = ide.clone();
    Ok(Box::pin(async move {
        let choices = listing.await?;
        let choice = choices.choose(Requester::Person, None)?.clone();
        let configuring = ide.read().plugins().configure_thread(&owner.path, &owner.kind, &choices, &choice.id, &FormValues::new());
        let binding = ide_binding(&owner, &choice, configuring.await?, String::new());
        let worktree_possible = choices.choices.iter().any(|offered| offered.provisioning == Provisioning::MappedCheckout && offered.unavailable.is_none());
        Ok(PersonThread { binding, pinned: choice.provisioning == Provisioning::ReuseOriginal && worktree_possible })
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

/// A new thread of a machine's Lead with `agent`, its agents working in `dir`.
pub async fn create_lead(link: ChatLink, dir: String, agent: String) -> anyhow::Result<ThreadRecord> {
    runtime::run(async move {
        let client = connect(link).await?;
        let made = start_lead_thread(&client, dir, HarnessId(agent)).await?;
        Ok(record_of(&made))
    })
    .await
}

/// A new thread of `owner`'s chat with `agent`, working where `choice` (one of the
/// choices its plugin offers) says, with the settings the plugin kept of it. A worktree
/// starts from the commit the project's checkout is at now. `request` names the gesture
/// that makes it: sent again with it, the host answers the thread it made.
pub async fn create(link: ChatLink, owner: Owner, agent: String, choice: ThreadChoice, configured: ConfiguredThread, request: String) -> anyhow::Result<ThreadRecord> {
    runtime::run(async move {
        let client = connect(link).await?;
        let made = make(&client, &owner, HarnessId(agent), &choice, configured, request).await?;
        Ok(record_of(&made))
    })
    .await
}

/// A new thread of `owner`'s chat with `agent`, made by `client` as [`create`] says.
pub(crate) async fn make(client: &Client, owner: &Owner, agent: HarnessId, choice: &ThreadChoice, configured: ConfiguredThread, request: String) -> anyhow::Result<Thread> {
    let dir = owner.dir.to_string_lossy().into_owned();
    start_bound_thread(client, dir, agent, ide_binding(owner, choice, configured, request)).await
}

/// What the host is told of a new thread of `owner` made with `choice`, made by the
/// gesture `request` names.
fn ide_binding(owner: &Owner, choice: &ThreadChoice, configured: ConfiguredThread, request: String) -> IdeBinding {
    IdeBinding {
        project_path: owner.path.to_string_lossy().into_owned(),
        project_kind: owner.kind.clone(),
        choice: choice.id.clone(),
        provisioning: provisioning_name(choice.provisioning),
        settings: configured.settings.map(|settings| BindingSettings { version: settings.version, value: settings.value }),
        label: configured.label,
        files: owner.files,
        request_id: request,
    }
}

/// What the host keeps of `thread`, in the engine's words.
pub fn record_of(thread: &Thread) -> ThreadRecord {
    ThreadRecord { thread: thread.id.to_string(), role: thread.role, cwd: PathBuf::from(&thread.cwd), binding: binding_of(thread) }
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
    use code_code_core::ide::BindingState;
    use code_code_core::plugin::Provisioning;
    use loft_protocol::{
        CheckoutOrigin, HarnessId, IdeBinding, MAPPED_CHECKOUT, NEW_INSTANCE, ProjectId, REUSE_ORIGINAL, Thread, ThreadId, ThreadStatus, ThreadWorkspace, WorktreeBase,
    };

    use super::{binding_of, provisioning_name};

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
        });
        thread.checkout_origin = Some(CheckoutOrigin {
            base_branch: "develop".into(),
            repo_root: "/src/shop".into(),
            common_dir: "/src/shop/.git".into(),
            relative_path: "backend".into(),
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
}
