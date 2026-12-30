//! Comparisons of two versions of the repository, shown in place of the working tree's
//! changes: with where a branch started, or between the checkpoints of a chat's turns.

use std::path::Path;

use serde::{Deserialize, Serialize};

use super::{Change, ChangeKind, command, git_checked, native};
use crate::process;

/// What to compare.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Comparison {
    /// The working tree with the commit it has in common with this local branch.
    Branch(String),
    /// The checkpoint commits taken before and after a chat's turns.
    Turn { before: String, after: String },
}

/// The versions a changed file's diff is between. They are commits, not names, so that a
/// diff tab read again shows the same comparison after a branch moved.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum DiffRange {
    /// One diff between two versions.
    Single(Span),
    /// A diff for each turn that changed the file, oldest first: its checkpoints before
    /// and after. What changed between the turns is in none of them.
    Turns(Vec<(String, String)>),
}

/// From one commit to another, or to the working tree.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Span {
    from: String,
    /// `None` for the working tree.
    to: Option<String>,
}

impl Span {
    /// Its commits, as `git diff` takes them.
    fn commits(&self) -> Result<Vec<&str>, String> {
        std::iter::once(&self.from).chain(&self.to).map(|id| commit_id(id)).collect()
    }

    fn patch(&self, root: &Path, change: &Change, context: Option<&str>) -> Result<String, String> {
        let mut args = vec!["--literal-pathspecs", "diff", "--no-color", "--no-ext-diff", "--find-renames"];
        args.extend(context);
        args.extend(self.commits()?);
        args.extend(["--", &change.rel]);
        args.extend(change.original.as_deref());
        git_checked(root, &args)
    }
}

impl DiffRange {
    /// How many turns changed the file, when the range is made of turns.
    pub fn turn_count(&self) -> Option<usize> {
        match self {
            Self::Single(_) => None,
            Self::Turns(turns) => Some(turns.len()),
        }
    }

    /// The unified diff of `change` in this range, with the option `context` for its
    /// unchanged lines.
    pub(super) fn patch(&self, root: &Path, change: &Change, context: Option<&str>) -> Result<String, String> {
        match self {
            Self::Single(span) => span.patch(root, change, context),
            Self::Turns(turns) => turns_patch(root, turns, &change.rel, context),
        }
    }
}

/// The diffs of the file `rel` in each of `turns`, one after the other, by one git.
fn turns_patch(root: &Path, turns: &[(String, String)], rel: &str, context: Option<&str>) -> Result<String, String> {
    let mut args = vec!["--literal-pathspecs", "diff-tree", "--stdin", "--no-commit-id", "-p", "--no-color", "--no-ext-diff"];
    args.extend(context);
    args.extend(["--", rel]);
    let mut input = String::new();
    for (before, after) in turns {
        // Each line is a commit, then the one to compare it with as if it were its parent.
        input.push_str(&format!("{} {}\n", commit_id(after)?, commit_id(before)?));
    }
    process::output_given(command(root, &args), &input).map_err(|error| format!("{error:#}"))
}

/// `id` when it is a whole commit id: another machine or an agent may have sent it, and
/// git would take anything else for an option or a name.
fn commit_id(id: &str) -> Result<&str, String> {
    let whole = matches!(id.len(), 40 | 64) && id.bytes().all(|byte| byte.is_ascii_hexdigit());
    whole.then_some(id).ok_or_else(|| "Invalid comparison checkpoint".to_string())
}

/// The files that differ in `comparison`, each with the range of its diff. `local` are the
/// working tree's changes, whose untracked files a comparison with it has too.
pub(crate) fn compare(root: &Path, comparison: Comparison, local: &[Change]) -> Result<Vec<Change>, String> {
    let span = match comparison {
        Comparison::Branch(branch) => {
            let base = git_checked(root, &["merge-base", "HEAD", &format!("refs/heads/{branch}")])?;
            Span { from: base.trim().to_string(), to: None }
        }
        Comparison::Turn { before, after } => Span { from: before, to: Some(after) },
    };
    let mut args = vec!["diff", "--name-status", "-z", "--find-renames"];
    args.extend(span.commits()?);
    args.push("--");
    let mut changes = parse_name_status(root, &git_checked(root, &args)?, &span)?;
    if span.to.is_none() {
        changes.extend(local.iter().filter(|change| change.kind == ChangeKind::Untracked).cloned());
    }
    changes.sort_by_key(|change| change.rel.to_lowercase());
    Ok(changes)
}

/// The changes in `out`, what `git diff --name-status -z` wrote for `span`.
fn parse_name_status(root: &Path, out: &str, span: &Span) -> Result<Vec<Change>, String> {
    let mut fields = out.split_terminator('\0');
    let mut changes = Vec::new();
    while let Some(code) = fields.next() {
        let mut path = || fields.next().ok_or("Git named a change without its path");
        let kind = match code.as_bytes().first() {
            Some(b'A') => ChangeKind::Added,
            Some(b'D') => ChangeKind::Deleted,
            Some(b'U') => ChangeKind::Conflicted,
            Some(b'R') => ChangeKind::Renamed,
            _ => ChangeKind::Modified,
        };
        let original = match kind {
            ChangeKind::Renamed => Some(path()?.to_string()),
            _ => None,
        };
        let rel = path()?;
        changes.push(Change { path: root.join(native(rel)), rel: rel.to_string(), kind, original, range: Some(DiffRange::Single(span.clone())) });
    }
    Ok(changes)
}
