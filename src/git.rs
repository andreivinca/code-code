//! The little of git the IDE needs, through the `git` CLI: the working tree's
//! changes and a file's diff against HEAD.

use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ChangeKind {
    Modified,
    Added,
    Deleted,
    Renamed,
    Untracked,
    Conflicted,
}

impl ChangeKind {
    /// The one-letter code VS Code shows.
    pub fn letter(self) -> &'static str {
        match self {
            ChangeKind::Modified => "M",
            ChangeKind::Added => "A",
            ChangeKind::Deleted => "D",
            ChangeKind::Renamed => "R",
            ChangeKind::Untracked => "U",
            ChangeKind::Conflicted => "!",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Change {
    /// Absolute path of the file (the new path of a rename).
    pub path: PathBuf,
    /// Path relative to the repository root, with `/` separators.
    pub rel: String,
    pub kind: ChangeKind,
}

/// Run git in `dir`; stdout when it ran at all (some commands exit 1 on success).
fn git(dir: &Path, args: &[&str]) -> Option<String> {
    let mut command = Command::new("git");
    command.arg("-C").arg(dir).args(args).stdin(Stdio::null()).stderr(Stdio::null());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        command.creation_flags(0x0800_0000); // CREATE_NO_WINDOW
    }
    let output = command.output().ok()?;
    (output.status.code().is_some_and(|c| c <= 1)).then(|| String::from_utf8_lossy(&output.stdout).into_owned())
}

/// The top folder of the repository holding `dir`, if any.
pub fn repo_root(dir: &Path) -> Option<PathBuf> {
    let out = git(dir, &["rev-parse", "--show-toplevel"])?;
    let root = out.trim();
    (!root.is_empty()).then(|| native(root))
}

/// Git prints `/` even on Windows; use the platform's separator so paths compare
/// equal to the ones the explorer and the editor tabs hold.
fn native(path: &str) -> PathBuf {
    PathBuf::from(path.replace('/', std::path::MAIN_SEPARATOR_STR))
}

/// Changed, added, deleted and untracked files of the working tree, staged or not.
pub fn status(root: &Path) -> Option<Vec<Change>> {
    let out = git(root, &["status", "--porcelain=v1", "-z", "--untracked-files=all"])?;
    Some(parse_status(root, &out))
}

fn parse_status(root: &Path, out: &str) -> Vec<Change> {
    let mut changes = Vec::new();
    let mut entries = out.split('\0').filter(|e| !e.is_empty());
    while let Some(entry) = entries.next() {
        if entry.len() < 4 {
            continue;
        }
        let (code, rel) = entry.split_at(3);
        let (x, y) = (code.as_bytes()[0], code.as_bytes()[1]);
        if x == b'R' || x == b'C' {
            entries.next(); // the original path of a rename or copy
        }
        let kind = match (x, y) {
            (b'?', b'?') => ChangeKind::Untracked,
            (b'U', _) | (_, b'U') | (b'A', b'A') | (b'D', b'D') => ChangeKind::Conflicted,
            (b'R', _) | (b'C', _) => ChangeKind::Renamed,
            (b'D', _) | (_, b'D') => ChangeKind::Deleted,
            (b'A', _) => ChangeKind::Added,
            _ => ChangeKind::Modified,
        };
        let rel = rel.trim_end_matches('/').to_string();
        changes.push(Change { path: root.join(native(&rel)), rel, kind });
    }
    changes.sort_by(|a, b| a.rel.to_lowercase().cmp(&b.rel.to_lowercase()));
    changes
}

/// The unified diff of one file against HEAD (staged and unstaged together).
pub fn diff(root: &Path, change: &Change) -> String {
    let rel = change.rel.as_str();
    let patch = match change.kind {
        // Not in the index yet: show the whole file as added.
        ChangeKind::Untracked => git(root, &["diff", "--no-color", "--no-index", "--", "/dev/null", rel]),
        _ => git(root, &["diff", "--no-color", "HEAD", "--", rel])
            // A repository without commits has no HEAD; compare with the index instead.
            .filter(|p| !p.is_empty())
            .or_else(|| git(root, &["diff", "--no-color", "--cached", "--", rel])),
    };
    patch.unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_porcelain_status() {
        let root = Path::new("/repo");
        let out = " M src/a.cs\0?? new.txt\0R  b2.cs\0b.cs\0D  gone.cs\0A  added.cs\0UU both.cs\0";
        let changes = parse_status(root, out);
        let kinds: Vec<_> = changes.iter().map(|c| (c.rel.as_str(), c.kind)).collect();
        assert_eq!(
            kinds,
            vec![
                ("added.cs", ChangeKind::Added),
                ("b2.cs", ChangeKind::Renamed),
                ("both.cs", ChangeKind::Conflicted),
                ("gone.cs", ChangeKind::Deleted),
                ("new.txt", ChangeKind::Untracked),
                ("src/a.cs", ChangeKind::Modified),
            ]
        );
        assert_eq!(changes[5].path, root.join("src/a.cs"));
    }
}

#[cfg(test)]
mod diff_tests {
    use gpui_kit::component::diff::DiffFile;

    #[test]
    fn the_diff_view_parses_git_patches() {
        let modified = "diff --git a/src/a.cs b/src/a.cs\nindex 8a34207..cb42782 100644\n--- a/src/a.cs\n+++ b/src/a.cs\n@@ -1,2 +1,2 @@\n line\n-old\n+new\n";
        let added = "diff --git a/n.txt b/n.txt\nnew file mode 100644\nindex 0000000..dfdfc8e\n--- /dev/null\n+++ b/n.txt\n@@ -0,0 +1 @@\n+hello\n";
        assert_eq!(DiffFile::parse(modified).unwrap().len(), 1);
        assert_eq!(DiffFile::parse(added).unwrap().len(), 1);
    }
}
