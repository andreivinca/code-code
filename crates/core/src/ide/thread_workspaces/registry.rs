//! The workspaces a project's threads work in besides its original, and which thread
//! works in which. A workspace is kept once per place it opens (a checkout, a thread's
//! own model, a remote copy), whatever number of threads work there, for as long as its
//! project is open: a thread moving elsewhere leaves it, with its edits and processes,
//! for the thread to come back to. Which thread works where is what the chat's host
//! said last, at the revision it said it: an older word never undoes a newer one.

use std::collections::HashMap;
use std::path::PathBuf;
use std::rc::Rc;

use super::ThreadBinding;
use crate::events::{FrontendId, WorkspaceId};
use crate::handle::WorkspaceHandle;
use crate::plugin::remote::{RemoteWorkspace, ThreadTarget};
use crate::runtime::Model;
use crate::workspace::Workspace;

/// Which of a project's workspaces a thread works in.
#[derive(Clone, Debug, Eq, Hash, PartialEq)]
pub enum WorkspaceKey {
    /// The project's original workspace, which every thread that chose it shares.
    Original,
    /// The project's counterpart in a checkout, by its canonical path: every thread
    /// working in that checkout shares it.
    Checkout(PathBuf),
    /// A model the project's plugin made for one thread alone, by the thread's id.
    Instance(String),
    /// A workspace of a remote project's thread, a copy of the one its machine opened,
    /// by where it is there: every thread working there shares it.
    Remote(RemoteDestination),
}

/// Where a remote project's thread works on its machine, as its binding tells.
#[derive(Clone, Debug, Eq, Hash, PartialEq)]
pub enum RemoteDestination {
    /// A Git checkout there, by its folder.
    Checkout(PathBuf),
    /// A model the project's plugin made there for one thread alone, by the thread's id.
    Instance(String),
}

impl WorkspaceKey {
    /// Which of its project's workspaces it is, for people.
    pub fn label(&self) -> String {
        match self {
            WorkspaceKey::Original => "the project".to_string(),
            WorkspaceKey::Checkout(path) | WorkspaceKey::Remote(RemoteDestination::Checkout(path)) => format!("the checkout at {}", path.display()),
            WorkspaceKey::Instance(thread) | WorkspaceKey::Remote(RemoteDestination::Instance(thread)) => format!("thread {thread}'s own"),
        }
    }
}

/// A workspace of a project besides its original, a child of the project.
pub(crate) enum OwnWorkspace {
    /// In this process: the project is this machine's.
    Here(Model<Workspace>),
    /// On the machine of the remote project, copied here.
    Remote(Rc<dyn RemoteWorkspace>),
}

impl OwnWorkspace {
    /// The workspace, when it runs in this process.
    pub(crate) fn here(&self) -> Option<&Model<Workspace>> {
        match self {
            OwnWorkspace::Here(workspace) => Some(workspace),
            OwnWorkspace::Remote(_) => None,
        }
    }

    /// The workspace, when it runs on the machine of a remote project.
    pub(crate) fn remote(&self) -> Option<&Rc<dyn RemoteWorkspace>> {
        match self {
            OwnWorkspace::Here(_) => None,
            OwnWorkspace::Remote(remote) => Some(remote),
        }
    }

    /// The workspace as `frontend` holds it.
    pub(crate) fn handle(&self, frontend: FrontendId) -> WorkspaceHandle {
        match self {
            OwnWorkspace::Here(workspace) => WorkspaceHandle::Local { workspace: workspace.clone(), frontend },
            OwnWorkspace::Remote(remote) => WorkspaceHandle::Remote(remote.clone()),
        }
    }

    pub(crate) fn id(&self) -> WorkspaceId {
        match self {
            OwnWorkspace::Here(workspace) => workspace.read().id(),
            OwnWorkspace::Remote(remote) => remote.id(),
        }
    }
}

/// Where a thread works, as its binding said.
struct Assignment {
    key: WorkspaceKey,
    binding: ThreadBinding,
}

/// A project's workspaces besides its original, and the threads working in each.
#[derive(Default)]
pub(crate) struct WorkspaceRegistry {
    assignments: HashMap<String, Assignment>,
    children: HashMap<WorkspaceKey, OwnWorkspace>,
    /// The newest revision of where each thread works heard of, also while it could
    /// not be opened (its worktree not made yet, or gone).
    observed: HashMap<String, u64>,
}

impl WorkspaceRegistry {
    /// Fail when `binding` is older than what was heard of its thread, or says another
    /// place at the same revision.
    pub(crate) fn check_assignment(&self, key: &WorkspaceKey, binding: &ThreadBinding) -> anyhow::Result<()> {
        self.check_revision(binding)?;
        if let Some(previous) = self.assignments.get(&binding.thread) {
            let same_revision = binding.revision == previous.binding.revision;
            anyhow::ensure!(!same_revision || *key == previous.key, "Thread {} was said to work in two places at once", binding.thread);
        }
        Ok(())
    }

    /// Fail when `binding` is older than what was heard of its thread.
    pub(crate) fn check_revision(&self, binding: &ThreadBinding) -> anyhow::Result<()> {
        let newest = self.observed.get(&binding.thread).copied().unwrap_or_default();
        anyhow::ensure!(binding.revision >= newest, "Thread {}'s workspace changed since: this is where it worked before", binding.thread);
        Ok(())
    }

    /// Remember that the thread of `binding` works at its revision, wherever it can be
    /// opened or not.
    pub(crate) fn observe(&mut self, binding: &ThreadBinding) {
        let newest = self.observed.entry(binding.thread.clone()).or_default();
        if binding.revision > *newest {
            *newest = binding.revision;
            if let Some(previous) = self.assignments.get(&binding.thread) {
                self.retarget(&previous.key);
            }
        }
    }

    /// The thread of `binding` works in the workspace `key`, which is the original or
    /// one kept here.
    pub(crate) fn bind(&mut self, key: WorkspaceKey, binding: ThreadBinding) -> anyhow::Result<()> {
        self.check_assignment(&key, &binding)?;
        anyhow::ensure!(key == WorkspaceKey::Original || self.children.contains_key(&key), "Thread {}'s workspace is not open", binding.thread);
        self.observe(&binding);
        let left = self.assignments.insert(binding.thread.clone(), Assignment { key: key.clone(), binding }).map(|assignment| assignment.key);
        self.retarget(&key);
        if let Some(left) = left.filter(|left| *left != key) {
            self.retarget(&left);
        }
        Ok(())
    }

    /// Have the copy kept as `key` of a remote project's thread's workspace attach as
    /// one of the threads working there now, the newest heard of; as none when none
    /// does.
    fn retarget(&self, key: &WorkspaceKey) {
        let Some(remote) = self.children.get(key).and_then(OwnWorkspace::remote) else {
            return;
        };
        let newest = self.assignments.values().filter(|assignment| assignment.key == *key && self.check_revision(&assignment.binding).is_ok()).max_by_key(|assignment| assignment.binding.revision);
        remote.retarget(newest.map(|assignment| ThreadTarget { thread: assignment.binding.thread.clone(), revision: assignment.binding.revision }));
    }

    /// The workspace kept as `key`.
    pub(crate) fn child(&self, key: &WorkspaceKey) -> Option<&OwnWorkspace> {
        self.children.get(key)
    }

    /// Keep `workspace` as `key`; the one kept before as `key`, if any, stays.
    pub(crate) fn insert_child(&mut self, key: WorkspaceKey, workspace: OwnWorkspace) -> &OwnWorkspace {
        self.children.entry(key).or_insert(workspace)
    }

    /// The threads working in the workspace `key`, as heard last.
    pub(crate) fn threads_in<'a>(&'a self, key: &'a WorkspaceKey) -> impl Iterator<Item = &'a str> {
        self.assignments.iter().filter(move |(_, assignment)| assignment.key == *key).map(|(thread, _)| thread.as_str())
    }

    /// Stop keeping the workspace `key`, and that its threads work there: it is found
    /// again for each when asked for.
    pub(crate) fn remove_child(&mut self, key: &WorkspaceKey) {
        self.children.remove(key);
        self.assignments.retain(|_, assignment| assignment.key != *key);
    }

    /// The bindings of the threads working in a model of their own.
    pub(crate) fn instances(&self) -> impl Iterator<Item = &ThreadBinding> {
        self.assignments.values().filter(|assignment| matches!(assignment.key, WorkspaceKey::Instance(_))).map(|assignment| &assignment.binding)
    }

    /// Stop keeping the workspaces of the models made for one thread alone.
    pub(crate) fn take_instances(&mut self) -> impl Iterator<Item = OwnWorkspace> {
        self.children.extract_if(|key, _| matches!(key, WorkspaceKey::Instance(_))).map(|(_, workspace)| workspace)
    }

    /// Where the thread `thread` works, as heard last, with its binding.
    pub(crate) fn assignment(&self, thread: &str) -> Option<(&WorkspaceKey, &ThreadBinding)> {
        let assignment = self.assignments.get(thread)?;
        self.check_revision(&assignment.binding).ok()?;
        Some((&assignment.key, &assignment.binding))
    }

    /// Every workspace kept, once each.
    pub(crate) fn children(&self) -> impl Iterator<Item = (&WorkspaceKey, &OwnWorkspace)> {
        self.children.iter()
    }

    /// The key of the workspace `id`, when it is kept here.
    pub(crate) fn key_of(&self, id: WorkspaceId) -> Option<&WorkspaceKey> {
        self.children.iter().find(|(_, workspace)| workspace.id() == id).map(|(key, _)| key)
    }

    /// The thread working in a checkout of its own that holds `path`, among those heard of.
    pub(crate) fn thread_in_checkout(&self, path: &std::path::Path) -> Option<&str> {
        self.assignments
            .values()
            .filter(|assignment| self.check_revision(&assignment.binding).is_ok())
            .find(|assignment| assignment.binding.checkout.as_ref().is_some_and(|checkout| crate::paths::relative_to(path, &checkout.worktree).is_some()))
            .map(|assignment| assignment.binding.thread.as_str())
    }

    /// Whether a workspace is kept for the checkout at `path`.
    pub(crate) fn has_checkout(&self, path: &std::path::Path) -> bool {
        self.children.keys().any(|key| matches!(key, WorkspaceKey::Checkout(kept) if crate::paths::same_path(kept, path)))
    }

    /// Whether no workspace is kept besides the original.
    pub(crate) fn is_empty(&self) -> bool {
        self.children.is_empty()
    }
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use super::{OwnWorkspace, RemoteDestination, WorkspaceKey, WorkspaceRegistry};
    use crate::ide::{BindingState, ThreadBinding};
    use crate::plugin::Provisioning;
    use crate::testing::RemoteStub;

    /// The thread `copy` was told to attach as last, and at which revision of it.
    fn last(copy: &RemoteStub) -> Option<(String, u64)> {
        copy.last_target().flatten().map(|target| (target.thread, target.revision))
    }

    fn binding(thread: &str, revision: u64) -> ThreadBinding {
        ThreadBinding {
            thread: thread.into(),
            project: PathBuf::from("/p"),
            kind: "folder".into(),
            choice: String::new(),
            provisioning: Provisioning::ReuseOriginal,
            settings: None,
            label: None,
            cwd: PathBuf::from("/p"),
            checkout: None,
            state: BindingState::Ready,
            revision,
        }
    }

    #[test]
    fn an_older_word_on_where_a_thread_works_never_undoes_a_newer_one() {
        let mut registry = WorkspaceRegistry::default();
        registry.bind(WorkspaceKey::Original, binding("t", 2)).unwrap();
        assert!(registry.check_assignment(&WorkspaceKey::Original, &binding("t", 1)).is_err());
        assert!(registry.check_assignment(&WorkspaceKey::Instance("t".into()), &binding("t", 2)).is_err());
        assert!(registry.check_assignment(&WorkspaceKey::Original, &binding("t", 2)).is_ok());

        registry.observe(&binding("t", 4));
        assert!(registry.check_assignment(&WorkspaceKey::Original, &binding("t", 3)).is_err(), "a failure at 4 stays");
        assert!(registry.bind(WorkspaceKey::Checkout(PathBuf::from("/w")), binding("t", 4)).is_err(), "nothing is open there");
        assert!(registry.check_assignment(&WorkspaceKey::Original, &binding("other", 1)).is_ok());
    }

    #[test]
    fn a_remote_copy_attaches_as_the_newest_thread_still_working_where_it_opens() {
        let mut registry = WorkspaceRegistry::default();
        let one = WorkspaceKey::Remote(RemoteDestination::Checkout(PathBuf::from("/w/one")));
        let two = WorkspaceKey::Remote(RemoteDestination::Checkout(PathBuf::from("/w/two")));
        let (first, second) = (RemoteStub::new("machine"), RemoteStub::new("machine"));
        registry.insert_child(one.clone(), OwnWorkspace::Remote(first.clone()));
        registry.insert_child(two.clone(), OwnWorkspace::Remote(second.clone()));

        registry.bind(one.clone(), binding("t1", 1)).unwrap();
        registry.bind(one.clone(), binding("t2", 3)).unwrap();
        assert_eq!(last(&first), Some(("t2".into(), 3)));

        registry.bind(two.clone(), binding("t2", 4)).unwrap();
        assert_eq!(last(&first), Some(("t1".into(), 1)), "t1 still works there");
        assert_eq!(last(&second), Some(("t2".into(), 4)));

        registry.bind(two, binding("t1", 2)).unwrap();
        assert_eq!(first.last_target(), Some(None), "no thread works there");
        assert_eq!(last(&second), Some(("t2".into(), 4)), "t2 said where it works last");
    }
}
