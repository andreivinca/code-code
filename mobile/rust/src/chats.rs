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
use anyhow::Result;
use code_code_core::kept_chats::{ChatOwner, KeptActiveThread, KeptChat, KeptChats};
use loft_protocol::ThreadId;
use serde::{Deserialize, Serialize};

use crate::kept;

/// The file the chats are kept in, in the app's folder.
const FILE: &str = "chats.json";

/// The chats, shared by the screens that show them and the rows that show their dots.
pub type SharedChats = Rc<RefCell<Chats>>;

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
    /// What the chat of `owner` of folder `dir` of `machine` keeps.
    fn chat(&self, machine: &str, dir: &str, owner: &ChatOwner) -> KeptChat {
        self.chats.get(&machine.to_owned(), dir, owner, || self.folder_chat(machine, dir))
    }

    /// Change what the chat of `owner` of folder `dir` of `machine` keeps as
    /// `change` says.
    fn change_chat(&mut self, machine: &str, dir: &str, owner: &ChatOwner, change: impl FnOnce(&mut KeptChat)) {
        let folder_chat = self.folder_chat(machine, dir);
        self.chats.change(&machine.to_owned(), dir, owner, || folder_chat, change);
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

    pub fn dismissed(&self, machine: &str, request: &str) -> bool {
        self.saved.dismissed.get(machine).is_some_and(|ids| ids.contains(request))
    }

    pub fn dismiss(&mut self, machine: &str, request: &str) -> Result<()> {
        self.change(|saved| {
            saved.dismissed.entry(machine.to_owned()).or_default().insert(request.to_owned());
        })
    }

    /// The active threads of the chat of `owner` of folder `dir` of `machine`,
    /// the latest to become active first.
    pub fn active(&self, machine: &str, dir: &str, owner: &ChatOwner) -> Vec<ActiveThread> {
        self.saved
            .chat(machine, dir, owner)
            .active
            .into_iter()
            .map(|active| ActiveThread { id: ThreadId(active.thread), unread: active.unread, touched_at_ms: active.touched_at_ms })
            .collect()
    }

    /// Make `threads` the active threads of the chat of `owner` of folder `dir`
    /// of `machine`; the other chats' stay as they are.
    pub fn set_active(&mut self, machine: &str, dir: &str, owner: &ChatOwner, threads: Vec<ActiveThread>) -> Result<()> {
        let threads = threads.into_iter().map(|thread| KeptActiveThread { thread: thread.id.0, unread: thread.unread, touched_at_ms: thread.touched_at_ms }).collect();
        self.change(|saved| saved.change_chat(machine, dir, owner, |chat| chat.active = threads))
    }

    /// The thread the chat of `owner` of folder `dir` of `machine` shows; `None`
    /// while it shows its list.
    pub fn shown(&self, machine: &str, dir: &str, owner: &ChatOwner) -> Option<ThreadId> {
        self.saved.chat(machine, dir, owner).shown.map(ThreadId)
    }

    /// The chat of `owner` of folder `dir` of `machine` shows `thread`, or its
    /// list for `None`.
    pub fn set_shown(&mut self, machine: &str, dir: &str, owner: &ChatOwner, thread: Option<ThreadId>) -> Result<()> {
        self.change(|saved| saved.change_chat(machine, dir, owner, |chat| chat.shown = thread.map(|thread| thread.0)))
    }

    /// Forget the chats of `machine`, which the phone forgets.
    pub fn forget(&mut self, machine: &str) -> Result<()> {
        self.change(|saved| {
            saved.dismissed.remove(machine);
            saved.chats.retain_machines(|kept| kept != machine);
            saved.active.retain(|active| active.machine != machine);
            saved.shown.retain(|shown| shown.machine != machine);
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

/// The active threads of the chat of `owner` of folder `dir` of `machine`, as
/// [`Chats`] keeps them.
pub struct KeptActiveThreads {
    chats: SharedChats,
    machine: String,
    dir: String,
    owner: ChatOwner,
}

impl KeptActiveThreads {
    pub fn new(chats: SharedChats, machine: String, dir: String, owner: ChatOwner) -> Self {
        Self { chats, machine, dir, owner }
    }
}

impl ActiveThreads for KeptActiveThreads {
    fn list(&self) -> Vec<ActiveThread> {
        self.chats.borrow().active(&self.machine, &self.dir, &self.owner)
    }

    fn set(&self, threads: Vec<ActiveThread>) {
        if let Err(err) = self.chats.borrow_mut().set_active(&self.machine, &self.dir, &self.owner, threads) {
            tracing::warn!("couldn't keep the active threads of {}: {err:#}", self.dir);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn api() -> ChatOwner {
        ChatOwner::Project("/api/Api.slnx".into())
    }

    fn web() -> ChatOwner {
        ChatOwner::Project("/web".into())
    }

    fn thread(id: &str, unread: bool) -> ActiveThread {
        ActiveThread { id: ThreadId(id.to_owned()), unread, touched_at_ms: 7 }
    }

    #[test]
    fn a_chat_keeps_its_threads_after_a_restart_and_apart_from_the_others() {
        let dir = tempfile::tempdir().unwrap();
        let mut chats = Chats::load(dir.path()).unwrap();
        chats.set_active("pc", "/api", &api(), vec![thread("a", false), thread("b", true)]).unwrap();
        chats.set_active("pc", "/web", &web(), vec![thread("c", false)]).unwrap();
        chats.set_shown("pc", "/api", &api(), Some(ThreadId("b".into()))).unwrap();

        let again = Chats::load(dir.path()).unwrap();
        assert_eq!(again.active("pc", "/api", &api()), vec![thread("a", false), thread("b", true)]);
        assert_eq!(again.active("pc", "/web", &web()), vec![thread("c", false)]);
        assert_eq!(again.shown("pc", "/api", &api()), Some(ThreadId("b".into())));
        assert_eq!(again.shown("pc", "/web", &web()), None);
    }

    #[test]
    fn forgetting_a_machine_forgets_its_chats() {
        let dir = tempfile::tempdir().unwrap();
        let mut chats = Chats::load(dir.path()).unwrap();
        chats.set_active("pc", "/api", &api(), vec![thread("a", false)]).unwrap();
        chats.set_shown("pc", "/api", &api(), Some(ThreadId("a".into()))).unwrap();
        chats.set_active("laptop", "/api", &api(), vec![thread("b", false)]).unwrap();
        chats.forget("pc").unwrap();
        assert!(chats.active("pc", "/api", &api()).is_empty());
        assert_eq!(chats.shown("pc", "/api", &api()), None);
        assert_eq!(chats.active("laptop", "/api", &api()), vec![thread("b", false)]);
    }

    /// The chats of a machine forgotten while they couldn't be written are
    /// forgotten later, and those of the machines known stay.
    #[test]
    fn the_chats_of_machines_no_longer_known_are_forgotten() {
        let dir = tempfile::tempdir().unwrap();
        let mut chats = Chats::load(dir.path()).unwrap();
        chats.set_active("pc", "/api", &api(), vec![thread("a", false)]).unwrap();
        chats.set_shown("old", "/api", &api(), Some(ThreadId("b".into()))).unwrap();
        chats.forget_unknown(|machine| machine == "pc").unwrap();
        let again = Chats::load(dir.path()).unwrap();
        assert_eq!(again.active("pc", "/api", &api()), vec![thread("a", false)]);
        assert_eq!(again.shown("old", "/api", &api()), None);
    }

    /// A change that can't be written isn't kept: the chats stay as the
    /// phone finds them after a restart.
    #[cfg(unix)]
    #[test]
    fn a_change_that_cannot_be_written_is_not_kept() {
        use std::os::unix::fs::PermissionsExt as _;
        let dir = tempfile::tempdir().unwrap();
        let mut chats = Chats::load(dir.path()).unwrap();
        chats.set_active("pc", "/api", &api(), vec![thread("a", false)]).unwrap();
        std::fs::set_permissions(dir.path(), std::fs::Permissions::from_mode(0o500)).unwrap();
        let forgotten = chats.forget("pc");
        let shown = chats.set_shown("pc", "/api", &api(), Some(ThreadId("a".into())));
        std::fs::set_permissions(dir.path(), std::fs::Permissions::from_mode(0o700)).unwrap();
        assert!(forgotten.is_err() && shown.is_err());
        assert_eq!(chats.active("pc", "/api", &api()), vec![thread("a", false)]);
        assert_eq!(chats.shown("pc", "/api", &api()), None);
    }
}
