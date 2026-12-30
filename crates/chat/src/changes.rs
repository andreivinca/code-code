//! What the Changes panel shows of a project, as the desktop and the phone offer it: the
//! working tree's changes, or a comparison with a branch or between the checkpoints the
//! chat's host took around the turns of a thread.

use std::collections::{BTreeMap, HashMap};
use std::rc::Rc;

use code_code_core::git::{Change, ChangeKind, Comparison, DiffRange};
use code_code_core::paths::{spelled_below, spelled_join};
pub use loft_client::model::ThreadModel;
use loft_protocol::{DiffFileStat, Item, ItemBody, Turn, TurnId};

/// Since when the changes are shown.
#[derive(Clone, Debug, PartialEq, Eq, Default)]
pub enum Since {
    /// The last commit: the working tree's changes, the only ones that can be reverted.
    #[default]
    Commit,
    /// Where the checkout left this local branch.
    Branch(String),
    /// The start of the thread, up to the end of its last turn: whatever changed meanwhile.
    ThreadStart,
    /// Each file the thread's turns edited, with its diff in each of them.
    ThreadChanges,
    /// The start of the thread's last turn, up to its end.
    LastTurn,
    /// The start of a turn chosen among the past ones, up to its end.
    Turn(Rc<PastTurn>),
}

impl Since {
    /// Its name in the menu of the choices.
    pub fn name(&self) -> &'static str {
        match self {
            Self::Commit => "Last Commit",
            Self::Branch(_) => "Branch Diff",
            Self::ThreadStart => "Thread Start",
            Self::ThreadChanges => "Thread Changes",
            Self::LastTurn => "Last Turn",
            Self::Turn(_) => "Past Turns",
        }
    }

    /// What the button of the menu says while it is the one chosen: its name in the menu,
    /// with the branch compared with, or the turn chosen in place of the past ones.
    pub fn title(&self) -> String {
        match self {
            Self::Branch(branch) => format!("{} · {branch}", self.name()),
            Self::Turn(past) => format!("Turn {}", past.ordinal),
            Self::Commit | Self::ThreadStart | Self::ThreadChanges | Self::LastTurn => self.name().to_owned(),
        }
    }

    /// What git compares for it, given the thread's `turns`. `None` for the working tree's
    /// changes and for [`Self::ThreadChanges`], which no single comparison tells, and when
    /// the turns lack the checkpoints.
    pub fn comparison(&self, turns: &[Turn]) -> Option<Comparison> {
        match self {
            Self::Commit | Self::ThreadChanges => None,
            Self::Branch(name) => Some(Comparison::Branch(name.clone())),
            Self::ThreadStart => {
                let before = turns.first()?.checkpoint_before.clone()?;
                let after = turns.iter().rev().find_map(|turn| turn.checkpoint_after.clone())?;
                Some(Comparison::Turn { before, after })
            }
            Self::LastTurn => last_turn(turns).and_then(checkpoints),
            Self::Turn(past) => turns.iter().find(|turn| turn.id == past.id).and_then(checkpoints),
        }
    }

    /// Whether it is the turn `past`, whose title may have arrived since it was chosen.
    pub fn is_turn(&self, past: &PastTurn) -> bool {
        matches!(self, Self::Turn(chosen) if chosen.id == past.id)
    }
}

/// The comparison between the checkpoints around `turn`, once it has both.
fn checkpoints(turn: &Turn) -> Option<Comparison> {
    Some(Comparison::Turn { before: turn.checkpoint_before.clone()?, after: turn.checkpoint_after.clone()? })
}

/// The last of `turns` with both its checkpoints, which [`Since::LastTurn`] shows.
pub fn last_turn(turns: &[Turn]) -> Option<&Turn> {
    turns.iter().rev().find(|turn| checkpoints(turn).is_some())
}

/// A turn that edited files, as the list of past turns shows it.
#[derive(Debug, PartialEq, Eq)]
pub struct PastTurn {
    pub id: TurnId,
    pub ordinal: u32,
    /// The message that started it, on one line.
    pub title: String,
    pub started_at_ms: i64,
    /// How many lines it added, in all its files.
    pub added: u64,
    pub removed: u64,
}

/// What a turn edited, between its checkpoints.
struct Edits<'a> {
    turn: &'a Turn,
    before: &'a str,
    after: &'a str,
    files: &'a [DiffFileStat],
}

impl<'a> Edits<'a> {
    /// `None` for a turn that edited nothing, or whose checkpoints or files aren't known.
    fn of(turn: &'a Turn) -> Option<Self> {
        let files = turn.changes.as_deref().filter(|files| !files.is_empty())?;
        Some(Self { turn, before: turn.checkpoint_before.as_deref()?, after: turn.checkpoint_after.as_deref()?, files })
    }
}

/// The files `turns` edited, each with its diff in every turn that did. The turns name them
/// relative to `cwd`, the thread's folder, which can be below `root`, the repository's; none
/// when it isn't in it.
pub fn edited_files(root: &str, cwd: &str, turns: &[Turn]) -> Vec<Change> {
    let Some(folder) = spelled_below(cwd, root) else {
        return Vec::new();
    };
    let folder = folder.replace('\\', "/");
    let mut files: BTreeMap<&str, Vec<(String, String)>> = BTreeMap::new();
    for edits in turns.iter().filter_map(Edits::of) {
        for file in edits.files {
            files.entry(&file.path).or_default().push((edits.before.to_owned(), edits.after.to_owned()));
        }
    }
    let change = |(file, turns): (&str, Vec<_>)| {
        let rel = if folder.is_empty() {
            file.to_owned()
        } else {
            format!("{folder}/{file}")
        };
        Change { path: spelled_join(root, &rel).into(), rel, kind: ChangeKind::Modified, original: None, range: Some(DiffRange::Turns(turns)) }
    };
    let mut changes: Vec<Change> = files.into_iter().map(change).collect();
    changes.sort_by_cached_key(|change| change.rel.to_lowercase());
    changes
}

/// The turns of the thread that edited files, newest first.
pub fn past_turns(model: &ThreadModel) -> Vec<Rc<PastTurn>> {
    let outlined = model.not_loaded().map(|outline| &outline.message);
    titled_turns(&model.turns, outlined.chain(&model.items))
}

/// The turn `id` of the thread as one of its [`past_turns`]; `None` when it isn't one.
pub fn past_turn(model: &ThreadModel, id: &TurnId) -> Option<Rc<PastTurn>> {
    past_turns(model).into_iter().find(|turn| turn.id == *id)
}

/// Those of `turns` that edited files, newest first, each titled by the first message of
/// the user among `items` that is its own.
fn titled_turns<'a>(turns: &[Turn], items: impl Iterator<Item = &'a Item>) -> Vec<Rc<PastTurn>> {
    let mut messages: HashMap<&TurnId, &str> = HashMap::new();
    for item in items {
        if let (Some(turn), None, ItemBody::UserMessage { text, .. }) = (&item.turn_id, &item.parent_id, &item.body) {
            messages.entry(turn).or_insert(text.trim());
        }
    }
    let past = |Edits { turn, files, .. }: Edits| {
        let title = match messages.get(&turn.id) {
            Some(text) if !text.is_empty() => text.replace(['\n', '\r', '\t'], " "),
            _ => format!("Turn {}", turn.ordinal),
        };
        Rc::new(PastTurn {
            id: turn.id.clone(),
            ordinal: turn.ordinal,
            title,
            started_at_ms: turn.started_at_ms,
            added: files.iter().map(|file| u64::from(file.added)).sum(),
            removed: files.iter().map(|file| u64::from(file.removed)).sum(),
        })
    };
    turns.iter().rev().filter_map(Edits::of).map(past).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn turn(ordinal: u32, id: &str, files: &[(&str, u32, u32)]) -> Turn {
        let changes: Vec<_> = files.iter().map(|(path, added, removed)| serde_json::json!({ "path": path, "added": added, "removed": removed, "binary": false })).collect();
        serde_json::from_value(serde_json::json!({
            "ordinal": ordinal, "id": id, "thread_id": "chat", "status": "completed", "started_at_ms": 1,
            "checkpoint_before": format!("before {id}"), "checkpoint_after": format!("after {id}"), "changes": changes,
        }))
        .unwrap()
    }

    fn message(turn: &str, text: &str) -> Item {
        serde_json::from_value(serde_json::json!({
            "id": turn, "thread_id": "chat", "turn_id": turn, "ordinal": 1, "status": "completed", "updated_at_ms": 1,
            "body": { "kind": "user_message", "text": text, "attachments": [] },
        }))
        .unwrap()
    }

    fn between(before: &str, after: &str) -> Option<Comparison> {
        Some(Comparison::Turn { before: format!("before {before}"), after: format!("after {after}") })
    }

    /// Three turns, of which the second edited nothing.
    fn thread() -> [Turn; 3] {
        [turn(1, "one", &[("a", 10, 120), ("b", 4, 4)]), turn(2, "two", &[]), turn(3, "three", &[("a", 1, 2)])]
    }

    #[test]
    fn a_file_has_its_diff_in_each_turn_that_edited_it() {
        let files = edited_files("/repo", "/repo/app", &thread());
        assert_eq!(files.iter().map(|file| file.rel.as_str()).collect::<Vec<_>>(), ["app/a", "app/b"]);
        assert_eq!(files[0].path, std::path::Path::new("/repo/app/a"));
        let turns = files.iter().map(|file| file.range.as_ref().and_then(DiffRange::turn_count));
        assert_eq!(turns.collect::<Vec<_>>(), [Some(2), Some(1)]);
        assert!(edited_files("/repo", "/elsewhere", &thread()).is_empty());
    }

    #[test]
    fn past_turns_are_those_that_edited_titled_by_their_first_message() {
        let items = [message("three", " Fix\nall "), message("three", "Follow up")];
        let turns = titled_turns(&thread(), items.iter());
        assert_eq!(turns.iter().map(|turn| turn.title.as_str()).collect::<Vec<_>>(), ["Fix all", "Turn 1"]);
        assert_eq!((turns[1].ordinal, turns[1].added, turns[1].removed), (1, 14, 124));
    }

    #[test]
    fn the_button_says_the_name_in_the_menu_and_which_branch_or_turn() {
        let turn = titled_turns(&thread(), std::iter::empty()).remove(0);
        assert_eq!(Since::Commit.title(), Since::Commit.name());
        assert_eq!(Since::Branch("main".into()).title(), "Branch Diff · main");
        assert_eq!(Since::Turn(turn).title(), "Turn 3");
    }

    #[test]
    fn each_choice_compares_its_own_checkpoints() {
        let mut turns = thread();
        let first = titled_turns(&turns, std::iter::empty()).pop().unwrap();
        assert_eq!(Since::Turn(first).comparison(&turns), between("one", "one"));
        assert_eq!(Since::ThreadStart.comparison(&turns), between("one", "three"));
        turns[2].checkpoint_after = None;
        assert_eq!(Since::ThreadStart.comparison(&turns), between("one", "two"));
        assert_eq!(Since::LastTurn.comparison(&turns), between("two", "two"));
        assert_eq!(last_turn(&turns).unwrap().ordinal, 2);
        assert_eq!(Since::LastTurn.comparison(&[]), None);
        assert_eq!(Since::Commit.comparison(&turns), None);
    }
}
