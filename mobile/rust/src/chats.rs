//! What the phone keeps of its chats, as the desktop keeps it of its own: for
//! the chat of each folder of each machine, its active threads (a dot each,
//! in the chat's header and on the project's row) and the thread it shows.
//! Kept as JSON in the app's folder, beside the machines.

use std::cell::RefCell;
use std::path::{Path, PathBuf};
use std::rc::Rc;

use agent_chat_ui::active::{ActiveThread, ActiveThreads};
use anyhow::{Context as _, Result};
use loft_protocol::ThreadId;
use serde::{Deserialize, Serialize};

/// The file the chats are kept in, in the app's folder.
const FILE: &str = "chats.json";

/// The chats, shared by the screens that show them and the rows that show their dots.
pub type SharedChats = Rc<RefCell<Chats>>;

/// An active thread of the chat of folder `dir` of machine `machine` (a profile id).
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

/// The thread the chat of folder `dir` of machine `machine` shows.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
struct KeptShown {
    machine: String,
    dir: String,
    thread: String,
}

/// What the file holds.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
struct Saved {
    active: Vec<KeptActive>,
    shown: Vec<KeptShown>,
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
        let saved = match std::fs::read_to_string(&path) {
            Ok(text) => serde_json::from_str(&text).with_context(|| format!("{} is damaged", path.display()))?,
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => Saved::default(),
            Err(err) => return Err(err).with_context(|| format!("couldn't read {}", path.display())),
        };
        Ok(Self { path, saved })
    }

    /// The active threads of the chat of folder `dir` of `machine`, in the order they became active.
    pub fn active(&self, machine: &str, dir: &str) -> Vec<ActiveThread> {
        self.saved
            .active
            .iter()
            .filter(|active| active.machine == machine && active.dir == dir)
            .map(|active| ActiveThread { id: ThreadId(active.thread.clone()), unread: active.unread, touched_at_ms: active.touched_at_ms })
            .collect()
    }

    /// Make `threads` the active threads of the chat of folder `dir` of
    /// `machine`; the other chats' stay as they are.
    pub fn set_active(&mut self, machine: &str, dir: &str, threads: Vec<ActiveThread>) -> Result<()> {
        self.saved.active.retain(|active| active.machine != machine || active.dir != dir);
        self.saved.active.extend(threads.into_iter().map(|thread| KeptActive {
            machine: machine.to_owned(),
            dir: dir.to_owned(),
            thread: thread.id.0,
            unread: thread.unread,
            touched_at_ms: thread.touched_at_ms,
        }));
        self.save()
    }

    /// The thread the chat of folder `dir` of `machine` shows; `None` while it shows its list.
    pub fn shown(&self, machine: &str, dir: &str) -> Option<ThreadId> {
        self.saved.shown.iter().find(|shown| shown.machine == machine && shown.dir == dir).map(|shown| ThreadId(shown.thread.clone()))
    }

    /// The chat of folder `dir` of `machine` shows `thread`, or its list for `None`.
    pub fn set_shown(&mut self, machine: &str, dir: &str, thread: Option<ThreadId>) -> Result<()> {
        self.saved.shown.retain(|shown| shown.machine != machine || shown.dir != dir);
        if let Some(thread) = thread {
            self.saved.shown.push(KeptShown { machine: machine.to_owned(), dir: dir.to_owned(), thread: thread.0 });
        }
        self.save()
    }

    /// Forget the chats of `machine`, which the phone forgets.
    pub fn forget(&mut self, machine: &str) -> Result<()> {
        self.saved.active.retain(|active| active.machine != machine);
        self.saved.shown.retain(|shown| shown.machine != machine);
        self.save()
    }

    /// Write the file whole, so that a crash leaves the old one or the new one.
    fn save(&self) -> Result<()> {
        if let Some(dir) = self.path.parent() {
            std::fs::create_dir_all(dir)?;
        }
        let written = self.path.with_extension("json.new");
        std::fs::write(&written, serde_json::to_vec_pretty(&self.saved)?)?;
        std::fs::rename(&written, &self.path).with_context(|| format!("couldn't write {}", self.path.display()))
    }
}

/// The active threads of the chat of folder `dir` of `machine`, as [`Chats`] keeps them.
pub struct KeptActiveThreads {
    chats: SharedChats,
    machine: String,
    dir: String,
}

impl KeptActiveThreads {
    pub fn new(chats: SharedChats, machine: String, dir: String) -> Self {
        Self { chats, machine, dir }
    }
}

impl ActiveThreads for KeptActiveThreads {
    fn list(&self) -> Vec<ActiveThread> {
        self.chats.borrow().active(&self.machine, &self.dir)
    }

    fn set(&self, threads: Vec<ActiveThread>) {
        if let Err(err) = self.chats.borrow_mut().set_active(&self.machine, &self.dir, threads) {
            tracing::warn!("couldn't keep the active threads of {}: {err:#}", self.dir);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn thread(id: &str, unread: bool) -> ActiveThread {
        ActiveThread { id: ThreadId(id.to_owned()), unread, touched_at_ms: 7 }
    }

    #[test]
    fn a_chat_keeps_its_threads_after_a_restart_and_apart_from_the_others() {
        let dir = tempfile::tempdir().unwrap();
        let mut chats = Chats::load(dir.path()).unwrap();
        chats.set_active("pc", "/api", vec![thread("a", false), thread("b", true)]).unwrap();
        chats.set_active("pc", "/web", vec![thread("c", false)]).unwrap();
        chats.set_shown("pc", "/api", Some(ThreadId("b".into()))).unwrap();

        let again = Chats::load(dir.path()).unwrap();
        assert_eq!(again.active("pc", "/api"), vec![thread("a", false), thread("b", true)]);
        assert_eq!(again.active("pc", "/web"), vec![thread("c", false)]);
        assert_eq!(again.shown("pc", "/api"), Some(ThreadId("b".into())));
        assert_eq!(again.shown("pc", "/web"), None);
    }

    #[test]
    fn forgetting_a_machine_forgets_its_chats() {
        let dir = tempfile::tempdir().unwrap();
        let mut chats = Chats::load(dir.path()).unwrap();
        chats.set_active("pc", "/api", vec![thread("a", false)]).unwrap();
        chats.set_shown("pc", "/api", Some(ThreadId("a".into()))).unwrap();
        chats.set_active("laptop", "/api", vec![thread("b", false)]).unwrap();
        chats.forget("pc").unwrap();
        assert!(chats.active("pc", "/api").is_empty());
        assert_eq!(chats.shown("pc", "/api"), None);
        assert_eq!(chats.active("laptop", "/api"), vec![thread("b", false)]);
    }
}
