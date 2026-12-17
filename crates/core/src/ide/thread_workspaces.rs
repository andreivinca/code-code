//! The workspaces chat threads work in. A thread of a project's chat is bound to one of
//! the project's workspaces, as its plugin offered when the thread was made: the original
//! project, shared by every thread that chose it; a Git checkout of the thread's own,
//! where the plugin opens the counterpart of the original; or a model the plugin makes for
//! the thread alone. A thread's own workspace is the project's child: it is loaded the
//! first time a frontend shows the thread or an agent works in it, never listed as a
//! project, and it lives as long as the project does, whichever thread is shown. A
//! remote project's threads work on its machine: a thread's own workspace there shows
//! here as a copy of its own, which that machine opens and checks.

use std::path::PathBuf;
use std::rc::Rc;

use super::Ide;
use crate::events::{FrontendId, WorkspaceId};
use crate::handle::WorkspaceHandle;
use crate::paths;
use crate::plugin::remote::RemoteWorkspace;
use crate::plugin::{Provisioning, ThreadContext, ThreadSettings};
use crate::runtime::Model;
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

/// A thread's own workspace, a project's child.
pub(super) struct ThreadEntry {
    pub(super) binding: ThreadBinding,
    pub(super) workspace: OwnWorkspace,
}

/// Where a thread's own workspace runs.
pub(super) enum OwnWorkspace {
    /// In this process: the thread's project is this machine's.
    Here(Model<Workspace>),
    /// On the machine of the thread's remote project, copied here.
    Remote(Rc<dyn RemoteWorkspace>),
}

impl ThreadEntry {
    /// The workspace, when it runs in this process.
    pub(super) fn here(&self) -> Option<&Model<Workspace>> {
        match &self.workspace {
            OwnWorkspace::Here(workspace) => Some(workspace),
            OwnWorkspace::Remote(_) => None,
        }
    }

    /// The workspace, when it runs on the machine of a remote project.
    pub(super) fn remote(&self) -> Option<&Rc<dyn RemoteWorkspace>> {
        match &self.workspace {
            OwnWorkspace::Here(_) => None,
            OwnWorkspace::Remote(remote) => Some(remote),
        }
    }

    /// The workspace as `frontend` holds it.
    pub(super) fn handle(&self, frontend: FrontendId) -> WorkspaceHandle {
        match &self.workspace {
            OwnWorkspace::Here(workspace) => WorkspaceHandle::Local { workspace: workspace.clone(), frontend },
            OwnWorkspace::Remote(remote) => WorkspaceHandle::Remote(remote.clone()),
        }
    }

    fn id(&self) -> WorkspaceId {
        match &self.workspace {
            OwnWorkspace::Here(workspace) => workspace.read().id(),
            OwnWorkspace::Remote(remote) => remote.id(),
        }
    }
}

impl Ide {
    /// The workspace the thread of `binding` works in, of the project at `ix`, which it
    /// must have been made for: the original's, else the thread's own, opened the first
    /// time. Nothing is shown.
    pub fn thread_workspace(&mut self, ix: usize, binding: &ThreadBinding) -> anyhow::Result<Model<Workspace>> {
        self.check_binding(ix, binding)?;
        let project = &self.projects[ix];
        if let Some(remote) = project.remote() {
            anyhow::bail!("{} runs on {}: its threads' workspaces open there", project.name, remote.location());
        }
        if binding.shares_original() {
            return self.loaded_workspace(ix);
        }
        if let Some(entry) = self.known_thread(ix, binding) {
            return entry.here().cloned().ok_or_else(|| anyhow::anyhow!("Thread {}'s workspace runs elsewhere", binding.thread));
        }
        let (opened, session) = match binding.provisioning {
            Provisioning::MappedCheckout => (self.open_checkout(ix, binding)?, Session::Checkout),
            Provisioning::NewInstance => {
                let context = ThreadContext { thread: binding.thread.clone(), choice: binding.choice.clone(), settings: binding.settings.clone() };
                let opened = self.plugins.open_thread(&binding.project, &binding.kind, &context)?;
                (opened, Session::Instance { thread: binding.thread.clone() })
            }
            Provisioning::ReuseOriginal => unreachable!("shares the original's, above"),
        };
        let workspace = self.new_workspace(Some(opened), session);
        self.projects[ix].threads.push(ThreadEntry { binding: binding.clone(), workspace: OwnWorkspace::Here(workspace.clone()) });
        self.changed();
        Ok(workspace)
    }

    /// The workspace the thread of `binding` works in, of the project at `ix`, as
    /// frontends hold it: [`Self::thread_workspace`]'s for a project of this machine;
    /// for a remote project, the project's own, else a copy of the thread's own, which
    /// its machine opens when the copy connects. Nothing is shown.
    pub fn thread_handle(&mut self, ix: usize, binding: &ThreadBinding) -> anyhow::Result<WorkspaceHandle> {
        self.check_binding(ix, binding)?;
        let Some(remote) = self.projects[ix].remote().cloned() else {
            let workspace = self.thread_workspace(ix, binding)?;
            return Ok(WorkspaceHandle::Local { workspace, frontend: self.frontend });
        };
        if binding.shares_original() {
            return Ok(WorkspaceHandle::Remote(remote));
        }
        let frontend = self.frontend;
        if let Some(entry) = self.known_thread(ix, binding) {
            return Ok(entry.handle(frontend));
        }
        let own = remote.thread_workspace(binding.thread.clone());
        self.projects[ix].threads.push(ThreadEntry { binding: binding.clone(), workspace: OwnWorkspace::Remote(own.clone()) });
        self.changed();
        Ok(WorkspaceHandle::Remote(own))
    }

    /// Fail unless the thread of `binding` was made for the project at `ix` and its
    /// workspace can be opened.
    fn check_binding(&self, ix: usize, binding: &ThreadBinding) -> anyhow::Result<()> {
        let project = self.projects.get(ix).ok_or_else(|| anyhow::anyhow!("No project {ix}"))?;
        anyhow::ensure!(
            paths::same_path(&project.path, &binding.project) && project.kind == binding.kind,
            "Thread {} was made for {}, not {}",
            binding.thread,
            binding.project.display(),
            project.path.display()
        );
        match &binding.state {
            BindingState::Ready => Ok(()),
            BindingState::Draft => anyhow::bail!("Thread {}'s worktree is made when its first message is sent", binding.thread),
            BindingState::Unavailable(reason) => anyhow::bail!("Thread {}'s workspace cannot be opened: {reason}", binding.thread),
        }
    }

    /// The thread of `binding`'s own workspace of the project at `ix`, when it is loaded,
    /// its label taken from `binding`.
    fn known_thread(&mut self, ix: usize, binding: &ThreadBinding) -> Option<&ThreadEntry> {
        let entry = self.projects[ix].threads.iter_mut().find(|entry| entry.binding.thread == binding.thread)?;
        entry.binding.label = binding.label.clone();
        Some(entry)
    }

    /// The counterpart of the project at `ix` in the checkout of `binding`, which must be
    /// a worktree of the project's repository holding it where the thread works; refused
    /// when it is listed as a project of its own, so that one file has one writer.
    fn open_checkout(&self, ix: usize, binding: &ThreadBinding) -> anyhow::Result<crate::project::Project> {
        let checkout = binding.checkout.as_ref().ok_or_else(|| anyhow::anyhow!("Thread {} has no checkout of its own", binding.thread))?;
        let mapped = super::worktrees::counterpart(&self.projects[ix].path, &checkout.worktree)?;
        anyhow::ensure!(
            paths::same_path(paths::folder_of(&mapped), &binding.cwd),
            "Thread {} works in {}, not in {}",
            binding.thread,
            binding.cwd.display(),
            paths::folder_of(&mapped).display()
        );
        if let Some(listed) = self.projects.iter().find(|project| !project.is_remote() && paths::same_path(&project.path, &mapped)) {
            anyhow::bail!("{} is open as a project of its own ({}): close it to open it as thread {}'s", mapped.display(), listed.name, binding.thread);
        }
        self.plugins.open(&mapped, &binding.kind)
    }

    /// Show the project at `ix` with the workspace the thread of `binding` works in,
    /// opened the first time; remembered. Nothing changes when it cannot be opened.
    pub fn select_thread(&mut self, ix: usize, binding: &ThreadBinding) -> anyhow::Result<()> {
        let handle = self.thread_handle(ix, binding)?;
        self.activate(ix)?;
        self.selected_thread = Some(binding.thread.clone());
        self.remember_selection(ix);
        match handle {
            WorkspaceHandle::Local { workspace, .. } => workspace.update(|w| w.request_focus(Focus::Default)),
            WorkspaceHandle::Remote(remote) => remote.connect(),
        }
        self.changed();
        Ok(())
    }

    /// Show the project at `ix` with its original workspace, whichever thread's showed
    /// before; remembered.
    pub fn show_original(&mut self, ix: usize) -> anyhow::Result<()> {
        self.activate(ix)?;
        self.remember_selection(ix);
        Ok(())
    }

    /// Remember which thread's workspace the project at `ix` shows.
    fn remember_selection(&mut self, ix: usize) {
        let project = &self.projects[ix];
        let mut state = self.state.borrow_mut();
        if state.set_thread_selection(project.machine().as_deref(), &project.path, self.selected_thread.clone()) {
            state.save_or_report(&self.events);
        }
    }

    /// The thread whose workspace shows with the project shown; `None` while it shows its
    /// original workspace.
    pub fn selected_thread(&self) -> Option<&str> {
        self.selected_thread.as_deref()
    }

    /// The thread the project at `ix` showed last with its workspace, as the last
    /// session left it.
    pub fn saved_thread_selection(&self, ix: usize) -> Option<String> {
        let project = self.projects.get(ix)?;
        self.state.borrow().thread_selection(project.machine().as_deref(), &project.path)
    }

    /// The thread's own workspace of the project at `ix`, when it is loaded, as
    /// frontends hold it.
    pub fn loaded_thread_handle(&self, ix: usize, thread: &str) -> Option<WorkspaceHandle> {
        let entry = self.projects.get(ix)?.threads.iter().find(|entry| entry.binding.thread == thread)?;
        Some(entry.handle(self.frontend))
    }

    /// The binding of the thread whose own workspace of the project at `ix` is loaded.
    pub fn loaded_thread_binding(&self, ix: usize, thread: &str) -> Option<&ThreadBinding> {
        let entry = self.projects.get(ix)?.threads.iter().find(|entry| entry.binding.thread == thread)?;
        Some(&entry.binding)
    }

    /// The project a workspace of this engine belongs to, and the thread whose own
    /// workspace it is (`None` for the project's original).
    pub fn owner_of(&self, id: WorkspaceId) -> Option<(usize, Option<&str>)> {
        self.projects.iter().enumerate().find_map(|(ix, project)| {
            if project.handle(self.frontend).is_some_and(|handle| handle.id() == id) {
                return Some((ix, None));
            }
            let entry = project.threads.iter().find(|entry| entry.id() == id)?;
            Some((ix, Some(entry.binding.thread.as_str())))
        })
    }

    /// The handle of the workspace shown for the project at `ix`: the selected thread's
    /// own, when the project is the one shown and that thread's workspace is loaded.
    pub(super) fn shown_handle(&self, ix: usize) -> Option<WorkspaceHandle> {
        let own = self.selected_thread.as_deref().filter(|_| self.active == Some(ix)).and_then(|thread| self.loaded_thread_handle(ix, thread));
        own.or_else(|| self.projects[ix].handle(self.frontend))
    }
}

#[cfg(test)]
mod tests {
    use std::path::{Path, PathBuf};
    use std::process::Command as Git;

    use super::{BindingState, ThreadBinding, ThreadCheckout};
    use crate::events::FrontendId;
    use crate::ide::Ide;
    use crate::paths;
    use crate::plugin::fixture::{self, NotebookPlugin};
    use crate::plugin::{FOLDER_KIND, Plugins, Provisioning};
    use crate::runtime::Model;
    use crate::workspace::{Command, Workspace, WorkspaceState as _};

    /// A folder of its own for one test, removed when the test ends.
    struct Scratch(PathBuf);

    impl Scratch {
        fn new(name: &str) -> Self {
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

    fn git(dir: &Path, args: &[&str]) {
        let output = Git::new("git").arg("-C").arg(dir).args(["-c", "user.name=me", "-c", "user.email=me@here"]).args(args).output().unwrap();
        assert!(output.status.success(), "git {args:?}: {}", String::from_utf8_lossy(&output.stderr));
    }

    /// A repository on `main` whose folder `app` holds `lib.rs`, and a worktree of it
    /// on its own branch beside it, made as the chat's host makes a thread's.
    fn repository(scratch: &Scratch) -> (PathBuf, ThreadCheckout) {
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

    fn binding(thread: &str, project: &Path, kind: &str, provisioning: Provisioning, cwd: PathBuf) -> ThreadBinding {
        ThreadBinding { thread: thread.into(), project: project.to_path_buf(), kind: kind.into(), choice: String::new(), provisioning, settings: None, label: None, cwd, checkout: None, state: BindingState::Ready }
    }

    fn opened(ide: &Model<Ide>, path: &Path) -> (usize, PathBuf) {
        let ix = ide.update(|ide| ide.open_project(path.to_path_buf())).unwrap().index;
        (ix, ide.read().projects()[ix].path().to_path_buf())
    }

    fn id_of(workspace: &Model<Workspace>) -> crate::events::WorkspaceId {
        workspace.read().id()
    }

    /// Open `file` in `workspace` and change its text, unsaved.
    fn edit(workspace: &Model<Workspace>, file: &Path) {
        let frontend = FrontendId::next();
        workspace.update(|w| w.open_file(file, false));
        let id = workspace.read().docs().iter().find(|doc| doc.path == file).unwrap().id();
        drop(workspace.update(|w| w.apply(frontend, Command::SetDocumentText { id, text: "fn changed() {}\n".into() })));
        assert_eq!(workspace.read().dirty_count(), 1);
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
        assert_eq!(ide.read().owner_of(id_of(&own)), Some((ix, Some("t1"))));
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
}
