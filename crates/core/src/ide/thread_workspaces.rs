//! The workspaces chat threads work in. A thread of a project's chat is bound to one of
//! the project's workspaces, as its plugin offered when the thread was made: the original
//! project, shared by every thread that chose it; a Git checkout of the thread's own,
//! where the plugin opens the counterpart of the original; or a model the plugin makes for
//! the thread alone. A thread's own workspace is the project's child: it is loaded the
//! first time a frontend shows the thread or an agent works in it, never listed as a
//! project, and it lives as long as the project does, whichever thread is shown, unless
//! the threads working in it are closed ([`Ide::close_thread_workspace`]). A
//! remote project's threads work on its machine: a thread's own workspace there shows
//! here as a copy of its own, which that machine opens and checks.

mod registry;

use std::path::{Path, PathBuf};

pub use registry::{RemoteDestination, WorkspaceKey};
pub(super) use registry::{OwnWorkspace, WorkspaceRegistry};

use super::{Ide, ProjectRef};
use crate::events::WorkspaceId;
use crate::handle::WorkspaceHandle;
use crate::machine_name::label;
use crate::paths;
use crate::plugin::remote::{RemoteWorkspace, ThreadTarget};
use crate::plugin::{Provisioning, ThreadContext, ThreadSettings};
use crate::project::Project;
use crate::runtime::{self, Model};
use crate::workspace::{Session, Workspace};

/// What the chat's host keeps of a thread bound to a project's workspace, in the
/// engine's words: what its frontends and agents need to open the workspace it works in.
#[derive(Clone, Debug, PartialEq)]
pub struct ThreadBinding {
    /// The thread, as the chat's host knows it.
    pub thread: String,
    /// The project it was made for: the original's path, a project file or a folder.
    pub project: PathBuf,
    /// The kind that project was then: its plugin's, or `folder`. It may be of another
    /// since, once a plugin knows its folder.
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
    pub owner: ProjectRef,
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
    Original(ProjectRef),
    /// The workspace the thread of `binding`, made for the project `owner`, works in.
    Bound { owner: ProjectRef, binding: Box<ThreadBinding> },
}

/// A request checked, its checkout inspected, ready to be installed on the engine's
/// thread ([`Ide::resolve_prepared`]).
struct PreparedTarget {
    owner: ProjectRef,
    /// Which opening of the project it was prepared for.
    generation: u64,
    key: WorkspaceKey,
    binding: Option<ThreadBinding>,
    /// Whether the thread's workspace was open when it was asked for.
    was_open: bool,
}

/// A request checked on the engine's thread; what is left to read off it.
struct Plan {
    owner: ProjectRef,
    generation: u64,
    binding: Option<ThreadBinding>,
    /// Whether the thread's workspace is open already.
    is_open: bool,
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

impl Ide {
    /// The workspace `request` asks for, loaded or opened if need be, nothing shown: its
    /// project is found by what it is, the thread's binding checked against what the
    /// project's workspaces were said before, a checkout inspected off the engine's
    /// thread, then all checked again as it is installed.
    pub async fn resolve_workspace(ide: &Model<Ide>, request: WorkspaceRequest) -> anyhow::Result<ResolvedWorkspace> {
        let Plan { owner, generation, binding, is_open, inspect } = ide.update(|ide| ide.plan(request))?;
        let key = runtime::background(move || inspect.key()).await?;
        ide.update(|ide| ide.resolve_prepared(PreparedTarget { owner, generation, key, binding, was_open: is_open }))
    }

    /// The workspace the thread of `binding` works in, of the project of this machine it
    /// was made for, as [`Self::resolve_workspace`] finds it.
    pub async fn thread_workspace(ide: &Model<Ide>, binding: ThreadBinding) -> anyhow::Result<Model<Workspace>> {
        let owner = ProjectRef { path: binding.project.clone(), machine: None };
        let resolved = Self::resolve_workspace(ide, WorkspaceRequest::Bound { owner, binding: Box::new(binding) }).await?;
        match resolved.handle {
            WorkspaceHandle::Local { workspace, .. } => Ok(workspace),
            WorkspaceHandle::Remote(remote) => anyhow::bail!("This workspace runs on {}", label(&remote.location())),
        }
    }

    /// Install `prepared`: when its project is still the one it was prepared for and the
    /// thread's binding is still the newest heard of, the workspace it names, opened the
    /// first time, then kept as long as the project is open. One that was open when it was
    /// asked for and closed since stays closed. Nothing is shown.
    fn resolve_prepared(&mut self, prepared: PreparedTarget) -> anyhow::Result<ResolvedWorkspace> {
        let PreparedTarget { owner, generation, key, binding, was_open } = prepared;
        let ix = self.index_of(&owner)?;
        anyhow::ensure!(self.projects[ix].generation == generation, "{} was closed meanwhile", owner.path.display());
        let Some(binding) = binding else {
            let handle = self.original_handle(ix)?;
            return Ok(ResolvedWorkspace { owner, thread: None, revision: None, key: WorkspaceKey::Original, handle });
        };
        let registry = &self.projects[ix].registry;
        registry.check_assignment(&key, &binding)?;
        anyhow::ensure!(!was_open || registry.assignment(&binding.thread).is_some(), "Thread {}'s workspace was closed meanwhile", binding.thread);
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

    /// Record the host's revision even when its destination cannot be opened.
    pub fn observe_binding(&mut self, owner: &ProjectRef, binding: &ThreadBinding) -> anyhow::Result<usize> {
        let ix = self.index_of(owner)?;
        let project = &mut self.projects[ix];
        anyhow::ensure!(
            paths::same_path(&project.path, &binding.project),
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
                let ix = self.index_of(&owner)?;
                let generation = self.projects[ix].generation;
                return Ok(Plan { owner, generation, binding: None, is_open: false, inspect: Inspect::Known(WorkspaceKey::Original) });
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
        let is_open = project.registry.assignment(&binding.thread).is_some();
        Ok(Plan { owner, generation, binding: Some(binding), is_open, inspect })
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
                let workspace = remote.thread_workspace(target);
                self.keep_until_over(&*workspace);
                Ok(OwnWorkspace::Remote(workspace))
            }
            WorkspaceKey::Instance(thread) => {
                let opened = self.open_instance(binding)?;
                Ok(self.instance_workspace(thread.clone(), opened))
            }
            WorkspaceKey::Checkout(mapped) => {
                if let Some(listed) = self.index_here(mapped) {
                    let listed = &self.projects[listed].name;
                    anyhow::bail!("{} is open as a project of its own ({listed}): close it to open it as thread {}'s", mapped.display(), binding.thread);
                }
                let opened = self.plugins.open(mapped, &binding.kind)?;
                Ok(OwnWorkspace::Here(self.new_workspace(Some(opened), Session::Checkout { of: self.projects[ix].path.clone() })))
            }
        }
    }

    /// Have `workspace`, a thread's on another machine, leave its project here once that
    /// machine closed it for good: the project shows its original in its place, and the
    /// thread's opens again when asked for.
    fn keep_until_over(&self, workspace: &dyn RemoteWorkspace) {
        let (id, over, this) = (workspace.id(), workspace.over(), self.this.clone());
        runtime::spawn(async move {
            let _ = over.recv().await;
            let _ = this.update(|ide| ide.forget_child(id));
        })
        .detach();
    }

    /// Stop keeping the thread's workspace `id`, which ended.
    fn forget_child(&mut self, id: WorkspaceId) {
        if let Some((ix, key)) = self.owner_of(id) {
            self.projects[ix].registry.remove_child(&key);
            self.persist();
            self.changed();
        }
    }

    /// The model the project's plugin makes for the thread of `binding` alone.
    fn open_instance(&self, binding: &ThreadBinding) -> anyhow::Result<Project> {
        let context = ThreadContext { thread: binding.thread.clone(), choice: binding.choice.clone(), settings: binding.settings.clone() };
        self.plugins.open_thread(&binding.project, &binding.kind, &context)
    }

    /// The workspace of `opened`, the model of its own `thread` works in.
    fn instance_workspace(&self, thread: String, opened: Project) -> OwnWorkspace {
        OwnWorkspace::Here(self.new_workspace(Some(opened), Session::Instance { thread }))
    }

    /// Open the project of this machine at `ix` again, as its path describes it now: its
    /// original workspace, and those of the threads working in a model of their own. A
    /// thread's checkout has files of its own, so it stays as it is. Nothing closes when
    /// one of them cannot be opened.
    pub(super) fn open_again(&mut self, ix: usize) -> anyhow::Result<()> {
        let project = &self.projects[ix];
        let original = self.plugins.open(&project.path, &project.kind)?;
        let instances = project.registry.instances().map(|binding| Ok((binding.thread.clone(), self.open_instance(binding)?))).collect::<anyhow::Result<Vec<_>>>()?;
        for workspace in self.projects[ix].take_opened_from_path() {
            workspace.update(Workspace::shutdown);
        }
        self.attach(ix, original);
        for (thread, opened) in instances {
            let workspace = self.instance_workspace(thread.clone(), opened);
            self.projects[ix].registry.insert_child(WorkspaceKey::Instance(thread), workspace);
        }
        Ok(())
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
        let ix = self.index_of(&resolved.owner)?;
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
}

#[cfg(test)]
pub(super) mod tests {
    use std::path::{Path, PathBuf};

    use super::{BindingState, ResolvedWorkspace, ThreadBinding, ThreadCheckout, WorkspaceKey, WorkspaceRequest};
    use crate::events::FrontendId;
    use crate::handle::WorkspaceHandle;
    use crate::ide::{ChatSelection, Ide};
    use crate::paths;
    use crate::plugin::fixture::{self, NotebookPlugin};
    use crate::plugin::{FOLDER_KIND, Plugins, Provisioning};
    use crate::runtime::{self, Model};
    use crate::state::{Panel, TestCommandChange};
    use crate::testing::{Scratch, git};
    use crate::workspace::{Command, Workspace, WorkspaceState as _};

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

    /// The workspace of this machine the thread of `binding` works in, once found.
    pub(in crate::ide) fn own_workspace(ide: &Model<Ide>, binding: &ThreadBinding) -> anyhow::Result<Model<Workspace>> {
        runtime::block_on(Ide::thread_workspace(ide, binding.clone()))
    }

    /// What the thread of `binding` works in, of the project at `ix`, once found.
    fn resolved(ide: &Model<Ide>, ix: usize, binding: &ThreadBinding) -> anyhow::Result<ResolvedWorkspace> {
        let owner = ide.read().projects()[ix].reference();
        runtime::block_on(Ide::resolve_workspace(ide, WorkspaceRequest::Bound { owner, binding: Box::new(binding.clone()) }))
    }

    /// Show the project at `ix` with the workspace the thread of `binding` works in.
    fn show(ide: &Model<Ide>, ix: usize, binding: &ThreadBinding) {
        let resolved = resolved(ide, ix, binding).unwrap();
        ide.update(|ide| ide.present(&resolved)).unwrap();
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

        show(&ide, ix, &t1);
        let own = own_workspace(&ide, &t1).unwrap();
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
        show(&ide, ix, &t1);
        assert_eq!(ide.read().current().unwrap().id(), id_of(&own));
        assert_eq!(own.read().dirty_count(), 1);
        assert_eq!(original.read().dirty_count(), 0);
        assert_eq!(ide.read().saved_thread_selection(ix).as_deref(), Some("t1"));
        assert_eq!(ide.read().loaded().len(), 2);
        let change = TestCommandChange::Choose { command: "make test".into(), replaces: None };
        ide.update(|ide| ide.change_test_commands(id_of(&own), change)).unwrap();
        assert_eq!(original.read().test_command().as_deref(), Some("make test"), "the project's workspaces test it alike");

        let refused = ide.update(|ide| ide.close_local_project(ix, false)).unwrap_err();
        assert!(format!("{refused:#}").contains("lib.rs"), "{refused:#}");
        assert!(ide.update(|ide| ide.switch_project_worktree(ix, &checkout.worktree)).is_err());
    }

    #[test]
    fn a_checkout_that_is_not_the_projects_worktree_or_is_listed_is_not_opened() {
        let scratch = Scratch::new("refused");
        let (app, checkout) = repository(&scratch);
        let ide = Ide::in_memory(Plugins::new(Vec::new(), Vec::new()));
        let (_, path) = opened(&ide, &app);
        let elsewhere = scratch.0.join("elsewhere");
        std::fs::create_dir_all(elsewhere.join("app")).unwrap();
        let mut foreign = binding("t1", &path, FOLDER_KIND, Provisioning::MappedCheckout, elsewhere.join("app"));
        foreign.checkout = Some(ThreadCheckout { worktree: elsewhere.clone(), ..checkout.clone() });
        assert!(own_workspace(&ide, &foreign).is_err());

        let draft = ThreadBinding { state: BindingState::Draft, checkout: Some(checkout.clone()), ..foreign.clone() };
        assert!(own_workspace(&ide, &draft).is_err());
        let other = binding("t2", &scratch.0, FOLDER_KIND, Provisioning::ReuseOriginal, scratch.0.clone());
        assert!(own_workspace(&ide, &other).is_err());

        opened(&ide, &checkout.worktree.join("app"));
        let mut listed = binding("t3", &path, FOLDER_KIND, Provisioning::MappedCheckout, checkout.worktree.join("app"));
        listed.checkout = Some(checkout);
        let Err(error) = own_workspace(&ide, &listed) else {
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
        let one = own_workspace(&ide, &own("t1")).unwrap();
        let two = own_workspace(&ide, &own("t2")).unwrap();
        assert_eq!(own_workspace(&ide, &own("t1")).map(|w| id_of(&w)).unwrap(), id_of(&one));
        assert_eq!(own_workspace(&ide, &shared).map(|w| id_of(&w)).unwrap(), id_of(&original));
        let made_before_the_plugin = ThreadBinding { thread: "older".into(), kind: FOLDER_KIND.into(), ..shared };
        assert_eq!(own_workspace(&ide, &made_before_the_plugin).map(|w| id_of(&w)).unwrap(), id_of(&original));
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

        show(&ide, ix, &in_checkout("t", &path, &w1, 1));
        let first = own_workspace(&ide, &in_checkout("t", &path, &w1, 1)).unwrap();
        edit(&first, &w1.worktree.join("app").join("lib.rs"));

        let owner = ide.read().projects()[ix].reference();
        assert!(ide.read().presents(&owner, "t", 1));
        show(&ide, ix, &in_checkout("t", &path, &w2, 2));
        assert!(!ide.read().presents(&owner, "t", 1) && ide.read().presents(&owner, "t", 2), "the thread moved since");
        let second = ide.read().current().unwrap();
        assert!(paths::same_path(&second.read().project_info().unwrap().path, &w2.worktree.join("app")));
        assert_ne!(second.id(), id_of(&first));
        assert!(own_workspace(&ide, &in_checkout("t", &path, &w1, 1)).is_err(), "a late word of W1 was taken");
        assert_eq!(ide.read().current().unwrap().id(), second.id());

        let local = ThreadBinding { revision: 3, ..binding("t", &path, FOLDER_KIND, Provisioning::ReuseOriginal, app.clone()) };
        show(&ide, ix, &local);
        assert_eq!((ide.read().current().unwrap().id(), ide.read().selected_thread()), (id_of(&original), Some("t")));

        let back = resolved(&ide, ix, &in_checkout("t", &path, &w1, 4)).unwrap();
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
        let (_, path) = opened(&ide, &app);

        let first = own_workspace(&ide, &in_checkout("t1", &path, &checkout, 1)).unwrap();
        let second = own_workspace(&ide, &in_checkout("t2", &path, &checkout, 1)).unwrap();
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
        let own = own_workspace(&ide, &in_checkout("t1", &path, &checkout, 1)).unwrap();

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
        ide.update(|ide| ide.show_original(ix)).unwrap();

        let resolved = resolved(&ide, ix, &in_checkout("t1", &path, &checkout, 1)).unwrap();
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
        let ticket = ide.update(|ide| ide.begin_selection());
        let resolved = resolved(&ide, ix, &in_checkout("t", &path, &checkout, 1)).unwrap();
        ide.update(|ide| {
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
    fn a_projects_files_show_without_its_chat_which_resumes_when_shown_again() {
        let scratch = Scratch::new("files");
        let (app, checkout) = repository(&scratch);
        let ide = Ide::in_memory(Plugins::new(Vec::new(), Vec::new()));
        let (ix, path) = opened(&ide, &app);
        show(&ide, ix, &in_checkout("t", &path, &checkout, 1));
        ide.update(|ide| {
            ide.show_chat(Some(ix), None).unwrap();
            let mut others = Panel::visible(&ide.window(), false);
            others.retain(|panel| *panel != Panel::Chat);

            ide.show_files(ix).unwrap();
            assert_eq!((ide.active(), ide.chat_shown(), ide.selected_thread()), (Some(ix), None, None));
            assert_eq!(Panel::visible(&ide.window(), false), others, "the other panels stay as they are");

            ide.resume_chat(ix).unwrap();
            assert_eq!(ide.chat_shown(), Some(ix));
            assert_eq!(ide.take_chat_selection(), Some(ChatSelection::Resume(Some("t".into()))));
        });
    }

    #[test]
    fn a_chat_shown_again_keeps_the_thread_shown_meanwhile() {
        let scratch = Scratch::new("kept");
        let (app, checkout) = repository(&scratch);
        let ide = Ide::in_memory(Plugins::new(Vec::new(), Vec::new()));
        let (ix, path) = opened(&ide, &app);
        ide.update(|ide| ide.show_chat(None, None)).unwrap();
        show(&ide, ix, &in_checkout("t", &path, &checkout, 1));
        ide.update(|ide| {
            ide.take_chat_selection();
            ide.resume_chat(ix).unwrap();
            assert_eq!((ide.chat_shown(), ide.selected_thread()), (Some(ix), Some("t")));
            assert_eq!(ide.take_chat_selection(), None);
        });
    }

    #[test]
    fn an_unavailable_revision_invalidates_the_previously_resolved_workspace() {
        let scratch = Scratch::new("stale");
        let (app, checkout) = repository(&scratch);
        let ide = Ide::in_memory(Plugins::new(Vec::new(), Vec::new()));
        let (ix, path) = opened(&ide, &app);
        let ready = in_checkout("t", &path, &checkout, 1);
        let saved = resolved(&ide, ix, &ready).unwrap();
        let gone = ThreadBinding {
            revision: 2,
            state: BindingState::Unavailable("missing".into()),
            ..ready
        };
        assert!(resolved(&ide, ix, &gone).is_err());
        assert!(
            ide.update(|ide| ide.present(&saved)).is_err(),
            "presented obsolete ready revision"
        );
    }
}
