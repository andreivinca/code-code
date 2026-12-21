//! The project an agent works for, as its stdio bridge says: an agent of a project's chat
//! works in the project's folder, or in another folder the chat started its thread in, and
//! the bridge says both the folder and the thread. Its calls act on that project unless
//! they name another, the handshake tells it about the project, and `tools/list` holds only
//! the tools the project takes. The Lead works in no project, so none of this changes
//! anything for it.
//!
//! A thread its chat bound to a workspace of the project's (a worktree of its own, a model
//! of its own) says so to the chat's host, which is asked at every call: its calls
//! act on that workspace, whichever one the user is looking at. The host also says who
//! made the thread, a machine's Lead or a project's chat, which decides what the handshake
//! tells its agent; a caller of no thread gets the facts only.

use std::path::PathBuf;

use anyhow::Context as _;
use code_code_chat::bindings::{self, ThreadRecord};
use code_code_core::Ide;
use code_code_core::chat::open_here;
use code_code_core::ide::ThreadBinding;
use code_code_core::plugin::Provisioning;
use code_code_core::plugin::remote::LocalFuture;
use code_code_core::runtime::Model;
use code_code_core::workspace::{Workspace, WorkspaceState};
use loft_protocol::ChatRole;
use serde_json::Value;

use crate::tools::Feature;

/// The key of a request's `_meta` that says the folder its caller works in, which the
/// stdio bridge adds.
pub(crate) const CALLER_FOLDER: &str = "code-code/folder";

/// The key of a request's `_meta` that says the chat thread its caller is the agent of,
/// which the stdio bridge adds when it was started for one.
pub(crate) const CALLER_THREAD: &str = "code-code/thread";

/// Where the caller of a request works, as its client says in the request's `_meta`.
#[derive(Debug, Clone, Default, PartialEq)]
pub(crate) struct Origin {
    /// The chat thread the caller is the agent of.
    pub thread: Option<String>,
    /// The folder it works in.
    pub folder: Option<PathBuf>,
}

impl Origin {
    /// Where the caller of a request with `params` works.
    pub(crate) fn of(params: &Value) -> Origin {
        let said = |key: &str| params.get("_meta").and_then(|meta| meta.get(key)).and_then(Value::as_str);
        Origin { thread: said(CALLER_THREAD).map(str::to_string), folder: said(CALLER_FOLDER).map(PathBuf::from) }
    }

    /// Whether its client said nothing of where it works.
    pub(crate) fn is_unknown(&self) -> bool {
        self.thread.is_none() && self.folder.is_none()
    }

    /// The project of this machine the caller works for: for the agent of a thread bound
    /// to a workspace, the project it was made for; none for a Lead's; for the agent of a
    /// thread a chat started in another folder than its own, that chat's project; else the
    /// one whose folder holds the folder it works in. `record` is what the chat's host
    /// keeps of the caller's thread.
    pub(crate) fn project(&self, ide: &Ide, record: Option<&ThreadRecord>) -> Option<usize> {
        if let Some(binding) = record.and_then(|record| record.binding.as_ref()) {
            return ide.project_at(None, &binding.project);
        }
        if record.is_some_and(|record| record.role == Some(ChatRole::Lead)) {
            return None;
        }
        if let Some(chat) = self.thread.as_deref().and_then(|thread| ide.chat_of_thread_elsewhere(None, thread)) {
            return ide.project_holding(None, &chat);
        }
        ide.project_holding(None, self.folder.as_deref()?)
    }
}

/// Where what the chat's host keeps of callers' threads comes from. It is asked afresh for
/// every call: where a thread works changes while its agent works.
pub(crate) struct Threads(Box<dyn Fn(String) -> LocalFuture<anyhow::Result<ThreadRecord>>>);

impl Threads {
    /// This machine's chat host.
    pub(crate) fn of_host() -> Threads {
        Threads(Box::new(|thread| Box::pin(async move { bindings::record(open_here()?, thread).await })))
    }

    /// The records `kept`, for tests: a thread not among them is unknown to the host.
    #[cfg(test)]
    pub(crate) fn kept(kept: Vec<ThreadRecord>) -> Threads {
        Threads(Box::new(move |thread| {
            let record = kept.iter().find(|record| record.thread == thread).cloned();
            Box::pin(async move { record.ok_or_else(|| anyhow::anyhow!("No thread {thread}")) })
        }))
    }

    /// What the host keeps of the thread of the caller from `origin`; `None` for a caller
    /// of no thread. Fails when the host cannot say: the call must not act on another
    /// workspace than its thread's.
    pub(crate) async fn of(&self, origin: &Origin) -> anyhow::Result<Option<ThreadRecord>> {
        let Some(thread) = origin.thread.clone() else {
            return Ok(None);
        };
        let record = (self.0)(thread.clone()).await.with_context(|| format!("The chat's host could not say where thread {thread} works"))?;
        Ok(Some(record))
    }
}

/// Who calls, to code-code: what decides what the handshake tells it beside the facts.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Role {
    /// A client that is no agent of a thread whose host says who made it: another
    /// program, or an agent of a thread made before hosts said so.
    External,
    /// The agent of a project's thread, which carries out the task it was given.
    Project,
    /// The agent of a machine's Lead, which coordinates the work on its machine.
    Lead,
}

impl Role {
    /// Who made the thread `record` is of, as its host says; [`Role::External`] for a
    /// caller of no thread, or of one whose host does not say.
    pub(crate) fn of(record: Option<&ThreadRecord>) -> Role {
        match record.and_then(|record| record.role) {
            Some(ChatRole::Lead) => Role::Lead,
            Some(ChatRole::Project) => Role::Project,
            None => Role::External,
        }
    }
}

/// Who calls, and the project of this machine it works in, if any.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Calling {
    pub role: Role,
    pub caller: Option<Caller>,
}

impl Calling {
    /// A caller that says nothing of itself: another program, or another machine's code-code.
    pub(crate) fn external() -> Calling {
        Calling { role: Role::External, caller: None }
    }

    /// Who the caller from `origin` is and its project, as the chat's host says of its
    /// thread. Never cache a generic tool list for a thread while its host reconnects.
    pub(crate) async fn of(ide: &Model<Ide>, threads: &Threads, origin: &Origin) -> anyhow::Result<Calling> {
        let record = threads.of(origin).await?;
        let calling = ide.update(|ide| Calling::from_record(ide, origin, record.as_ref()));
        if calling.caller.is_none() && let Some(binding) = record.and_then(|r| r.binding) {
            anyhow::bail!("Cannot open the workspace of thread {} in {}", binding.thread, binding.project.display());
        }
        Ok(calling)
    }

    /// Who the caller from `origin` is and its project, `record` being what the chat's
    /// host keeps of its thread.
    pub(crate) fn from_record(ide: &mut Ide, origin: &Origin, record: Option<&ThreadRecord>) -> Calling {
        Calling { role: Role::of(record), caller: Caller::of(ide, origin, record) }
    }
}

/// What the project of `workspace` has that tools need.
pub(crate) fn features_of(workspace: &Workspace) -> Vec<Feature> {
    let has = |feature: &Feature| match feature {
        Feature::Files => workspace.plugin_tree().is_none(),
        Feature::Runs => workspace.run_menu().is_some(),
        Feature::Tree => workspace.plugin_tree().is_some(),
        Feature::Queries => workspace.text_runner().is_some(),
        Feature::Views => workspace.plugin_tree().is_some() || workspace.text_runner().is_some(),
        Feature::Terminals => workspace.has_terminals(),
    };
    Feature::ALL.into_iter().filter(has).collect()
}

/// The project of this machine an agent works in.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Caller {
    pub name: String,
    pub path: PathBuf,
    pub kind: String,
    /// What the project is called ("Solution", "SQL Server").
    pub noun: String,
    /// What its plugin tells the agent of it.
    pub brief: Option<String>,
    /// What it has that tools need.
    pub features: Vec<Feature>,
    /// The workspace of the project its thread works in, when its chat bound it to one.
    pub thread: Option<ThreadBinding>,
}

impl Caller {
    /// The project of this machine a caller from `origin` works for ([`Origin::project`]),
    /// in the workspace its thread works in, loaded if needed; `None` when there is none
    /// (the Lead). `record` is what the chat's host keeps of the caller's thread.
    pub(crate) fn of(ide: &mut Ide, origin: &Origin, record: Option<&ThreadRecord>) -> Option<Caller> {
        let ix = origin.project(ide, record)?;
        let thread = record.and_then(|record| record.binding.clone());
        let workspace = match &thread {
            Some(binding) => ide.thread_workspace(ix, binding).ok()?,
            None => ide.loaded_workspace(ix).ok()?,
        };
        let workspace = workspace.read();
        let project = workspace.project()?;
        Some(Caller {
            name: project.name().to_string(),
            path: project.path().to_path_buf(),
            kind: project.kind().to_string(),
            noun: project.model().noun().to_string(),
            brief: project.model().agent_brief(),
            features: features_of(&workspace),
            thread,
        })
    }

    pub(crate) fn has(&self, feature: Feature) -> bool {
        self.features.contains(&feature)
    }

    /// What the handshake tells the agent of its project.
    pub(crate) fn instructions(&self) -> String {
        let about = format!(
            "You work in the project {}, a {} (`{}`) at {}. Tools act on it when given no `project`, `path` or `machine`, \
             and the tools listed are the ones it takes.",
            self.name,
            self.noun,
            self.kind,
            self.path.display()
        );
        let about = match &self.thread {
            Some(binding) => format!("{about} {}", workspace_facts(binding)),
            None => about,
        };
        match &self.brief {
            Some(brief) => format!("{about} {brief}"),
            None => about,
        }
    }
}

/// What the agent of the thread of `binding` is told of the workspace it works in.
fn workspace_facts(binding: &ThreadBinding) -> String {
    let thread = &binding.thread;
    match (binding.provisioning, &binding.checkout) {
        (Provisioning::MappedCheckout, Some(checkout)) => format!(
            "Your thread {thread} works in a Git worktree of its own at {}, on its branch {}, made from {} at commit {}: \
             the user's original checkout and other threads' worktrees are not yours to change.",
            binding.cwd.display(),
            checkout.branch,
            checkout.base_branch,
            checkout.base_oid
        ),
        (Provisioning::NewInstance, _) => format!(
            "Your thread {thread} has its own {} (\"{}\"), apart from the original project's and other threads'.",
            binding.label.as_deref().unwrap_or("workspace"),
            binding.choice
        ),
        _ => format!("Your thread {thread} works in the original project, in {}, whose files the user and its other threads share.", binding.cwd.display()),
    }
}

#[cfg(test)]
mod tests {
    use code_code_core::Ide;
    use code_code_core::plugin::Plugins;

    use super::{Caller, Origin};
    use crate::tools::Feature;

    /// A caller working in `folder`, for no thread.
    fn in_folder(folder: &std::path::Path) -> Origin {
        Origin { thread: None, folder: Some(folder.to_path_buf()) }
    }

    #[test]
    fn a_folder_in_a_project_names_it_and_what_it_has() {
        let root = std::env::temp_dir().join(format!("code-code-caller-of-{}", std::process::id()));
        let project = root.join("app");
        std::fs::create_dir_all(project.join("src")).unwrap();
        let ide = Ide::in_memory(Plugins::new(Vec::new(), Vec::new()));
        let path = ide.update(|ide| ide.open_project(project)).map(|opened| ide.read().projects()[opened.index].path().to_path_buf()).unwrap();
        let caller = ide.update(|ide| Caller::of(ide, &in_folder(&path.join("src")), None)).unwrap();
        assert_eq!((caller.name.as_str(), caller.kind.as_str(), caller.path.as_path()), ("app", "folder", path.as_path()));
        assert!(caller.has(Feature::Files) && caller.has(Feature::Terminals) && !caller.has(Feature::Tree) && !caller.has(Feature::Queries));
        assert!(caller.instructions().starts_with("You work in the project app"));
        assert_eq!(ide.update(|ide| Caller::of(ide, &in_folder(&root), None)), None);
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn a_thread_a_chat_started_elsewhere_works_for_the_chats_project() {
        let root = std::env::temp_dir().join(format!("code-code-caller-elsewhere-{}", std::process::id()));
        let (app, other) = (root.join("app"), root.join("other"));
        std::fs::create_dir_all(&app).unwrap();
        std::fs::create_dir_all(&other).unwrap();
        let ide = Ide::in_memory(Plugins::new(Vec::new(), Vec::new()));
        let app = ide.update(|ide| ide.open_project(app)).map(|opened| ide.read().projects()[opened.index].dir().to_path_buf()).unwrap();
        let other = ide.update(|ide| ide.open_project(other)).map(|opened| ide.read().projects()[opened.index].dir().to_path_buf()).unwrap();
        ide.update(|ide| ide.add_chat_thread_elsewhere(None, &app.to_string_lossy(), "t1".into()));
        ide.update(|ide| ide.add_chat_thread_elsewhere(None, &root.join("home").to_string_lossy(), "lead".into()));
        let project_of = |thread: &str| ide.update(|ide| Caller::of(ide, &Origin { thread: Some(thread.into()), folder: Some(other.clone()) }, None)).map(|caller| caller.name);
        assert_eq!(project_of("t1").as_deref(), Some("app"));
        assert_eq!(project_of("lead"), None);
        assert_eq!(project_of("not-elsewhere").as_deref(), Some("other"));
        let _ = std::fs::remove_dir_all(&root);
    }
}
