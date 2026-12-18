//! The workspaces chat threads work in. A thread of a project's chat is bound to one of
//! the project's workspaces, as its plugin offered when the thread was made: the original
//! project, shared by every thread that chose it; a Git checkout of the thread's own,
//! where the plugin opens the counterpart of the original; or a model the plugin makes for
//! the thread alone. A thread's own workspace is the project's child: it is loaded the
//! first time a frontend shows the thread or an agent works in it, never listed as a
//! project, and it lives as long as the project does, whichever thread is shown. A
//! remote project's threads work on its machine: a thread's own workspace there shows
//! here as a copy of its own, which that machine opens and checks.

mod registry;

use std::path::{Path, PathBuf};

pub use registry::{RemoteDestination, WorkspaceKey};
pub(super) use registry::{OwnWorkspace, WorkspaceRegistry};

use super::Ide;
use crate::events::WorkspaceId;
use crate::handle::WorkspaceHandle;
use crate::paths;
use crate::plugin::remote::{LocalFuture, ThreadTarget};
use crate::plugin::{Provisioning, ThreadContext, ThreadSettings};
use crate::runtime::{self, Model};
use crate::state::ChatProject;
use crate::workspace::{Focus, Session, Workspace};

/// What the chat's host keeps of a thread bound to a project's workspace, in the
/// engine's words: what its frontends and agents need to open the workspace it works in.
#[derive(Clone, Debug, PartialEq)]
pub struct ThreadBinding {
    /// The thread, as the chat's host knows it.
    pub thread: String,
    /// The project it was made for: the original's path, a project file or a folder.
    pub project: PathBuf,
    /// The kind of that project: its plugin's, or `folder`.
    pub kind: String,
    /// The id of the plugin's choice the thread was made with.
    pub choice: String,
    pub provisioning: Provisioning,
    /// What the plugin keeps of the choice's settings.
    pub settings: Option<ThreadSettings>,
    /// What the thread's workspace is called where threads are listed, when its choice's
    /// name does not say enough.
    pub label: Option<String>,
    /// The folder its agent works in.
    pub cwd: PathBuf,
    /// The Git checkout of its own, for a mapped checkout.
    pub checkout: Option<ThreadCheckout>,
    pub state: BindingState,
    /// How many times where the thread works changed, as the chat's host counts: a
    /// binding of an older revision than one seen before is stale.
    pub revision: u64,
}

/// A thread's Git worktree: its own, made from the branch checked out in the original
/// project when the thread was made, or one of the repository's made before.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ThreadCheckout {
    /// The worktree's name: its folder's, and its branch's for one of the thread's own.
    pub name: String,
    /// Its folder.
    pub worktree: PathBuf,
    /// Its branch.
    pub branch: String,
    /// The branch checked out in the original then.
    pub base_branch: String,
    /// The commit that branch was at, where the worktree starts.
    pub base_oid: String,
}

/// Whether a thread's workspace can be opened.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum BindingState {
    Ready,
    /// A thread whose worktree is made when its first message is sent.
    Draft,
    /// The workspace cannot be opened, for this reason; its thread is kept as it is.
    Unavailable(String),
}

impl ThreadBinding {
    /// Whether the thread works in the original project's workspace.
    pub fn shares_original(&self) -> bool {
        self.provisioning == Provisioning::ReuseOriginal
    }
}

/// A workspace something acts on: a project's original, or the one a thread of it works
/// in, as [`Ide::resolve_workspace`] found it.
#[derive(Clone)]
pub struct ResolvedWorkspace {
    /// The project, as the chat keeps it.
    pub owner: ChatProject,
    /// The thread it was resolved for; `None` for the original asked for itself.
    pub thread: Option<String>,
    /// The revision of where that thread works it was resolved at.
    pub revision: Option<u64>,
    /// Which of the project's workspaces it is.
    pub key: WorkspaceKey,
    pub handle: WorkspaceHandle,
}

/// What to resolve.
#[derive(Clone, Debug)]
pub enum WorkspaceRequest {
    /// The original workspace of the project `owner`, for a caller of no thread.
    Original(ChatProject),
    /// The workspace the thread of `binding`, made for the project `owner`, works in.
    Bound { owner: ChatProject, binding: Box<ThreadBinding> },
}

/// A request checked, its checkout inspected, ready to be installed on the engine's
/// thread ([`Ide::resolve_prepared`]).
pub struct PreparedTarget {
    owner: ChatProject,
    /// Which opening of the project it was prepared for.
    generation: u64,
    key: WorkspaceKey,
    binding: Option<ThreadBinding>,
}

/// A request checked on the engine's thread; what is left to read off it.
struct Plan {
    owner: ChatProject,
    generation: u64,
    binding: Option<ThreadBinding>,
    inspect: Inspect,
}

/// What is left to learn of where a request's workspace is.
enum Inspect {
    Known(WorkspaceKey),
    /// The counterpart of the project at `project` in the checkout `worktree`, which the
    /// thread working in `cwd` works in.
    Checkout { thread: String, project: PathBuf, worktree: PathBuf, cwd: PathBuf },
}

impl Inspect {
    /// The key of the workspace; Git and the file system are read for a checkout.
    fn key(self) -> anyhow::Result<WorkspaceKey> {
        let (thread, project, worktree, cwd) = match self {
            Inspect::Known(key) => return Ok(key),
            Inspect::Checkout { thread, project, worktree, cwd } => (thread, project, worktree, cwd),
        };
        let mapped = super::worktrees::counterpart(&project, &worktree)?;
        let worktree = paths::canonical(&worktree).unwrap_or(worktree);
        anyhow::ensure!(
            paths::relative_to(&mapped, &worktree).is_some() && paths::relative_to(paths::folder_of(&mapped), &worktree).is_some(),
            "{} leads out of thread {thread}'s checkout {}",
            mapped.display(),
            worktree.display()
        );
        anyhow::ensure!(
            paths::same_path(paths::folder_of(&mapped), &cwd),
            "Thread {thread} works in {}, not in {}",
            cwd.display(),
            paths::folder_of(&mapped).display()
        );
        Ok(WorkspaceKey::Checkout(mapped))
    }
}

/// Which of the shown project's workspaces shows, and for which of its chat's threads.
#[derive(Clone, Debug, Default, PartialEq)]
pub(super) struct Presented {
    /// The thread shown with it; `None` when no thread was asked for.
    pub(super) thread: Option<String>,
    /// `None` for the original.
    pub(super) key: Option<WorkspaceKey>,
}

impl Ide {
    /// The workspace `request` asks for, loaded or opened if need be, nothing shown: its
    /// project is found by what it is, the thread's binding checked against what the
    /// project's workspaces were said before, a checkout inspected off the engine's
    /// thread, then all checked again as it is installed.
    pub async fn resolve_workspace(ide: &Model<Ide>, request: WorkspaceRequest) -> anyhow::Result<ResolvedWorkspace> {
        let preparing = ide.update(|ide| ide.prepare_target(request))?;
        let prepared = preparing.await?;
        ide.update(|ide| ide.resolve_prepared(prepared))
    }

    /// Check `request` and inspect, off the engine's thread, the checkout it names.
    pub fn prepare_target(&mut self, request: WorkspaceRequest) -> anyhow::Result<LocalFuture<anyhow::Result<PreparedTarget>>> {
        let Plan { owner, generation, binding, inspect } = self.plan(request)?;
        Ok(Box::pin(async move {
            let key = runtime::background(move || inspect.key()).await?;
            Ok(PreparedTarget { owner, generation, key, binding })
        }))
    }

    /// [`Self::resolve_workspace`], its checkout inspected on this thread.
    pub fn resolve_now(&mut self, request: WorkspaceRequest) -> anyhow::Result<ResolvedWorkspace> {
        let Plan { owner, generation, binding, inspect } = self.plan(request)?;
        let key = inspect.key()?;
        self.resolve_prepared(PreparedTarget { owner, generation, key, binding })
    }

    /// Install `prepared`: when its project is still the one it was prepared for and the
    /// thread's binding is still the newest heard of, the workspace it names, opened the
    /// first time, then kept as long as the project is open. Nothing is shown.
    pub fn resolve_prepared(&mut self, prepared: PreparedTarget) -> anyhow::Result<ResolvedWorkspace> {
        let PreparedTarget { owner, generation, key, binding } = prepared;
        let ix = self.owner_index(&owner)?;
        anyhow::ensure!(self.projects[ix].generation == generation, "{} was closed meanwhile", owner.path.display());
        let Some(binding) = binding else {
            let handle = self.original_handle(ix)?;
            return Ok(ResolvedWorkspace { owner, thread: None, revision: None, key: WorkspaceKey::Original, handle });
        };
        self.projects[ix].registry.check_assignment(&key, &binding)?;
        let handle = match &key {
            WorkspaceKey::Original => self.original_handle(ix)?,
            key => match self.projects[ix].registry.child(key) {
                Some(child) => child.handle(self.frontend),
                None => {
                    let opened = self.open_child(ix, key, &binding)?;
                    let handle = self.projects[ix].registry.insert_child(key.clone(), opened).handle(self.frontend);
                    self.changed();
                    handle
                }
            },
        };
        self.projects[ix].registry.bind(key.clone(), binding.clone())?;
        Ok(ResolvedWorkspace { owner, thread: Some(binding.thread), revision: Some(binding.revision), key, handle })
    }

    /// The workspace the thread of `binding` works in, of the project of this machine at
    /// `ix`, which it must have been made for. Nothing is shown.
    pub fn thread_workspace(&mut self, ix: usize, binding: &ThreadBinding) -> anyhow::Result<Model<Workspace>> {
        match self.thread_handle(ix, binding)? {
            WorkspaceHandle::Local { workspace, .. } => Ok(workspace),
            WorkspaceHandle::Remote(remote) => anyhow::bail!("Thread {}'s workspace runs on {}: it opens there", binding.thread, remote.location()),
        }
    }

    /// The workspace the thread of `binding` works in, of the project at `ix`, as
    /// frontends hold it: for a remote project, its own, else a copy of the thread's own,
    /// which its machine opens when the copy connects. Nothing is shown.
    pub fn thread_handle(&mut self, ix: usize, binding: &ThreadBinding) -> anyhow::Result<WorkspaceHandle> {
        let owner = self.projects.get(ix).ok_or_else(|| anyhow::anyhow!("No project {ix}"))?.chat_project();
        Ok(self.resolve_now(WorkspaceRequest::Bound { owner, binding: Box::new(binding.clone()) })?.handle)
    }

    /// Record the host's revision even when its destination cannot be opened.
    pub fn observe_binding(&mut self, owner: &ChatProject, binding: &ThreadBinding) -> anyhow::Result<usize> {
        let ix = self.owner_index(owner)?;
        let project = &mut self.projects[ix];
        anyhow::ensure!(
            paths::same_path(&project.path, &binding.project) && project.kind == binding.kind,
            "Thread {} was made for {}, not {}",
            binding.thread,
            binding.project.display(),
            project.path.display()
        );
        project.registry.check_revision(binding)?;
        project.registry.observe(binding);
        Ok(ix)
    }

    /// Check `request` on the engine's thread: its project open, the thread made for it,
    /// its workspace one that can be opened, its binding not older than what was heard.
    fn plan(&mut self, request: WorkspaceRequest) -> anyhow::Result<Plan> {
        let (owner, binding) = match request {
            WorkspaceRequest::Original(owner) => {
                let ix = self.owner_index(&owner)?;
                let generation = self.projects[ix].generation;
                return Ok(Plan { owner, generation, binding: None, inspect: Inspect::Known(WorkspaceKey::Original) });
            }
            WorkspaceRequest::Bound { owner, binding } => (owner, *binding),
        };
        let ix = self.observe_binding(&owner, &binding)?;
        let project = &self.projects[ix];
        match &binding.state {
            BindingState::Ready => {}
            BindingState::Draft => anyhow::bail!("Thread {}'s worktree is made when its first message is sent", binding.thread),
            BindingState::Unavailable(reason) => anyhow::bail!("Thread {}'s workspace cannot be opened: {reason}", binding.thread),
        }
        let checkout = || binding.checkout.as_ref().ok_or_else(|| anyhow::anyhow!("Thread {} has no checkout of its own", binding.thread));
        let inspect = match (project.is_remote(), binding.provisioning) {
            (_, Provisioning::ReuseOriginal) => Inspect::Known(WorkspaceKey::Original),
            (true, Provisioning::NewInstance) => Inspect::Known(WorkspaceKey::Remote(RemoteDestination::Instance(binding.thread.clone()))),
            (true, Provisioning::MappedCheckout) => Inspect::Known(WorkspaceKey::Remote(RemoteDestination::Checkout(checkout()?.worktree.clone()))),
            (false, Provisioning::NewInstance) => Inspect::Known(WorkspaceKey::Instance(binding.thread.clone())),
            (false, Provisioning::MappedCheckout) => {
                Inspect::Checkout { thread: binding.thread.clone(), project: project.path.clone(), worktree: checkout()?.worktree.clone(), cwd: binding.cwd.clone() }
            }
        };
        let generation = project.generation;
        Ok(Plan { owner, generation, binding: Some(binding), inspect })
    }

    /// The index of the project `owner` names: its path on its machine, exactly.
    pub fn owner_index(&self, owner: &ChatProject) -> anyhow::Result<usize> {
        self.projects
            .iter()
            .position(|project| project.machine() == owner.machine && paths::same_path(&project.path, &owner.path))
            .ok_or_else(|| anyhow::anyhow!("{} is not open", owner.path.display()))
    }

    /// The original workspace of the project at `ix` as frontends hold it, loaded if
    /// need be.
    fn original_handle(&mut self, ix: usize) -> anyhow::Result<WorkspaceHandle> {
        if let Some(remote) = self.projects[ix].remote() {
            return Ok(WorkspaceHandle::Remote(remote.clone()));
        }
        let workspace = self.loaded_workspace(ix)?;
        Ok(WorkspaceHandle::Local { workspace, frontend: self.frontend })
    }

    /// Open the workspace `key` of the project at `ix` for the thread of `binding`.
    fn open_child(&mut self, ix: usize, key: &WorkspaceKey, binding: &ThreadBinding) -> anyhow::Result<OwnWorkspace> {
        let project = &self.projects[ix];
        match key {
            WorkspaceKey::Original => anyhow::bail!("The original is no child of its project"),
            WorkspaceKey::Remote(_) => {
                let remote = project.remote().ok_or_else(|| anyhow::anyhow!("{} is a project of this machine", project.name))?;
                let target = ThreadTarget { thread: binding.thread.clone(), revision: binding.revision };
                Ok(OwnWorkspace::Remote(remote.thread_workspace(target)))
            }
            WorkspaceKey::Instance(thread) => {
                let context = ThreadContext { thread: thread.clone(), choice: binding.choice.clone(), settings: binding.settings.clone() };
                let opened = self.plugins.open_thread(&binding.project, &binding.kind, &context)?;
                Ok(OwnWorkspace::Here(self.new_workspace(Some(opened), Session::Instance { thread: thread.clone() })))
            }
            WorkspaceKey::Checkout(mapped) => {
                if let Some(listed) = self.listed_here(mapped) {
                    anyhow::bail!("{} is open as a project of its own ({}): close it to open it as thread {}'s", mapped.display(), listed, binding.thread);
                }
                let opened = self.plugins.open(mapped, &binding.kind)?;
                Ok(OwnWorkspace::Here(self.new_workspace(Some(opened), Session::Checkout)))
            }
        }
    }

    /// The name of the project of this machine listed at `path`, if one is.
    fn listed_here(&self, path: &Path) -> Option<&str> {
        self.projects.iter().find(|project| !project.is_remote() && paths::same_path(&project.path, path)).map(|project| project.name.as_str())
    }

    /// The project of this machine that opened its checkout at `path` for a thread of its
    /// own, if one did.
    pub(super) fn checkout_owner(&self, path: &Path) -> Option<&str> {
        self.projects.iter().find(|project| !project.is_remote() && project.registry.has_checkout(path)).map(|project| project.name.as_str())
    }

    /// The thread of the project at `ix` working in a checkout of its own that holds
    /// `path`, among the threads whose workspaces were asked for.
    pub fn thread_in_checkout(&self, ix: usize, path: &Path) -> Option<&str> {
        self.projects.get(ix)?.registry.thread_in_checkout(path)
    }

    /// Reject a deferred operation after a close, move or failed newer observation.
    pub fn validate_workspace(&self, resolved: &ResolvedWorkspace) -> anyhow::Result<usize> {
        let ix = self.owner_index(&resolved.owner)?;
        let held = match &resolved.key {
            WorkspaceKey::Original => self.projects[ix].handle(self.frontend),
            key => self.projects[ix].registry.child(key).map(|child| child.handle(self.frontend)),
        };
        anyhow::ensure!(held.is_some_and(|held| held.id() == resolved.handle.id()), "{}'s workspace was closed meanwhile", resolved.owner.path.display());
        if let (Some(thread), Some(revision)) = (&resolved.thread, resolved.revision) {
            let current = self.projects[ix].registry.assignment(thread).map(|(key, binding)| (key.clone(), binding.revision));
            anyhow::ensure!(current == Some((resolved.key.clone(), revision)), "Thread {thread} moved meanwhile");
        }
        Ok(ix)
    }

    /// Show `resolved`: its project, with that workspace and its thread. Fails, changing
    /// nothing, when it is no longer what its project holds for its thread.
    pub fn present(&mut self, resolved: &ResolvedWorkspace) -> anyhow::Result<()> {
        let ix = self.validate_workspace(resolved)?;
        self.begin_selection();
        self.install_selection(ix, resolved)?;
        self.chat_selection = Some(match &resolved.thread {
            Some(id) => super::ChatSelection::Reveal(id.clone()),
            None => super::ChatSelection::Original,
        });
        Ok(())
    }

    /// Commit a panel request without echoing a second request to that panel.
    pub fn commit_selection(&mut self, ticket: u64, resolved: &ResolvedWorkspace) -> anyhow::Result<()> {
        anyhow::ensure!(ticket == self.selection_generation, "Another workspace was selected");
        let ix = self.validate_workspace(resolved)?;
        self.install_selection(ix, resolved)
    }

    /// Both navigation directions install the same model and focus it once.
    fn install_selection(&mut self, ix: usize, resolved: &ResolvedWorkspace) -> anyhow::Result<()> {
        self.enter(ix)?;
        self.presented = Presented { thread: resolved.thread.clone(), key: Some(resolved.key.clone()).filter(|key| *key != WorkspaceKey::Original) };
        self.remember_selection(ix);
        match &resolved.handle {
            WorkspaceHandle::Local { workspace, .. } => workspace.update(|w| w.request_focus(Focus::Default)),
            WorkspaceHandle::Remote(remote) => remote.connect(),
        }
        self.persist();
        self.changed();
        Ok(())
    }

    /// Whether the project shown is `owner`, with the workspace its thread `thread`
    /// works in as of `revision`.
    pub fn presents(&self, owner: &ChatProject, thread: &str, revision: u64) -> bool {
        let Ok(ix) = self.owner_index(owner) else {
            return false;
        };
        if self.active != Some(ix) || self.presented.thread.as_deref() != Some(thread) {
            return false;
        }
        let shown = self.presented.key.clone().unwrap_or(WorkspaceKey::Original);
        self.projects[ix].registry.assignment(thread).is_some_and(|(key, binding)| *key == shown && binding.revision == revision)
    }

    /// Show the project at `ix` with the workspace the thread of `binding` works in,
    /// opened the first time; remembered. Nothing changes when it cannot be opened.
    pub fn select_thread(&mut self, ix: usize, binding: &ThreadBinding) -> anyhow::Result<()> {
        let owner = self.projects.get(ix).ok_or_else(|| anyhow::anyhow!("No project {ix}"))?.chat_project();
        let resolved = self.resolve_now(WorkspaceRequest::Bound { owner, binding: Box::new(binding.clone()) })?;
        self.present(&resolved)
    }

    /// Show the project at `ix` with its original workspace, whichever thread's showed
    /// before; remembered.
    pub fn show_original(&mut self, ix: usize) -> anyhow::Result<()> {
        self.activate(ix)?;
        self.remember_selection(ix);
        Ok(())
    }

    /// Remember which thread the project at `ix` shows.
    fn remember_selection(&mut self, ix: usize) {
        let project = &self.projects[ix];
        let mut state = self.state.borrow_mut();
        if state.set_thread_selection(project.machine().as_deref(), &project.path, self.presented.thread.clone()) {
            state.save_or_report(&self.events);
        }
    }

    /// The thread shown with the project shown; `None` while it shows its original
    /// workspace for no thread.
    pub fn selected_thread(&self) -> Option<&str> {
        self.presented.thread.as_deref()
    }

    /// The thread the project at `ix` showed last with its workspace, as the last
    /// session left it.
    pub fn saved_thread_selection(&self, ix: usize) -> Option<String> {
        let project = self.projects.get(ix)?;
        self.state.borrow().thread_selection(project.machine().as_deref(), &project.path)
    }

    /// Whether the Projects panel folds the rows of the threads at work of the project at
    /// `ix` under its row.
    pub fn thread_rows_collapsed(&self, ix: usize) -> bool {
        self.projects.get(ix).is_some_and(|project| self.state.borrow().thread_rows_collapsed(project.machine().as_deref(), &project.path))
    }

    /// Fold the rows of the threads at work of the project at `ix` under its row, or
    /// unfold them; remembered.
    pub fn toggle_thread_rows(&mut self, ix: usize) {
        let Some(project) = self.projects.get(ix) else {
            return;
        };
        self.state.borrow_mut().toggle_thread_rows(project.machine().as_deref(), &project.path);
        self.state.borrow().save_or_report(&self.events);
        self.changed();
    }

    /// The project a workspace of this engine belongs to, and which of its workspaces it
    /// is. Several threads may work in it: who asked for it says which one.
    pub fn owner_of(&self, id: WorkspaceId) -> Option<(usize, WorkspaceKey)> {
        self.projects.iter().enumerate().find_map(|(ix, project)| {
            if project.handle(self.frontend).is_some_and(|handle| handle.id() == id) {
                return Some((ix, WorkspaceKey::Original));
            }
            Some((ix, project.registry.key_of(id)?.clone()))
        })
    }

    /// The handle of the workspace shown for the project at `ix`: the one presented, when
    /// the project is the one shown, else its original.
    pub(super) fn shown_handle(&self, ix: usize) -> Option<WorkspaceHandle> {
        let project = &self.projects[ix];
        let presented = self.presented.key.as_ref().filter(|_| self.active == Some(ix)).and_then(|key| project.registry.child(key));
        presented.map(|child| child.handle(self.frontend)).or_else(|| project.handle(self.frontend))
    }
}

#[cfg(test)]
pub(super) mod tests {
    use std::path::{Path, PathBuf};
    use std::process::Command as Git;

    use super::{BindingState, ThreadBinding, ThreadCheckout, WorkspaceKey, WorkspaceRequest};
    use crate::events::FrontendId;
    use crate::handle::WorkspaceHandle;
    use crate::ide::Ide;
    use crate::paths;
    use crate::plugin::fixture::{self, NotebookPlugin};
    use crate::plugin::{FOLDER_KIND, Plugins, Provisioning};
    use crate::runtime::{self, Model};
    use crate::workspace::{Command, Workspace, WorkspaceState as _};

    /// A folder of its own for one test, removed when the test ends.
    pub(in crate::ide) struct Scratch(pub(in crate::ide) PathBuf);

    impl Scratch {
        pub(in crate::ide) fn new(name: &str) -> Self {
            let nonce = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos();
            let dir = std::env::temp_dir().join(format!("code-code-thread-workspaces-{name}-{}-{nonce}", std::process::id()));
            std::fs::create_dir_all(&dir).unwrap();
            Self(paths::canonical(&dir).unwrap())
        }
    }

    impl Drop for Scratch {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    pub(in crate::ide) fn git(dir: &Path, args: &[&str]) {
        let output = Git::new("git").arg("-C").arg(dir).args(["-c", "user.name=me", "-c", "user.email=me@here"]).args(args).output().unwrap();
        assert!(output.status.success(), "git {args:?}: {}", String::from_utf8_lossy(&output.stderr));
    }

    /// A repository on `main` whose folder `app` holds `lib.rs`, and a worktree of it
    /// on its own branch beside it, made as the chat's host makes a thread's.
    pub(in crate::ide) fn repository(scratch: &Scratch) -> (PathBuf, ThreadCheckout) {
        let repo = scratch.0.join("repo");
        std::fs::create_dir_all(repo.join("app")).unwrap();
        std::fs::write(repo.join("app").join("lib.rs"), "fn main() {}\n").unwrap();
        git(&repo, &["init", "-q", "-b", "main"]);
        git(&repo, &["add", "-A"]);
        git(&repo, &["commit", "-q", "-m", "first"]);
        let worktree = scratch.0.join("worktrees").join("cedar-7f2a91");
        git(&repo, &["worktree", "add", "-q", "-b", "code-code/cedar-7f2a91", worktree.to_str().unwrap()]);
        let checkout = ThreadCheckout { name: "cedar-7f2a91".into(), worktree: paths::canonical(&worktree).unwrap(), branch: "code-code/cedar-7f2a91".into(), base_branch: "main".into(), base_oid: String::new() };
        (repo.join("app"), checkout)
    }

    pub(in crate::ide) fn binding(thread: &str, project: &Path, kind: &str, provisioning: Provisioning, cwd: PathBuf) -> ThreadBinding {
        ThreadBinding { thread: thread.into(), project: project.to_path_buf(), kind: kind.into(), choice: String::new(), provisioning, settings: None, label: None, cwd, checkout: None, state: BindingState::Ready, revision: 1 }
    }

    pub(in crate::ide) fn opened(ide: &Model<Ide>, path: &Path) -> (usize, PathBuf) {
        let ix = ide.update(|ide| ide.open_project(path.to_path_buf())).unwrap().index;
        (ix, ide.read().projects()[ix].path().to_path_buf())
    }

    pub(in crate::ide) fn id_of(workspace: &Model<Workspace>) -> crate::events::WorkspaceId {
        workspace.read().id()
    }

    /// Open `file` in `workspace` and change its text, unsaved.
    pub(in crate::ide) fn edit(workspace: &Model<Workspace>, file: &Path) {
        let frontend = FrontendId::next();
        workspace.update(|w| w.open_file(file, false));
        let id = workspace.read().docs().iter().find(|doc| doc.path == file).unwrap().id();
        let dirty = workspace.read().dirty_count();
        drop(workspace.update(|w| w.apply(frontend, Command::SetDocumentText { id, text: format!("fn changed{dirty}() {{}}\n") })));
        assert!(workspace.read().docs().iter().any(|doc| doc.id() == id && doc.is_dirty()));
    }

    /// The thread `thread` of the project at `path`, working in the checkout `checkout`
    /// at the revision `revision` of where it works.
    pub(in crate::ide) fn in_checkout(thread: &str, path: &Path, checkout: &ThreadCheckout, revision: u64) -> ThreadBinding {
        let mapped = checkout.worktree.join("app");
        ThreadBinding { checkout: Some(checkout.clone()), revision, ..binding(thread, path, FOLDER_KIND, Provisioning::MappedCheckout, mapped) }
    }

    /// A second worktree of the repository of `checkout`, on its branch `name`.
    fn another_checkout(scratch: &Scratch, checkout: &ThreadCheckout, name: &str) -> ThreadCheckout {
        let worktree = scratch.0.join("worktrees").join(name);
        git(&checkout.worktree, &["worktree", "add", "-q", "-b", name, worktree.to_str().unwrap()]);
        ThreadCheckout { name: name.into(), worktree: paths::canonical(&worktree).unwrap(), branch: name.into(), ..checkout.clone() }
    }

    #[test]
    fn a_thread_in_its_checkout_has_a_workspace_beside_the_original_s_that_keeps_its_edits() {
        let scratch = Scratch::new("checkout");
        let (app, checkout) = repository(&scratch);
        let ide = Ide::in_memory(Plugins::new(Vec::new(), Vec::new()));
        let (ix, path) = opened(&ide, &app);
        let mut t1 = binding("t1", &path, FOLDER_KIND, Provisioning::MappedCheckout, checkout.worktree.join("app"));
        t1.checkout = Some(checkout.clone());
        let original = ide.update(|ide| ide.loaded_workspace(ix)).unwrap();

        ide.update(|ide| ide.select_thread(ix, &t1)).unwrap();
        let own = ide.update(|ide| ide.thread_workspace(ix, &t1)).unwrap();
        assert_ne!(id_of(&own), id_of(&original));
        assert_eq!(ide.read().current().unwrap().id(), id_of(&own));
        assert!(paths::same_path(own.read().project().unwrap().path(), &checkout.worktree.join("app")));
        let mapped = paths::canonical(&checkout.worktree.join("app")).unwrap();
        assert_eq!(ide.read().owner_of(id_of(&own)), Some((ix, WorkspaceKey::Checkout(mapped))));
        assert_eq!(ide.read().projects().len(), 1);
        edit(&own, &checkout.worktree.join("app").join("lib.rs"));

        ide.update(|ide| ide.show_original(ix)).unwrap();
        assert_eq!(ide.read().current().unwrap().id(), id_of(&original));
        assert_eq!(ide.read().selected_thread(), None);
        ide.update(|ide| ide.select_thread(ix, &t1)).unwrap();
        assert_eq!(ide.read().current().unwrap().id(), id_of(&own));
        assert_eq!(own.read().dirty_count(), 1);
        assert_eq!(original.read().dirty_count(), 0);
        assert_eq!(ide.read().saved_thread_selection(ix).as_deref(), Some("t1"));
        assert_eq!(ide.read().loaded().len(), 2);

        let refused = ide.update(|ide| ide.close_local_project(ix, false)).unwrap_err();
        assert!(format!("{refused:#}").contains("lib.rs"), "{refused:#}");
        assert!(ide.update(|ide| ide.switch_project_worktree(ix, &checkout.worktree)).is_err());
    }

    #[test]
    fn a_checkout_that_is_not_the_projects_worktree_or_is_listed_is_not_opened() {
        let scratch = Scratch::new("refused");
        let (app, checkout) = repository(&scratch);
        let ide = Ide::in_memory(Plugins::new(Vec::new(), Vec::new()));
        let (ix, path) = opened(&ide, &app);
        let elsewhere = scratch.0.join("elsewhere");
        std::fs::create_dir_all(elsewhere.join("app")).unwrap();
        let mut foreign = binding("t1", &path, FOLDER_KIND, Provisioning::MappedCheckout, elsewhere.join("app"));
        foreign.checkout = Some(ThreadCheckout { worktree: elsewhere.clone(), ..checkout.clone() });
        assert!(ide.update(|ide| ide.thread_workspace(ix, &foreign)).is_err());

        let draft = ThreadBinding { state: BindingState::Draft, checkout: Some(checkout.clone()), ..foreign.clone() };
        assert!(ide.update(|ide| ide.thread_workspace(ix, &draft)).is_err());
        let other = binding("t2", &scratch.0, FOLDER_KIND, Provisioning::ReuseOriginal, scratch.0.clone());
        assert!(ide.update(|ide| ide.thread_workspace(ix, &other)).is_err());

        opened(&ide, &checkout.worktree.join("app"));
        let mut listed = binding("t3", &path, FOLDER_KIND, Provisioning::MappedCheckout, checkout.worktree.join("app"));
        listed.checkout = Some(checkout);
        let Err(error) = ide.update(|ide| ide.thread_workspace(ix, &listed)) else {
            panic!("a checkout listed as a project was opened again");
        };
        assert!(format!("{error:#}").contains("open as a project of its own"), "{error:#}");
        assert_eq!(ide.read().loaded_here().len(), 2);
    }

    #[test]
    fn threads_of_their_own_instances_get_models_of_their_own_at_the_original_s_path() {
        let scratch = Scratch::new("instances");
        std::fs::write(scratch.0.join(fixture::MARKER), "").unwrap();
        let ide = Ide::in_memory(Plugins::new(vec![Box::new(NotebookPlugin)], Vec::new()));
        let (ix, path) = opened(&ide, &scratch.0);
        let own = |thread: &str| ThreadBinding { choice: fixture::SCRATCH.into(), ..binding(thread, &path, fixture::KIND, Provisioning::NewInstance, scratch.0.clone()) };
        let shared = binding("local", &path, fixture::KIND, Provisioning::ReuseOriginal, scratch.0.clone());

        let original = ide.update(|ide| ide.loaded_workspace(ix)).unwrap();
        let one = ide.update(|ide| ide.thread_workspace(ix, &own("t1"))).unwrap();
        let two = ide.update(|ide| ide.thread_workspace(ix, &own("t2"))).unwrap();
        assert_eq!(ide.update(|ide| ide.thread_workspace(ix, &own("t1"))).map(|w| id_of(&w)).unwrap(), id_of(&one));
        assert_eq!(ide.update(|ide| ide.thread_workspace(ix, &shared)).map(|w| id_of(&w)).unwrap(), id_of(&original));
        let ids = [id_of(&original), id_of(&one), id_of(&two)];
        assert!(ids[0] != ids[1] && ids[1] != ids[2] && ids[0] != ids[2]);
        assert_eq!(ide.read().loaded_here().len(), 3);
        let brief = |workspace: &Model<Workspace>| workspace.read().project().unwrap().model().agent_brief().unwrap();
        assert_eq!(brief(&original), "original");
        assert!(brief(&one).starts_with("thread t1 choice scratch"));
        assert!(brief(&two).starts_with("thread t2"));

        let page = |workspace: &Model<Workspace>| workspace.update(|w| w.call_agent_tool(fixture::PAGE_TOOL, &serde_json::json!({}))).unwrap()["pages"].as_u64().unwrap();
        assert_eq!((page(&one), page(&one), page(&two), page(&original)), (1, 2, 1, 1));
        assert!(!ide.read().state().borrow().recent.iter().any(|recent| recent != &path));
    }

    #[test]
    fn a_draft_moved_between_checkouts_finds_each_with_its_edits_and_refuses_older_words() {
        let scratch = Scratch::new("retarget");
        let (app, w1) = repository(&scratch);
        let w2 = another_checkout(&scratch, &w1, "other");
        let ide = Ide::in_memory(Plugins::new(Vec::new(), Vec::new()));
        let (ix, path) = opened(&ide, &app);
        let original = ide.update(|ide| ide.loaded_workspace(ix)).unwrap();

        ide.update(|ide| ide.select_thread(ix, &in_checkout("t", &path, &w1, 1))).unwrap();
        let first = ide.update(|ide| ide.thread_workspace(ix, &in_checkout("t", &path, &w1, 1))).unwrap();
        edit(&first, &w1.worktree.join("app").join("lib.rs"));

        let owner = ide.read().projects()[ix].chat_project();
        assert!(ide.read().presents(&owner, "t", 1));
        ide.update(|ide| ide.select_thread(ix, &in_checkout("t", &path, &w2, 2))).unwrap();
        assert!(!ide.read().presents(&owner, "t", 1) && ide.read().presents(&owner, "t", 2), "the thread moved since");
        let second = ide.read().current().unwrap();
        assert!(paths::same_path(&second.read().project_info().unwrap().path, &w2.worktree.join("app")));
        assert_ne!(second.id(), id_of(&first));
        assert!(ide.update(|ide| ide.thread_workspace(ix, &in_checkout("t", &path, &w1, 1))).is_err(), "a late word of W1 was taken");
        assert_eq!(ide.read().current().unwrap().id(), second.id());

        let local = ThreadBinding { revision: 3, ..binding("t", &path, FOLDER_KIND, Provisioning::ReuseOriginal, app.clone()) };
        ide.update(|ide| ide.select_thread(ix, &local)).unwrap();
        assert_eq!((ide.read().current().unwrap().id(), ide.read().selected_thread()), (id_of(&original), Some("t")));

        let request = WorkspaceRequest::Bound { owner: owner.clone(), binding: Box::new(in_checkout("t", &path, &w1, 4)) };
        let back = runtime::block_on(Ide::resolve_workspace(&ide, request)).unwrap();
        assert!(!ide.read().presents(&owner, "t", 4), "found, not shown yet");
        assert_eq!(back.handle.id(), id_of(&first));
        assert_eq!(first.read().dirty_count(), 1, "W1 kept its edit");
        assert_eq!(ide.read().current().unwrap().id(), id_of(&original), "resolving showed nothing");
        ide.update(|ide| ide.present(&back)).unwrap();
        assert_eq!(ide.read().current().unwrap().id(), id_of(&first));
        assert_eq!(ide.read().loaded_here().len(), 3);
    }

    #[test]
    fn threads_in_one_checkout_share_its_workspace_which_no_project_of_the_list_shares() {
        let scratch = Scratch::new("shared");
        let (app, checkout) = repository(&scratch);
        let ide = Ide::in_memory(Plugins::new(Vec::new(), Vec::new()));
        let (ix, path) = opened(&ide, &app);

        let first = ide.update(|ide| ide.thread_workspace(ix, &in_checkout("t1", &path, &checkout, 1))).unwrap();
        let second = ide.update(|ide| ide.thread_workspace(ix, &in_checkout("t2", &path, &checkout, 1))).unwrap();
        assert_eq!(id_of(&first), id_of(&second));
        assert_eq!(ide.read().loaded_here().len(), 2);

        let refused = ide.update(|ide| ide.add_project(checkout.worktree.join("app"))).unwrap_err();
        assert!(format!("{refused:#}").contains("thread's workspace"), "{refused:#}");
        assert_eq!(ide.read().projects().len(), 1);
    }

    #[test]
    fn a_thread_s_checkout_belongs_to_its_project_by_what_it_is_not_by_its_path() {
        let scratch = Scratch::new("owner");
        let (app, checkout) = repository(&scratch);
        let ide = Ide::in_memory(Plugins::new(Vec::new(), Vec::new()));
        let (ix, path) = opened(&ide, &app);
        let own = ide.update(|ide| ide.thread_workspace(ix, &in_checkout("t1", &path, &checkout, 1))).unwrap();

        assert!(matches!(ide.read().owner_of(id_of(&own)), Some((owner, WorkspaceKey::Checkout(_))) if owner == ix));
        assert_eq!(ide.read().project_holding(None, &app), Some(ix));
        assert_eq!(ide.read().project_holding(None, &checkout.worktree.join("app")), None);
    }

    #[test]
    fn a_thread_s_command_runs_in_the_checkout_it_works_in_whatever_the_project_shows() {
        let scratch = Scratch::new("command");
        let (app, checkout) = repository(&scratch);
        let ide = Ide::in_memory(Plugins::new(Vec::new(), Vec::new()));
        let (ix, path) = opened(&ide, &app);
        let owner = ide.read().projects()[ix].chat_project();
        ide.update(|ide| ide.show_original(ix)).unwrap();

        let request = WorkspaceRequest::Bound { owner, binding: Box::new(in_checkout("t1", &path, &checkout, 1)) };
        let resolved = runtime::block_on(Ide::resolve_workspace(&ide, request)).unwrap();
        runtime::block_on(resolved.handle.send(Command::RunInNewTerminal { title: "Tests".into(), command: "true".into() })).unwrap();

        let WorkspaceHandle::Local { workspace: own, .. } = &resolved.handle else {
            panic!("a checkout of this machine opens here");
        };
        let cwd = own.read().terminals().iter().find(|terminal| terminal.title == "Tests").and_then(|terminal| terminal.initial_cwd().map(Path::to_path_buf));
        assert_eq!(cwd, Some(checkout.worktree.join("app")));
        let original = ide.update(|ide| ide.loaded_workspace(ix)).unwrap();
        assert!(original.read().terminals().iter().all(|terminal| terminal.title != "Tests"), "nothing ran in the original");
        assert_eq!(ide.read().selected_thread(), None, "running showed nothing");
        own.update(Workspace::shutdown);
    }

    #[test]
    fn returning_to_the_project_supersedes_a_pending_chat_selection() {
        let scratch = Scratch::new("navigation");
        let (app, checkout) = repository(&scratch);
        let ide = Ide::in_memory(Plugins::new(Vec::new(), Vec::new()));
        let (ix, path) = opened(&ide, &app);
        ide.update(|ide| {
            let ticket = ide.begin_selection();
            let request = WorkspaceRequest::Bound {
                owner: ide.projects()[ix].chat_project(),
                binding: Box::new(in_checkout("t", &path, &checkout, 1)),
            };
            let resolved = ide.resolve_now(request).unwrap();
            ide.show_original(ix).unwrap();
            assert!(ide.commit_selection(ticket, &resolved).is_err());
            assert_eq!(ide.selected_thread(), None);
            let fresh = ide.begin_selection();
            ide.commit_selection(fresh, &resolved).unwrap();
            assert_eq!(ide.selected_thread(), Some("t"));
            assert!(ide.take_chat_selection().is_none());
        });
    }

    #[test]
    fn an_unavailable_revision_invalidates_the_previously_resolved_workspace() {
        let scratch = Scratch::new("stale");
        let (app, checkout) = repository(&scratch);
        let ide = Ide::in_memory(Plugins::new(Vec::new(), Vec::new()));
        let (ix, path) = opened(&ide, &app);
        let owner = ide.read().projects()[ix].chat_project();
        let ready = in_checkout("t", &path, &checkout, 1);
        let saved = ide
            .update(|ide| {
                ide.resolve_now(WorkspaceRequest::Bound {
                    owner,
                    binding: Box::new(ready.clone()),
                })
            })
            .unwrap();
        let gone = ThreadBinding {
            revision: 2,
            state: BindingState::Unavailable("missing".into()),
            ..ready
        };
        assert!(ide.update(|ide| ide.thread_handle(ix, &gone)).is_err());
        assert!(
            ide.update(|ide| ide.present(&saved)).is_err(),
            "presented obsolete ready revision"
        );
    }
}
