//! The little of git the IDE needs, through the `git` CLI: the working tree's
//! changes and a file's diff against HEAD.

use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use crate::paths::canonical;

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

/// A git command to run in `dir`, without input and without a console window.
fn command(dir: &Path, args: &[&str]) -> Command {
    let mut command = Command::new("git");
    command.arg("-C").arg(dir).args(args).stdin(Stdio::null());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        command.creation_flags(crate::process::CREATE_NO_WINDOW);
    }
    command
}

/// Run git in `dir`; stdout when it ran at all (some commands exit 1 on success).
fn git(dir: &Path, args: &[&str]) -> Option<String> {
    let output = command(dir, args).stderr(Stdio::null()).output().ok()?;
    (output.status.code().is_some_and(|c| c <= 1)).then(|| String::from_utf8_lossy(&output.stdout).into_owned())
}

/// Run git in `dir`; stdout on success, else git's error message.
fn git_checked(dir: &Path, args: &[&str]) -> Result<String, String> {
    let output = command(dir, args).output().map_err(|e| format!("Could not run git: {e}"))?;
    if output.status.success() {
        Ok(String::from_utf8_lossy(&output.stdout).into_owned())
    } else {
        let error = String::from_utf8_lossy(&output.stderr).trim().to_string();
        Err(if error.is_empty() { format!("git {} failed", args.join(" ")) } else { error })
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Worktree {
    pub path: PathBuf,
    /// The checked-out branch; `None` when detached.
    pub branch: Option<String>,
    /// Short commit, for detached worktrees.
    pub head: String,
}

/// The repository's worktrees (the main one first), skipping bare and pruned ones.
pub fn worktrees(root: &Path) -> Vec<Worktree> {
    git(root, &["worktree", "list", "--porcelain"]).map(|out| parse_worktrees(&out)).unwrap_or_default()
}

fn parse_worktrees(out: &str) -> Vec<Worktree> {
    let mut list = Vec::new();
    for block in out.split("\n\n") {
        let mut tree: Option<Worktree> = None;
        let mut skip = false;
        for line in block.lines() {
            if let Some(path) = line.strip_prefix("worktree ") {
                tree = Some(Worktree { path: native(path), branch: None, head: String::new() });
            } else if let (Some(t), Some(head)) = (tree.as_mut(), line.strip_prefix("HEAD ")) {
                t.head = head.chars().take(7).collect();
            } else if let (Some(t), Some(branch)) = (tree.as_mut(), line.strip_prefix("branch ")) {
                t.branch = Some(branch.strip_prefix("refs/heads/").unwrap_or(branch).to_string());
            } else if line == "bare" || line.starts_with("prunable") {
                skip = true;
            }
        }
        if let Some(tree) = tree.filter(|_| !skip) {
            list.push(tree);
        }
    }
    list
}

/// Local branches, most recently committed first.
pub fn branches(root: &Path) -> Vec<String> {
    git(root, &["for-each-ref", "--sort=-committerdate", "--format=%(refname:short)", "refs/heads"])
        .map(|out| out.lines().map(str::trim).filter(|l| !l.is_empty()).map(String::from).collect())
        .unwrap_or_default()
}

/// Check out `branch` in the worktree at `root`.
pub fn switch(root: &Path, branch: &str) -> Result<(), String> {
    git_checked(root, &["switch", branch]).map(|_| ())
}

/// Where `file` (inside some worktree of a repository) is in `worktree`, another
/// worktree of it: the same path relative to the worktree's top folder.
pub fn same_file_in_worktree(file: &Path, worktree: &Path) -> Option<PathBuf> {
    let dir = if file.is_dir() { file } else { file.parent()? };
    let root = repo_root(dir)?;
    // Git reports long, canonical paths; ours may be spelled differently (8.3 names,
    // symlinks), so compare canonical forms when the plain ones don't line up.
    let rel = match file.strip_prefix(&root) {
        Ok(rel) => rel.to_path_buf(),
        Err(_) => canonical(file)?.strip_prefix(canonical(&root)?).ok()?.to_path_buf(),
    };
    let candidate = worktree.join(rel);
    candidate.exists().then_some(candidate)
}

/// The checked-out branch (or short commit when detached) of the repository holding `dir`.
/// Read from the files, without starting git: it is asked for often.
pub fn current_branch(dir: &Path) -> Option<String> {
    // A `.git` without a readable HEAD (e.g. a stray folder left by Visual Studio) is skipped.
    dir.ancestors().find_map(|d| {
        let git = d.join(".git");
        let head = if git.is_dir() {
            git.join("HEAD")
        } else if git.is_file() {
            // A worktree: `.git` is a file pointing at its own git dir.
            let text = std::fs::read_to_string(&git).ok()?;
            let gitdir = PathBuf::from(text.trim().strip_prefix("gitdir:")?.trim());
            if gitdir.is_relative() { d.join(gitdir) } else { gitdir }.join("HEAD")
        } else {
            return None;
        };
        let head = std::fs::read_to_string(head).ok()?;
        let head = head.trim();
        Some(match head.strip_prefix("ref: refs/heads/") {
            Some(branch) => branch.to_string(),
            None => head.chars().take(7).collect(),
        })
    })
}

/// The top folder of the repository holding `dir`, if any.
pub fn repo_root(dir: &Path) -> Option<PathBuf> {
    let out = git(dir, &["rev-parse", "--show-toplevel"])?;
    let root = out.trim();
    (!root.is_empty()).then(|| native(root))
}

/// The folders below `dir` that git ignores (`target`, `node_modules`, ...), as
/// absolute paths; none outside a repository.
pub fn ignored_dirs(dir: &Path) -> Vec<PathBuf> {
    let Some(out) = git(dir, &["ls-files", "--others", "--ignored", "--exclude-standard", "--directory", "-z"]) else {
        return Vec::new();
    };
    out.split('\0').filter_map(|p| p.strip_suffix('/')).map(|p| dir.join(native(p))).collect()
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
    fn parses_worktree_list() {
        let out = "worktree /repo\nHEAD 1234567890abcdef\nbranch refs/heads/main\n\nworktree /wt/feature\nHEAD abcdef1234567890\nbranch refs/heads/feature/x\n\nworktree /wt/detached\nHEAD fedcba9876543210\ndetached\n\nworktree /wt/gone\nHEAD 1111111111111111\nbranch refs/heads/old\nprunable gitdir file points to non-existent location\n";
        let list = parse_worktrees(out);
        assert_eq!(list.len(), 3);
        assert_eq!(list[0].branch.as_deref(), Some("main"));
        assert_eq!(list[1].branch.as_deref(), Some("feature/x"));
        assert_eq!(list[2].branch, None);
        assert_eq!(list[2].head, "fedcba9");
    }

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

#[cfg(test)]
mod repo_tests {
    use super::{branches, current_branch, repo_root, same_file_in_worktree, switch, worktrees};
    use std::path::Path;
    use std::process::Command;

    fn run(dir: &Path, args: &[&str]) {
        let ok = Command::new("git").arg("-C").arg(dir).args(args).output().map(|o| o.status.success()).unwrap_or(false);
        assert!(ok, "git {args:?} failed");
    }

    #[test]
    fn worktrees_branches_and_switching_on_a_real_repository() {
        let base = std::env::temp_dir().join(format!("code-code-worktrees-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        let (repo, other) = (base.join("repo"), base.join("feature-wt"));
        std::fs::create_dir_all(repo.join("src")).unwrap();
        std::fs::write(repo.join("src/App.slnx"), "<Solution />").unwrap();
        run(&repo, &["init", "-q", "-b", "main"]);
        run(&repo, &["-c", "user.name=t", "-c", "user.email=t@t", "add", "."]);
        run(&repo, &["-c", "user.name=t", "-c", "user.email=t@t", "commit", "-q", "-m", "init"]);
        run(&repo, &["branch", "spare"]);
        run(&repo, &["worktree", "add", "-q", "-b", "feature", other.to_str().unwrap()]);

        let root = repo_root(&repo.join("src")).unwrap();
        let list = worktrees(&root);
        assert_eq!(list.len(), 2);
        assert_eq!(list[1].branch.as_deref(), Some("feature"));
        let mut names = branches(&root);
        names.sort();
        assert_eq!(names, ["feature", "main", "spare"]);

        // The solution at the same place in the other worktree.
        let mapped = same_file_in_worktree(&repo.join("src").join("App.slnx"), &list[1].path).unwrap();
        assert!(mapped.ends_with(Path::new("src").join("App.slnx")) && mapped.starts_with(&list[1].path));

        assert!(switch(&root, "spare").is_ok());
        // A branch checked out in another worktree cannot be switched to; git says why.
        let error = switch(&root, "feature").unwrap_err();
        assert!(error.contains("feature"), "{error}");
        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn finds_branch_past_stray_git_folders_and_in_worktrees() {
        let root = std::env::temp_dir().join(format!("code-code-git-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let src = root.join("src");
        std::fs::create_dir_all(root.join(".git")).unwrap();
        std::fs::create_dir_all(src.join(".git")).unwrap();
        std::fs::write(root.join(".git/HEAD"), "ref: refs/heads/feature/x\n").unwrap();
        assert_eq!(current_branch(&src).as_deref(), Some("feature/x"));

        let worktree = root.join("wt");
        let gitdir = root.join(".git/worktrees/wt");
        std::fs::create_dir_all(&worktree).unwrap();
        std::fs::create_dir_all(&gitdir).unwrap();
        std::fs::write(gitdir.join("HEAD"), "ref: refs/heads/other\n").unwrap();
        std::fs::write(worktree.join(".git"), format!("gitdir: {}\n", gitdir.display())).unwrap();
        assert_eq!(current_branch(&worktree).as_deref(), Some("other"));
        let _ = std::fs::remove_dir_all(&root);
    }
}
