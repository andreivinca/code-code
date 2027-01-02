//! The little of git the IDE needs, through the `git` CLI: the working tree's
//! changes, a file's diff against HEAD, reverting a change, and the branches and
//! worktrees.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use serde::{Deserialize, Serialize};

use crate::paths::canonical;
use crate::process;

mod compare;
mod revert;

pub(crate) use compare::compare;
pub use compare::{Comparison, DiffRange};
pub use revert::{Reviewed, revert, revert_reviewed, revert_versions};

/// What lists the working tree's changes, in the form [`parse_status`] reads.
const STATUS: [&str; 4] = ["status", "--porcelain=v1", "-z", "--untracked-files=all"];

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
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

    /// Its name for programs: agents, and the phone.
    pub fn name(self) -> &'static str {
        match self {
            ChangeKind::Modified => "modified",
            ChangeKind::Added => "added",
            ChangeKind::Deleted => "deleted",
            ChangeKind::Renamed => "renamed",
            ChangeKind::Untracked => "untracked",
            ChangeKind::Conflicted => "conflicted",
        }
    }

    /// The kind `name` names ([`Self::name`]).
    pub fn named(name: &str) -> Option<Self> {
        let kinds = [ChangeKind::Modified, ChangeKind::Added, ChangeKind::Deleted, ChangeKind::Renamed, ChangeKind::Untracked, ChangeKind::Conflicted];
        kinds.into_iter().find(|kind| kind.name() == name)
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Change {
    /// Absolute path of the file (the new path of a rename).
    pub path: PathBuf,
    /// Path relative to the repository root, with `/` separators.
    pub rel: String,
    pub kind: ChangeKind,
    /// The path before a rename, relative to the repository root, with `/` separators.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub original: Option<String>,
    /// The versions its diff is between; `None` for a change of the working tree, whose
    /// diff is against HEAD and which alone can be reverted.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub range: Option<DiffRange>,
}

/// A git command to run in `dir`, without input and without a console window.
fn command(dir: &Path, args: &[&str]) -> Command {
    let mut command = process::command("git");
    command.arg("-C").arg(dir).args(args);
    command
}

/// Run git in `dir`; stdout when it ran at all (some commands exit 1 on success).
fn git(dir: &Path, args: &[&str]) -> Option<String> {
    git_raw(dir, args).map(|out| String::from_utf8_lossy(&out).into_owned())
}

/// Run git in `dir`; stdout's bytes, as git wrote them, when it ran at all.
fn git_raw(dir: &Path, args: &[&str]) -> Option<Vec<u8>> {
    let output = command(dir, args).stderr(Stdio::null()).output().ok()?;
    (output.status.code().is_some_and(|c| c <= 1)).then_some(output.stdout)
}

/// Run git in `dir`; stdout on success, else git's error message.
fn git_checked(dir: &Path, args: &[&str]) -> Result<String, String> {
    git_bytes(dir, args).map(|out| String::from_utf8_lossy(&out).into_owned())
}

/// Run git in `dir`; stdout's bytes, as git wrote them, on success, else git's
/// error message.
fn git_bytes(dir: &Path, args: &[&str]) -> Result<Vec<u8>, String> {
    let output = command(dir, args).output().map_err(|e| format!("Could not run git: {e}"))?;
    if output.status.success() {
        Ok(output.stdout)
    } else {
        let error = String::from_utf8_lossy(&output.stderr).trim().to_string();
        if error.is_empty() {
            Err(format!("git {} failed", args.join(" ")))
        } else {
            Err(error)
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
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
    let _switch = code_code_checkout::Lease::switch(root)
        .map_err(|error| format!("Cannot switch branches in {} while an agent works there or the checkout is locked: {error}", root.display()))?;
    git_checked(root, &["switch", "--", branch]).map(|_| ())
}

/// Where `file` (inside some worktree of a repository) is in `worktree`, another
/// worktree of it: the same path relative to the worktree's top folder.
pub fn same_file_in_worktree(file: &Path, worktree: &Path) -> Option<PathBuf> {
    let dir = if file.is_dir() {
        file
    } else {
        file.parent()?
    };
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
            d.join(gitdir).join("HEAD")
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

/// What the checkout holding a folder has checked out, as a new worktree would start
/// from it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CheckedOut {
    /// The folder is in no repository.
    Nothing,
    /// A branch with at least one commit.
    Branch { root: PathBuf, branch: String },
    /// A detached HEAD, or a branch with no commit yet: nothing a worktree can start from.
    NoBranch { root: PathBuf },
}

/// What the checkout holding `dir` has checked out; an error when git could not run.
pub fn checked_out(dir: &Path) -> Result<CheckedOut, String> {
    let run = |args: &[&str]| command(dir, args).output().map_err(|e| format!("Could not run git: {e}"));
    let top = run(&["rev-parse", "--show-toplevel"])?;
    if !top.status.success() {
        return Ok(CheckedOut::Nothing);
    }
    let root = native(String::from_utf8_lossy(&top.stdout).trim());
    let branch = run(&["symbolic-ref", "-q", "--short", "HEAD"])?;
    let commit = run(&["rev-parse", "-q", "--verify", "HEAD^{commit}"])?;
    let branch = String::from_utf8_lossy(&branch.stdout).trim().to_string();
    if branch.is_empty() || !commit.status.success() {
        return Ok(CheckedOut::NoBranch { root });
    }
    Ok(CheckedOut::Branch { root, branch })
}

/// Ignored folders are pruned. Individually ignored files stay editable in
/// Explorer, but cannot introduce projects. Restrict a patch to its paths.
pub(crate) fn ignored_under(dir: &Path, paths: &[PathBuf]) -> (Vec<PathBuf>, std::collections::HashSet<PathBuf>) {
    let mut args = vec!["--literal-pathspecs", "ls-files", "--others", "--ignored", "--exclude-standard", "--directory", "-z", "--"];
    args.extend(paths.iter().filter_map(|p| p.strip_prefix(dir).ok()?.to_str()));
    let mut folders = Vec::new();
    let mut files = std::collections::HashSet::new();
    if let Some(out) = git(dir, &args) {
        for name in out.split_terminator('\0') {
            if let Some(folder) = name.strip_suffix('/') {
                folders.push(dir.join(native(folder)));
            } else {
                files.insert(dir.join(native(name)));
            }
        }
    }
    (folders, files)
}

/// A file of a checkout, as Git lists it.
pub(crate) struct CheckoutFile {
    pub path: PathBuf,
    pub executable: bool,
    /// Whether it is the folder of a submodule.
    pub is_submodule: bool,
}

/// The files below `dir`, in a checkout, that Git knows or would add, those deleted since too.
pub(crate) fn files(dir: &Path) -> Result<Vec<CheckoutFile>, String> {
    let known = git_bytes(dir, &["ls-files", "--stage", "-z"])?;
    let added = git_bytes(dir, &["ls-files", "--others", "--exclude-standard", "-z"])?;
    let entries = |out: &[u8]| -> Vec<Vec<u8>> { out.split(|byte| *byte == 0).filter(|entry| !entry.is_empty()).map(<[u8]>::to_vec).collect() };
    let mut files: Vec<CheckoutFile> = Vec::new();
    for entry in entries(&known) {
        // `<mode> <object> <stage>`, a tab, then the path.
        let Some(tab) = entry.iter().position(|byte| *byte == b'\t') else {
            continue;
        };
        let path = dir.join(raw_path(&entry[tab + 1..]));
        // A file in conflict is listed once for each version.
        if files.last().is_none_or(|last| last.path != path) {
            files.push(CheckoutFile { path, executable: entry.starts_with(b"100755"), is_submodule: entry.starts_with(b"160000") });
        }
    }
    files.extend(entries(&added).iter().map(|name| CheckoutFile { path: dir.join(raw_path(name)), executable: false, is_submodule: false }));
    Ok(files)
}

/// The path Git wrote as `name`, which on Unix may be no text.
#[cfg(unix)]
fn raw_path(name: &[u8]) -> PathBuf {
    use std::os::unix::ffi::OsStrExt as _;
    PathBuf::from(std::ffi::OsStr::from_bytes(name))
}

#[cfg(not(unix))]
fn raw_path(name: &[u8]) -> PathBuf {
    native(&String::from_utf8_lossy(name))
}

/// Git prints `/` even on Windows; use the platform's separator so paths compare
/// equal to the ones the explorer and the editor tabs hold.
fn native(path: &str) -> PathBuf {
    PathBuf::from(path.replace('/', std::path::MAIN_SEPARATOR_STR))
}

/// Changed, added, deleted and untracked files of the working tree, staged or not.
pub fn status(root: &Path) -> Option<Vec<Change>> {
    let out = git_raw(root, &STATUS)?;
    Some(parse_status(root, &out))
}

fn parse_status(root: &Path, out: &[u8]) -> Vec<Change> {
    listed(root, out).into_iter().map(|listed| listed.change).collect()
}

/// A change as git listed it, and whether its paths are exactly what git wrote:
/// a path that isn't UTF-8 shows with replacement characters, which name
/// another file, if any.
struct Listed {
    change: Change,
    exact: bool,
}

/// The changes `git status` wrote (`out`, as [`STATUS`] asks for them).
fn listed(root: &Path, out: &[u8]) -> Vec<Listed> {
    let mut changes = Vec::new();
    let mut entries = out.split(|byte| *byte == 0).filter(|e| !e.is_empty());
    while let Some(entry) = entries.next() {
        if entry.len() < 4 {
            continue;
        }
        let (code, rel) = entry.split_at(3);
        let (x, y) = (code[0], code[1]);
        let original = match x {
            b'R' => entries.next().map(text_path),
            b'C' => {
                entries.next(); // the original of a copy, which stays as it is
                None
            }
            _ => None,
        };
        let kind = match (x, y) {
            (b'?', b'?') => ChangeKind::Untracked,
            (b'U', _) | (_, b'U') | (b'A', b'A') | (b'D', b'D') => ChangeKind::Conflicted,
            (b'R', _) | (b'C', _) => ChangeKind::Renamed,
            (b'D', _) | (_, b'D') => ChangeKind::Deleted,
            (b'A', _) => ChangeKind::Added,
            _ => ChangeKind::Modified,
        };
        let (rel, exact) = text_path(rel);
        let exact = exact && original.as_ref().is_none_or(|(_, exact)| *exact);
        let original = original.map(|(original, _)| original);
        changes.push(Listed { change: Change { path: root.join(native(&rel)), rel, kind, original, range: None }, exact });
    }
    changes.sort_by_key(|listed| listed.change.rel.to_lowercase());
    changes
}

/// The path git wrote as `bytes`, without a folder's `/`, as text, and whether
/// that text is exactly what git wrote.
fn text_path(bytes: &[u8]) -> (String, bool) {
    let bytes = bytes.strip_suffix(b"/").unwrap_or(bytes);
    match std::str::from_utf8(bytes) {
        Ok(text) => (text.to_owned(), true),
        Err(_) => (String::from_utf8_lossy(bytes).into_owned(), false),
    }
}

/// The unified diff of one file against HEAD (staged and unstaged together).
/// A change with a range has its diff in it, or why git cannot compare it.
pub fn diff(root: &Path, change: &Change) -> String {
    diff_with_context(root, change, None).unwrap_or_else(|error| error)
}

/// Use Git's configured context unless the caller chose a line count.
/// An error when git cannot compare the change's range.
pub fn diff_with_context(root: &Path, change: &Change, context: Option<u16>) -> Result<String, String> {
    let unified = context.map(|lines| format!("--unified={lines}"));
    if let Some(range) = &change.range {
        return range.patch(root, change, unified.as_deref());
    }
    let run = |args: &[&str]| {
        let mut command = vec!["diff", "--no-color"];
        command.extend(unified.as_deref());
        command.extend_from_slice(args);
        git(root, &command)
    };
    let rel = change.rel.as_str();
    let patch = match change.kind {
        // Not in the index yet: show the whole file as added.
        ChangeKind::Untracked => run(&["--no-index", "--", "/dev/null", rel]),
        _ => run(&["HEAD", "--", rel])
            // A repository without commits has no HEAD; compare with the index instead.
            .filter(|p| !p.is_empty())
            .or_else(|| run(&["--cached", "--", rel])),
    };
    Ok(patch.unwrap_or_default())
}

/// Bound a single-file preview for transfer and for the phone's row layout.
/// Keep complete lines, even for a generated file with a very long line.
pub fn diff_preview(patch: &str) -> &str {
    const BYTES: usize = 512 * 1024;
    const LINES: usize = 2000;
    let mut end = 0;
    for line in patch.split_inclusive('\n').take(LINES) {
        if end + line.len() > BYTES {
            break;
        }
        end += line.len();
    }
    &patch[..end]
}

/// A row of the tree of a repository's changes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ChangeNode {
    /// A folder: its path in the repository ("src/Api/"), what its row says
    /// ("src/Api", a chain of folders of one child each), and what is in it.
    Folder { path: String, label: String, children: Vec<ChangeNode> },
    /// A changed file: the index it came with, and its name.
    File { ix: usize, name: String },
}

/// The folders and files of the changed files at `paths` (relative to the
/// repository, with `/` separators), each with an index of its caller's:
/// folders first, by name, then files in the order given; a chain of folders
/// with one child each is one row ("src/Api/Controllers"), as in VS Code.
pub fn change_tree<'a>(paths: impl IntoIterator<Item = (usize, &'a str)>) -> Vec<ChangeNode> {
    #[derive(Default)]
    struct Dir {
        dirs: BTreeMap<String, Dir>,
        files: Vec<(String, usize)>,
    }
    let mut top = Dir::default();
    for (ix, path) in paths {
        let mut parts: Vec<&str> = path.split('/').collect();
        let name = parts.pop().unwrap_or_default().to_owned();
        let mut dir = &mut top;
        for part in parts {
            dir = dir.dirs.entry(part.to_owned()).or_default();
        }
        dir.files.push((name, ix));
    }
    fn nodes(dir: Dir, prefix: &str) -> Vec<ChangeNode> {
        let mut out = Vec::new();
        for (name, mut sub) in dir.dirs {
            let mut label = name;
            while sub.files.is_empty() && sub.dirs.len() == 1 {
                let (next, inner) = sub.dirs.into_iter().next().unwrap_or_default();
                label = format!("{label}/{next}");
                sub = inner;
            }
            let path = format!("{prefix}{label}/");
            let children = nodes(sub, &path);
            out.push(ChangeNode::Folder { path, label, children });
        }
        out.extend(dir.files.into_iter().map(|(name, ix)| ChangeNode::File { ix, name }));
        out
    }
    nodes(top, "")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn changes_keep_the_names_agents_know() {
        for name in ["modified", "added", "deleted", "renamed", "untracked", "conflicted"] {
            let kind = ChangeKind::named(name).unwrap();
            assert_eq!((kind.name(), format!("{kind:?}").to_lowercase().as_str()), (name, name));
        }
        assert_eq!(ChangeKind::named("copied"), None);
    }

    #[test]
    fn diff_previews_end_at_complete_lines() {
        let full = "+ș\n".repeat(2000);
        assert_eq!(diff_preview(&format!("{full}-more")), full);
        assert_eq!(diff_preview(&format!("@@\n+{}", "ș".repeat(256 * 1024))), "@@\n");
        assert_eq!(diff_preview("+last"), "+last");
    }

    #[test]
    fn a_chain_of_single_folders_is_one_row_and_folders_come_first() {
        let paths = ["README.md", "src/Api/Controllers/A.cs", "src/Api/Controllers/B.cs"];
        let tree = change_tree(paths.into_iter().enumerate());
        let file = |ix: usize, name: &str| ChangeNode::File { ix, name: name.to_owned() };
        let folder = ChangeNode::Folder { path: "src/Api/Controllers/".to_owned(), label: "src/Api/Controllers".to_owned(), children: vec![file(1, "A.cs"), file(2, "B.cs")] };
        assert_eq!(tree, vec![folder, file(0, "README.md")]);
    }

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
        let changes = parse_status(root, out.as_bytes());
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
        assert_eq!(changes[1].original.as_deref(), Some("b.cs"));
    }
}

#[cfg(test)]
mod repo_tests {
    use super::{ChangeKind, branches, current_branch, repo_root, revert, same_file_in_worktree, status, switch, worktrees};
    use std::path::Path;
    use std::process::Command;

    fn run(dir: &Path, args: &[&str]) {
        let ok = Command::new("git").arg("-C").arg(dir).args(args).output().map(|o| o.status.success()).unwrap_or(false);
        assert!(ok, "git {args:?} failed");
    }

    #[test]
    fn comparisons_use_the_common_ancestor_or_the_two_turn_checkpoints() {
        use super::{Comparison, compare, diff, git_checked};

        let repo = std::env::temp_dir().join(format!("code-code-compare-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&repo);
        std::fs::create_dir_all(&repo).unwrap();
        run(&repo, &["init", "-q", "-b", "main"]);
        let commit = || {
            run(&repo, &["add", "."]);
            run(&repo, &["-c", "user.name=t", "-c", "user.email=t@t", "commit", "-q", "-m", "snapshot"]);
            git_checked(&repo, &["rev-parse", "HEAD"]).unwrap().trim().to_owned()
        };
        std::fs::write(repo.join("edit.txt"), "before").unwrap();
        std::fs::write(repo.join("first.txt"), "rename").unwrap();
        let before = commit();
        run(&repo, &["branch", "feature"]);
        std::fs::write(repo.join("main-only.txt"), "main").unwrap();
        commit();
        run(&repo, &["switch", "feature"]);
        run(&repo, &["mv", "first.txt", "new name.txt"]);
        std::fs::write(repo.join("edit.txt"), "after").unwrap();
        let after = commit();
        std::fs::write(repo.join("edit.txt"), "later").unwrap();
        std::fs::write(repo.join("scratch.txt"), "scratch").unwrap();
        let local = status(&repo).unwrap();
        let branch = compare(&repo, Comparison::Branch("main".into()), &local).unwrap();
        assert_eq!(branch.iter().map(|c| c.rel.as_str()).collect::<Vec<_>>(), ["edit.txt", "new name.txt", "scratch.txt"]);
        assert!(diff(&repo, &branch[0]).contains("+later"));
        assert!(diff(&repo, &branch[2]).contains("+scratch"));
        let turn = compare(&repo, Comparison::Turn { before: before.clone(), after: after.clone() }, &local).unwrap();
        assert_eq!(turn.len(), 2);
        let patch = diff(&repo, &turn[0]);
        assert!(patch.contains("-before") && patch.contains("+after") && !patch.contains("later"));
        assert_eq!(turn[1].original.as_deref(), Some("first.txt"));
        assert!(diff(&repo, &turn[1]).contains("rename from first.txt"));
        assert!(revert(&repo, &turn[0]).is_err());
        assert_eq!(std::fs::read_to_string(repo.join("edit.txt")).unwrap(), "later");

        // A separate edit between the two turns must not be shown as an addition.
        let between = commit();
        std::fs::write(repo.join("edit.txt"), "final").unwrap();
        let end = commit();
        let mut file = turn[0].clone();
        file.range = Some(super::DiffRange::Turns(vec![(before, after), (between, end)]));
        let patch = diff(&repo, &file);
        assert_eq!(patch.matches("diff --git").count(), 2);
        assert!(patch.contains("+after") && patch.contains("+final") && !patch.contains("+later"));
        let _ = std::fs::remove_dir_all(&repo);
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

        let turn = code_code_checkout::Lease::turn(&root).unwrap();
        assert!(switch(&root, "spare").is_err());
        drop(turn);
        assert!(switch(&root, "spare").is_ok());
        // A branch checked out in another worktree cannot be switched to; git says why.
        let error = switch(&root, "feature").unwrap_err();
        assert!(error.contains("feature"), "{error}");
        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn reverting_brings_back_what_head_has_and_deletes_what_it_has_not() {
        let repo = std::env::temp_dir().join(format!("code-code-revert-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&repo);
        std::fs::create_dir_all(&repo).unwrap();
        for name in ["changed.txt", "gone.txt", "moved.txt"] {
            std::fs::write(repo.join(name), name).unwrap();
        }
        run(&repo, &["init", "-q", "-b", "main"]);
        run(&repo, &["add", "."]);
        run(&repo, &["-c", "user.name=t", "-c", "user.email=t@t", "commit", "-q", "-m", "init"]);
        std::fs::write(repo.join("changed.txt"), "edited").unwrap();
        std::fs::remove_file(repo.join("gone.txt")).unwrap();
        run(&repo, &["mv", "moved.txt", "renamed.txt"]);
        std::fs::write(repo.join("added.txt"), "added").unwrap();
        run(&repo, &["add", "added.txt"]);
        std::fs::write(repo.join("untracked.txt"), "new").unwrap();

        let changes = status(&repo).unwrap();
        assert_eq!(changes.iter().find(|change| change.rel == "renamed.txt").map(|change| change.kind), Some(ChangeKind::Renamed));
        for change in &changes {
            revert(&repo, change).unwrap();
        }
        assert_eq!(status(&repo).unwrap(), vec![]);
        assert_eq!(std::fs::read_to_string(repo.join("changed.txt")).unwrap(), "changed.txt");
        assert!(repo.join("gone.txt").exists() && repo.join("moved.txt").exists());
        assert!(!repo.join("renamed.txt").exists() && !repo.join("added.txt").exists() && !repo.join("untracked.txt").exists());
        let _ = std::fs::remove_dir_all(&repo);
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
