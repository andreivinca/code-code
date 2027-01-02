//! The tests other machines send here to be run: their projects' files become copies on this
//! disk, each listed as a project of its own, where their tests run in the machine's queue. And
//! deleting the copies that test machines keep of this one's.

use std::path::{Component, Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use smol::channel::{Receiver, unbounded};

use super::{Ide, ProjectEntry};
use crate::events::Event;
use crate::install::tool_dir;
use crate::paths;
use crate::plugin::remote::{Caller, SentTests, TestsHeard, TestsOf};
use crate::runtime::{self, Model};
use crate::sent_files::{FileList, Offer, TestCopies, copy_key};
use crate::workspace::{ForAnother, Workspace};

/// code-code's folder for the copies, in the user's local app data.
const COPIES_DIR: &str = "test-copies";

/// How often deleting a copy is tried, and the time between: what ran in it may take a moment
/// to end.
const DELETE_TRIES: usize = 5;
const DELETE_AGAIN_AFTER: Duration = Duration::from_secs(1);

/// The copies this machine keeps of other machines' projects.
pub(super) fn own_copies() -> Arc<TestCopies> {
    Arc::new(TestCopies::new(tool_dir(COPIES_DIR).unwrap_or_else(|| std::env::temp_dir().join("code-code").join(COPIES_DIR))))
}

impl Ide {
    /// Keep the copies of other machines' projects in the folder `dir` from now on, for tests.
    pub fn keep_test_copies_in(&mut self, dir: PathBuf) {
        self.test_copies = Arc::new(TestCopies::new(dir));
    }

    /// Take the offer of the files `list` lists, sent to have tests run on them: what keeps
    /// them, and the hashes of those this machine lacks. Refused unless it is a test machine.
    pub async fn take_test_files(ide: &Model<Ide>, list: FileList) -> anyhow::Result<(Offer, Vec<String>)> {
        let copies = {
            let ide = ide.read();
            anyhow::ensure!(ide.is_test_machine(None) == Some(true), "This machine runs no tests for others: use it as a test machine first");
            ide.test_copies.clone()
        };
        runtime::background(move || copies.offer(list)).await
    }

    /// Run `tests`, sent by `caller`, on the files of `offer`: what is heard of them. They stop
    /// once it is dropped.
    pub async fn run_sent_tests(ide: &Model<Ide>, offer: Arc<Offer>, caller: &Caller, tests: SentTests) -> anyhow::Result<Receiver<TestsHeard>> {
        let SentTests { root, project, kind, branch, command } = tests;
        anyhow::ensure!(Path::new(&project).components().all(|name| matches!(name, Component::Normal(_))), "{project} is not in the files sent");
        let (key, name) = (copy_key(caller.key(), &root), top_name(&root).to_string());
        let folder = ide.read().test_copies.folder(&key, &name);
        let copy = move || offer.copy_to(&key, &name);
        let copy = match folder.join(&project).exists() {
            true => copy,
            false => {
                let copied = copy.clone();
                runtime::background(copied).await?;
                copy
            }
        };
        let folder = paths::canonical_or_normalized(&folder);
        let of = TestsOf { computer: caller.computer.clone(), root, branch };
        let workspace = ide.update(|ide| ide.test_copy(&folder.join(project), &kind, of))?;
        let (heard, hears) = unbounded();
        workspace.update(|workspace| workspace.run_sent_tests(&command, ForAnother { copy: Box::new(copy), root: folder, heard }))?;
        Ok(hears)
    }

    /// The workspace of the project at `path`, of `kind`, which is a copy of one of `of`:
    /// listed from now on when it is not yet.
    fn test_copy(&mut self, path: &Path, kind: &str, of: TestsOf) -> anyhow::Result<Model<Workspace>> {
        if let Some(ix) = self.index_here(path) {
            if self.projects[ix].tests_of.as_ref() != Some(&of) {
                self.projects[ix].run_tests_of(of);
                self.persist();
                self.changed();
            }
            return self.loaded_workspace(ix);
        }
        let opened = self.plugins.open(path, kind)?;
        let mut project = ProjectEntry::new(opened.path().to_path_buf(), opened.kind(), false);
        project.run_tests_of(of);
        self.projects.push(project);
        let ix = self.projects.len() - 1;
        self.attach(ix, opened);
        self.persist();
        self.changed();
        self.install_missing_tools();
        self.loaded_workspace(ix)
    }

    /// The project at `path`, a copy of another machine's, was closed: its files go, unless
    /// another one of the same copy is listed.
    pub(super) fn delete_test_copy(&self, path: &Path) {
        let Some(key) = self.test_copies.key_of(path) else {
            return;
        };
        if self.lists_copy(&key) {
            return;
        }
        let (ide, copies, events) = (self.this.clone(), self.test_copies.clone(), self.events.clone());
        runtime::spawn(async move {
            for tries_left in (0..DELETE_TRIES).rev() {
                // Tests may have been sent for it again meanwhile.
                if ide.read_with(|ide| ide.lists_copy(&key)).unwrap_or(false) {
                    return;
                }
                let (copies, key) = (copies.clone(), key.clone());
                match runtime::background(move || copies.delete(&key)).await {
                    Ok(()) => return,
                    Err(_) if tries_left > 0 => runtime::sleep(DELETE_AGAIN_AFTER).await,
                    Err(error) => events.emit(Event::Error { workspace: None, title: "A test copy was not deleted".to_string(), message: format!("{error:#}") }),
                }
            }
        })
        .detach();
    }

    /// Whether a project of the copy `key` is listed.
    fn lists_copy(&self, key: &str) -> bool {
        self.projects.iter().any(|project| !project.is_remote() && self.test_copies.key_of(&project.path).as_deref() == Some(key))
    }

    /// Have the test machine `machine` delete the copy it keeps in its folder `root`: the
    /// projects it lists of it close there. Nothing when they were closed already.
    pub async fn delete_copy_on(ide: &Model<Ide>, machine: &str, root: &str) -> anyhow::Result<()> {
        let reaching = ide.read().reach(machine);
        reaching.await?;
        let closing = ide.update(|ide| {
            let of_copy = |project: &ProjectEntry| project.is_on(Some(machine)) && project.tests_of.is_some() && project.path.to_string_lossy().starts_with(root);
            let listed: Vec<usize> = (0..ide.projects.len()).filter(|ix| of_copy(&ide.projects[*ix])).collect();
            listed.into_iter().map(|ix| ide.close_project(ix, true)).collect::<Vec<_>>()
        });
        for closed in closing {
            closed.await?;
        }
        Ok(())
    }
}

/// The name of the folder `root`, as the machine it is on spells its path.
fn top_name(root: &str) -> &str {
    let name = root.trim_end_matches(['/', '\\']).rsplit(['/', '\\']).next().unwrap_or_default();
    match name.is_empty() || name.contains(':') {
        true => "files",
        false => name,
    }
}

#[cfg(test)]
mod tests {
    use super::{TestsOf, top_name};
    use crate::ide::Ide;
    use crate::plugin::{FOLDER_KIND, Plugins};
    use crate::state::{AppState, SavedProject};
    use crate::testing::Scratch;

    /// A copy listed when code-code ended is one when it starts again, and says so to those who
    /// see this machine.
    #[test]
    fn a_copy_stays_one_after_a_restart() {
        let scratch = Scratch::new("copy-restored");
        let of = TestsOf { computer: "me@laptop".into(), root: "/src/shop".into(), branch: "main".into() };
        let project = SavedProject { path: scratch.0.clone(), kind: FOLDER_KIND.into(), remote: None, tests_of: Some(of.clone()) };
        let mut state = AppState::first();
        state.projects.push(project);
        let saved = serde_json::to_string(&state).unwrap();
        let ide = Ide::in_memory_from(Plugins::new(Vec::new(), Vec::new()), serde_json::from_str(&saved).unwrap());
        ide.update(|ide| ide.activate(0)).unwrap();
        let ide = ide.read();
        let info = ide.projects()[0].info();
        assert_eq!((info.detail.as_str(), info.tests_of), ("main", Some(of)));
        assert_eq!(ide.chat_shown(), None);
    }

    #[test]
    fn a_copy_is_called_as_the_folder_it_is_of() {
        assert_eq!(top_name("/home/me/shop"), "shop");
        assert_eq!(top_name(r"C:\src\shop\"), "shop");
        assert_eq!(top_name("/"), "files");
        assert_eq!(top_name(r"C:\"), "files");
    }
}
