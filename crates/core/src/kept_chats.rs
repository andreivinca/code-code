//! What a program showing chats keeps of each between sessions: the thread it showed
//! and its active threads, for the chat of one owner (a machine's Lead, or one project)
//! of one folder of one machine. Two projects of the same folder have chats of their
//! own, neither changing what the other keeps.
//!
//! What was kept before chats were told apart by owner, by folder alone, is what a
//! chat starts from the first time it keeps something of its own; it is never changed,
//! so that every chat of that folder starts from it. The chat checks each thread it
//! finds there before using it.

use std::path::PathBuf;

use serde::{Deserialize, Serialize};

/// Whose chat of a folder a chat is.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ChatOwner {
    /// The machine's Lead.
    Lead,
    /// The project opened as this path (a project file or a folder), on the machine.
    Project(PathBuf),
}

/// A thread a chat holds active: one the user works with, which the chat keeps at hand
/// until it is closed.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct KeptActiveThread {
    /// The thread's id.
    pub thread: String,
    /// It finished working while another thread showed, and has not shown since.
    #[serde(default)]
    pub unread: bool,
    /// When it last showed or worked, in milliseconds since the Unix epoch.
    pub touched_at_ms: i64,
}

/// What is kept of a chat of a folder.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct KeptChat {
    /// The thread it showed last; `None` when it showed its list of threads.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub shown: Option<String>,
    /// The thread it showed last, also while it shows its list; kept by the phone alone,
    /// whose Lead opens on it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_thread: Option<String>,
    /// Its active threads, in the order they became active.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub active: Vec<KeptActiveThread>,
}

/// What is kept of the chat of `owner` of folder `dir` of `machine`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
struct Entry<M> {
    machine: M,
    dir: String,
    owner: ChatOwner,
    #[serde(flatten)]
    chat: KeptChat,
}

/// The chats kept, by machine (spelled `M` by the program), folder and owner.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(transparent)]
pub struct KeptChats<M> {
    entries: Vec<Entry<M>>,
}

impl<M> Default for KeptChats<M> {
    fn default() -> Self {
        Self { entries: Vec::new() }
    }
}

impl<M: PartialEq + Clone> KeptChats<M> {
    /// What is kept of the chat of `owner` of folder `dir` of `machine`; else what was
    /// kept of that folder's chat before chats were told apart by owner, `legacy`.
    pub fn get(&self, machine: &M, dir: &str, owner: &ChatOwner, legacy: impl FnOnce() -> KeptChat) -> KeptChat {
        match self.entry(machine, dir, owner) {
            Some(entry) => entry.chat.clone(),
            None => legacy(),
        }
    }

    /// Change what is kept of the chat of `owner` of folder `dir` of `machine` as
    /// `change` says, starting from `legacy` the first time.
    pub fn change(&mut self, machine: &M, dir: &str, owner: &ChatOwner, legacy: impl FnOnce() -> KeptChat, change: impl FnOnce(&mut KeptChat)) {
        let at = match self.entries.iter().position(|entry| entry.is(machine, dir, owner)) {
            Some(at) => at,
            None => {
                self.entries.push(Entry { machine: machine.clone(), dir: dir.to_string(), owner: owner.clone(), chat: legacy() });
                self.entries.len() - 1
            }
        };
        change(&mut self.entries[at].chat);
    }

    /// Whether no chat is kept.
    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    /// Forget the chats of the machines `keep` doesn't keep.
    pub fn retain_machines(&mut self, keep: impl Fn(&M) -> bool) {
        self.entries.retain(|entry| keep(&entry.machine));
    }

    /// The machines with chats kept.
    pub fn machines(&self) -> impl Iterator<Item = &M> {
        self.entries.iter().map(|entry| &entry.machine)
    }

    fn entry(&self, machine: &M, dir: &str, owner: &ChatOwner) -> Option<&Entry<M>> {
        self.entries.iter().find(|entry| entry.is(machine, dir, owner))
    }
}

impl<M: PartialEq> Entry<M> {
    fn is(&self, machine: &M, dir: &str, owner: &ChatOwner) -> bool {
        &self.machine == machine && self.dir == dir && &self.owner == owner
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn active(thread: &str) -> KeptActiveThread {
        KeptActiveThread { thread: thread.into(), unread: false, touched_at_ms: 1 }
    }

    /// Two solutions of one folder keep their chats apart, each starting from what the
    /// folder's chat kept before, which stays for the other.
    #[test]
    fn the_chats_of_one_folder_start_from_its_old_chat_and_keep_apart() {
        let legacy = || KeptChat { shown: Some("old".into()), active: vec![active("a"), active("b")], ..KeptChat::default() };
        let (api, web) = (ChatOwner::Project("/src/Api.slnx".into()), ChatOwner::Project("/src/Web.slnx".into()));
        let mut kept = KeptChats::<Option<String>>::default();
        assert_eq!(kept.get(&None, "/src", &api, legacy), legacy());

        kept.change(&None, "/src", &api, legacy, |chat| {
            chat.active.retain(|active| active.thread == "a");
            chat.shown = None;
        });
        assert_eq!(kept.get(&None, "/src", &api, legacy), KeptChat { active: vec![active("a")], ..KeptChat::default() });
        assert_eq!(kept.get(&None, "/src", &web, legacy), legacy());
        assert_eq!(kept.get(&Some("pc".into()), "/src", &api, KeptChat::default), KeptChat::default());

        kept.change(&None, "/src", &api, legacy, |chat| chat.active.clear());
        assert_eq!(kept.get(&None, "/src", &api, legacy), KeptChat::default());
        let json = serde_json::to_value(&kept).unwrap();
        let again: KeptChats<Option<String>> = serde_json::from_value(json).unwrap();
        assert_eq!(again, kept);
    }
}
