//! What the phone keeps of its chats, as the desktop keeps it of its own: for
//! the chat of each owner (the Lead, a project) of each folder of each machine,
//! its active threads (a dot each, in the chat's header and on the project's
//! row) and the thread it shows ([`KeptChats`]). Kept as JSON in the app's
//! folder, beside the machines.

use std::cell::RefCell;
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::rc::Rc;

use agent_chat_ui::active::{ActiveThread, ActiveThreads};
use agent_chat_ui::project_threads::ChatScope;
use anyhow::Result;
use code_code_core::kept_chats::{ChatOwner, KeptActiveThread, KeptChat, KeptChats};
use code_code_core::machine_name::is_within;
use code_code_core::paths::same_remote_folder;
use code_code_core::plugin::remote::RemoteProjectInfo;
use loft_protocol::{Project, ThreadId};
use serde::{Deserialize, Serialize};

use crate::kept;

/// The file the chats are kept in, in the app's folder.
const FILE: &str = "chats.json";

/// The chats, shared by the screens that show them and the rows that show their dots.
pub type SharedChats = Rc<RefCell<Chats>>;

/// Which chat of which machine: the Lead's, or a project's, of a folder there.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ChatKey {
    /// The machine's profile id.
    pub machine: String,
    /// The folder its agents work in.
    pub dir: String,
    /// Which threads of the folder it lists.
    pub scope: ChatScope,
    /// Whose chat it is, as the phone keeps it.
    owner: ChatOwner,
}

impl ChatKey {
    /// The chat of the Lead of `machine`, in its home folder `home`.
    pub fn lead(machine: &str, home: String) -> Self {
        Self { machine: machine.to_owned(), dir: home, scope: ChatScope::Lead, owner: ChatOwner::Lead }
    }

    /// The chat of `project` of `machine`.
    pub fn project(machine: &str, project: &RemoteProjectInfo) -> Self {
        let scope = ChatScope::Project { project_path: project.path.to_string_lossy().into_owned() };
        Self { machine: machine.to_owned(), dir: project.dir.to_string_lossy().into_owned(), scope, owner: ChatOwner::Project(project.path.clone()) }
    }

    /// Whether `folder`, a project of the machine's agent-chat host, is the chat's folder.
    pub fn in_folder(&self, folder: &Project) -> bool {
        same_remote_folder(&folder.root_path, Path::new(&self.dir))
    }
}

/// An active thread of the chat of folder `dir` of machine `machine` (a profile
/// id), as kept before chats were told apart by owner.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
struct KeptActive {
    machine: String,
    dir: String,
    thread: String,
    /// It finished working while another thread showed, and has not shown since.
    unread: bool,
    /// When it last showed or worked, in milliseconds since the Unix epoch.
    touched_at_ms: i64,
}

/// The thread the chat of folder `dir` of machine `machine` shows, as kept
/// before chats were told apart by owner.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
struct KeptShown {
    machine: String,
    dir: String,
    thread: String,
}

/// What the file holds.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
struct Saved {
    /// Request IDs per machine. Never store commands or question text.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    dismissed: BTreeMap<String, BTreeSet<String>>,
    /// What each chat keeps, by machine (a profile id), folder and owner.
    #[serde(default)]
    chats: KeptChats<String>,
    /// What each folder's chat kept before chats were told apart by owner:
    /// what each chat of the folder starts from.
    #[serde(default)]
    active: Vec<KeptActive>,
    #[serde(default)]
    shown: Vec<KeptShown>,
}

impl Saved {
    /// What `chat` keeps.
    fn chat(&self, chat: &ChatKey) -> KeptChat {
        self.chats.get(&chat.machine, &chat.dir, &chat.owner, || self.folder_chat(&chat.machine, &chat.dir))
    }

    /// Change what `chat` keeps as `change` says.
    fn change_chat(&mut self, chat: &ChatKey, change: impl FnOnce(&mut KeptChat)) {
        let folder_chat = self.folder_chat(&chat.machine, &chat.dir);
        self.chats.change(&chat.machine, &chat.dir, &chat.owner, || folder_chat, change);
    }

    /// What the chat of folder `dir` of `machine` kept before chats were told
    /// apart by owner.
    fn folder_chat(&self, machine: &str, dir: &str) -> KeptChat {
        KeptChat {
            shown: self.shown.iter().find(|shown| shown.machine == machine && shown.dir == dir).map(|shown| shown.thread.clone()),
            active: self
                .active
                .iter()
                .filter(|active| active.machine == machine && active.dir == dir)
                .map(|active| KeptActiveThread { thread: active.thread.clone(), unread: active.unread, touched_at_ms: active.touched_at_ms })
                .collect(),
            ..KeptChat::default()
        }
    }
}

/// The chats, as kept in the app's folder.
pub struct Chats {
    path: PathBuf,
    saved: Saved,
}

impl Chats {
    /// The chats kept in the folder `dir`, none on a first start.
    pub fn load(dir: &Path) -> Result<Self> {
        let path = dir.join(FILE);
        let saved = kept::load(&path)?;
        Ok(Self { path, saved })
    }

    /// Whether the user dismissed `request`, whichever way its machine was reached then.
    pub fn dismissed(&self, request: &str) -> bool {
        self.saved.dismissed.values().any(|ids| ids.contains(request))
    }

    pub fn dismiss(&mut self, machine: &str, request: &str) -> Result<()> {
        self.change(|saved| {
            saved.dismissed.entry(machine.to_owned()).or_default().insert(request.to_owned());
        })
    }

    /// The active threads of `chat`, the latest to become active first.
    pub fn active(&self, chat: &ChatKey) -> Vec<ActiveThread> {
        self.saved
            .chat(chat)
            .active
            .into_iter()
            .map(|active| ActiveThread { id: ThreadId(active.thread), unread: active.unread, touched_at_ms: active.touched_at_ms })
            .collect()
    }

    /// Make `threads` the active threads of `chat`; the other chats' stay as they are.
    pub fn set_active(&mut self, chat: &ChatKey, threads: Vec<ActiveThread>) -> Result<()> {
        let threads = threads.into_iter().map(|thread| KeptActiveThread { thread: thread.id.0, unread: thread.unread, touched_at_ms: thread.touched_at_ms }).collect();
        self.change(|saved| saved.change_chat(chat, |chat| chat.active = threads))
    }

    /// The thread `chat` shows; `None` while it shows its list.
    pub fn shown(&self, chat: &ChatKey) -> Option<ThreadId> {
        self.saved.chat(chat).shown.map(ThreadId)
    }

    /// The thread `chat` showed last, also while it shows its list.
    pub fn last_thread(&self, chat: &ChatKey) -> Option<ThreadId> {
        let kept = self.saved.chat(chat);
        kept.shown.or(kept.last_thread).map(ThreadId)
    }

    /// `chat` shows `thread`, or its list for `None`.
    pub fn set_shown(&mut self, chat: &ChatKey, thread: Option<ThreadId>) -> Result<()> {
        self.change(|saved| {
            saved.change_chat(chat, |chat| {
                let left = std::mem::replace(&mut chat.shown, thread.map(|thread| thread.0));
                chat.last_thread = chat.shown.clone().or(left).or(chat.last_thread.take());
            })
        })
    }

    /// Forget the chats of `machine`, which the phone forgets, and of those reached through it.
    pub fn forget(&mut self, machine: &str) -> Result<()> {
        self.change(|saved| {
            saved.dismissed.retain(|kept, _| !is_within(kept, machine));
            saved.chats.retain_machines(|kept| !is_within(kept, machine));
            saved.active.retain(|active| !is_within(&active.machine, machine));
            saved.shown.retain(|shown| !is_within(&shown.machine, machine));
        })
    }

    /// Forget the chats of the machines `known` doesn't hold: those the phone
    /// forgot while their chats couldn't be written.
    pub fn forget_unknown(&mut self, known: impl Fn(&str) -> bool) -> Result<()> {
        let unknown = self.saved.chats.machines().chain(self.saved.dismissed.keys()).chain(self.saved.active.iter().map(|active| &active.machine)).chain(self.saved.shown.iter().map(|shown| &shown.machine)).any(|machine| !known(machine));
        if !unknown {
            return Ok(());
        }
        self.change(|saved| {
            saved.dismissed.retain(|machine, _| known(machine));
            saved.chats.retain_machines(|machine| known(machine));
            saved.active.retain(|active| known(&active.machine));
            saved.shown.retain(|shown| known(&shown.machine));
        })
    }

    /// Make `change` and write it: kept only once written, so that what the
    /// phone goes by is what it finds again after a restart.
    fn change(&mut self, change: impl FnOnce(&mut Saved)) -> Result<()> {
        let mut saved = self.saved.clone();
        change(&mut saved);
        kept::save(&self.path, &saved)?;
        self.saved = saved;
        Ok(())
    }
}

/// The active threads of `chat`, as [`Chats`] keeps them.
pub struct KeptActiveThreads {
    chats: SharedChats,
    chat: ChatKey,
}

impl KeptActiveThreads {
    pub fn new(chats: SharedChats, chat: ChatKey) -> Self {
        Self { chats, chat }
    }
}

impl ActiveThreads for KeptActiveThreads {
    fn list(&self) -> Vec<ActiveThread> {
        self.chats.borrow().active(&self.chat)
    }

    fn set(&self, threads: Vec<ActiveThread>) {
        if let Err(err) = self.chats.borrow_mut().set_active(&self.chat, threads) {
            tracing::warn!("couldn't keep the active threads of {}: {err:#}", self.chat.dir);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The chat of the solution of `/api` on `machine`.
    fn api(machine: &str) -> ChatKey {
        ChatKey::project(machine, &RemoteProjectInfo { name: "Api".into(), path: "/api/Api.slnx".into(), dir: "/api".into(), kind: "dotnet".into(), detail: "main".into(), tests_of: None })
    }

    /// The chat of the folder `/web` on `machine`.
    fn web(machine: &str) -> ChatKey {
        ChatKey::project(machine, &RemoteProjectInfo { name: "web".into(), path: "/web".into(), dir: "/web".into(), kind: "folder".into(), detail: String::new(), tests_of: None })
    }

    fn thread(id: &str, unread: bool) -> ActiveThread {
        ActiveThread { id: ThreadId(id.to_owned()), unread, touched_at_ms: 7 }
    }

    #[test]
    fn a_chat_keeps_its_threads_after_a_restart_and_apart_from_the_others() {
        let dir = tempfile::tempdir().unwrap();
        let mut chats = Chats::load(dir.path()).unwrap();
        chats.set_active(&api("pc"), vec![thread("a", false), thread("b", true)]).unwrap();
        chats.set_active(&web("pc"), vec![thread("c", false)]).unwrap();
        chats.set_shown(&api("pc"), Some(ThreadId("b".into()))).unwrap();

        let again = Chats::load(dir.path()).unwrap();
        assert_eq!(again.active(&api("pc")), vec![thread("a", false), thread("b", true)]);
        assert_eq!(again.active(&web("pc")), vec![thread("c", false)]);
        assert_eq!(again.shown(&api("pc")), Some(ThreadId("b".into())));
        assert_eq!(again.shown(&web("pc")), None);
    }

    #[test]
    fn a_chat_on_its_list_still_knows_the_thread_it_showed_last() {
        let dir = tempfile::tempdir().unwrap();
        let mut chats = Chats::load(dir.path()).unwrap();
        assert_eq!(chats.last_thread(&api("pc")), None);
        chats.set_shown(&api("pc"), Some(ThreadId("a".into()))).unwrap();
        chats.set_shown(&api("pc"), None).unwrap();
        chats.set_shown(&api("pc"), None).unwrap();

        let again = Chats::load(dir.path()).unwrap();
        assert_eq!(again.shown(&api("pc")), None);
        assert_eq!(again.last_thread(&api("pc")), Some(ThreadId("a".into())));
        assert_eq!(again.last_thread(&web("pc")), None);
    }

    /// A Windows machine's host spells a folder with the prefix its canonical paths
    /// have, which the project's own folder is without.
    #[test]
    fn a_chat_knows_its_folder_however_the_host_spells_it() {
        let project = RemoteProjectInfo { name: "api".into(), path: r"C:\work\api\api.sln".into(), dir: r"C:\work\api".into(), kind: "dotnet".into(), detail: "main".into(), tests_of: None };
        let chat = ChatKey::project("pc", &project);
        let folder = |root: &str| Project { id: loft_protocol::ProjectId("1".into()), name: "api".into(), root_path: root.into(), created_at_ms: 0, defaults: Default::default(), icon: None };
        assert!(chat.in_folder(&folder(r"\\?\C:\work\api")));
        assert!(chat.in_folder(&folder("c:/Work/api")));
        assert!(!chat.in_folder(&folder(r"\\?\C:\work\web")));
    }

    #[test]
    fn forgetting_a_machine_forgets_its_chats() {
        let dir = tempfile::tempdir().unwrap();
        let mut chats = Chats::load(dir.path()).unwrap();
        chats.set_active(&api("pc"), vec![thread("a", false)]).unwrap();
        chats.set_shown(&api("pc"), Some(ThreadId("a".into()))).unwrap();
        chats.set_active(&api("pc/buildbox"), vec![thread("c", false)]).unwrap();
        chats.set_active(&api("laptop"), vec![thread("b", false)]).unwrap();
        chats.forget("pc").unwrap();
        assert!(chats.active(&api("pc")).is_empty());
        assert!(chats.active(&api("pc/buildbox")).is_empty());
        assert_eq!(chats.shown(&api("pc")), None);
        assert_eq!(chats.active(&api("laptop")), vec![thread("b", false)]);
    }

    /// The chats of a machine forgotten while they couldn't be written are
    /// forgotten later, and those of the machines known stay.
    #[test]
    fn the_chats_of_machines_no_longer_known_are_forgotten() {
        let dir = tempfile::tempdir().unwrap();
        let mut chats = Chats::load(dir.path()).unwrap();
        chats.set_active(&api("pc"), vec![thread("a", false)]).unwrap();
        chats.set_shown(&api("old"), Some(ThreadId("b".into()))).unwrap();
        chats.forget_unknown(|machine| machine == "pc").unwrap();
        let again = Chats::load(dir.path()).unwrap();
        assert_eq!(again.active(&api("pc")), vec![thread("a", false)]);
        assert_eq!(again.shown(&api("old")), None);
    }

    /// A change that can't be written isn't kept: the chats stay as the
    /// phone finds them after a restart.
    #[cfg(unix)]
    #[test]
    fn a_change_that_cannot_be_written_is_not_kept() {
        use std::os::unix::fs::PermissionsExt as _;
        let dir = tempfile::tempdir().unwrap();
        let mut chats = Chats::load(dir.path()).unwrap();
        chats.set_active(&api("pc"), vec![thread("a", false)]).unwrap();
        std::fs::set_permissions(dir.path(), std::fs::Permissions::from_mode(0o500)).unwrap();
        let forgotten = chats.forget("pc");
        let shown = chats.set_shown(&api("pc"), Some(ThreadId("a".into())));
        std::fs::set_permissions(dir.path(), std::fs::Permissions::from_mode(0o700)).unwrap();
        assert!(forgotten.is_err() && shown.is_err());
        assert_eq!(chats.active(&api("pc")), vec![thread("a", false)]);
        assert_eq!(chats.shown(&api("pc")), None);
    }
}
