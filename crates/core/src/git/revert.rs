//! Reverting changes of a working tree. A batch is checked whole before anything
//! is written, and each change again just before it is: paths are taken
//! literally and exactly as git wrote them, never through a file in a folder's
//! place or onto a folder, a rename never overwrites what has taken its
//! original's place, and a change reverted by its version is refused once
//! anything of it changed since it was looked at.

use std::collections::BTreeMap;
use std::fs::Metadata;
use std::io::{ErrorKind, Read as _};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, PoisonError};

use sha2::{Digest as _, Sha256};

use super::{Change, Listed, STATUS, command, git_bytes, git_checked, listed, native};
use crate::hex::hex;
use crate::paths::canonical_or_normalized;

/// The lock of each working tree reverted so far: one revert at a time in a
/// working tree, so that two never check the same files and then both write them.
static WORKTREES: Mutex<BTreeMap<PathBuf, Arc<Mutex<()>>>> = Mutex::new(BTreeMap::new());

/// How many paths one git command is given at most, well clear of the
/// system's limit on a command line.
const PATHS_PER_COMMAND: usize = 256;

/// What starts a version of [`revert_versions`]: the encoding it was made with.
const VERSION_PREFIX: &str = "v1:";

/// The records git lists for paths, by path as git wrote it: what each record
/// says before the path (`<mode> <object> <stage>` in the index, `<mode>
/// <type> <object>` in a commit), several for a path in conflict.
type Entries = BTreeMap<Vec<u8>, Vec<String>>;

/// A change chosen to be reverted, as whoever chose it saw it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Reviewed {
    /// Its record from a listing: refused when the change at its path is no
    /// longer of its kind, or is the rename of another original.
    Change(Change),
    /// The change at `rel` (relative to the repository, with `/` separators)
    /// with the version [`revert_versions`] gave it: refused when anything of
    /// it changed since.
    Version { rel: String, version: String },
}

impl Reviewed {
    fn rel(&self) -> &str {
        match self {
            Reviewed::Change(change) => &change.rel,
            Reviewed::Version { rel, .. } => rel,
        }
    }
}

/// Reverting one change, as its batch was checked.
struct Operation<'a> {
    change: &'a Change,
    /// The change's version when its batch was checked: it is written only
    /// while it still has it.
    version: String,
    /// Its paths HEAD or the index has, which go back to what HEAD has together.
    tracked: Vec<&'a str>,
    /// Its paths only on the disk, which are deleted.
    untracked: Vec<&'a str>,
}

/// Undo `change` of the working tree at `root`, staged and unstaged alike: the file goes
/// back to what HEAD has, and one HEAD doesn't have (new, untracked, a rename's new
/// name) is deleted. A rename's original comes back.
pub fn revert(root: &Path, change: &Change) -> Result<(), String> {
    revert_reviewed(root, &[Reviewed::Change(change.clone())])
}

/// Undo the `reviewed` changes of the working tree at `root`, as [`revert`] does
/// one, once all of them are checked against the changes as they are now:
/// nothing is written when one of them changed since it was looked at, when two
/// touch the same path, when a rename's original has a file in its place, or
/// when a path isn't a file's place any more. Each change is checked again just
/// before it is written; a failure names what was reverted before it, and
/// nothing after it is written.
pub fn revert_reviewed(root: &Path, reviewed: &[Reviewed]) -> Result<(), String> {
    if reviewed.is_empty() {
        return Err("Nothing to revert".into());
    }
    let worktree = worktree_lock(root);
    let _alone = worktree.lock().unwrap_or_else(PoisonError::into_inner);
    let listed = listed(root, &git_bytes(root, &STATUS)?);
    let head = head(root)?;
    let operations = prepare(root, &listed, head.as_deref(), reviewed)?;
    let mut done: Vec<&str> = Vec::new();
    for operation in &operations {
        if let Err(error) = still(root, head.as_deref(), operation).and_then(|()| write(root, head.as_deref(), operation)) {
            if done.is_empty() {
                return Err(error);
            }
            return Err(format!("{error} ({} reverted before it)", done.join(", ")));
        }
        done.push(&operation.change.rel);
    }
    Ok(())
}

/// The version of each of `changes` of the working tree at `root` (as
/// [`super::status`] lists them) to revert it by ([`Reviewed::Version`]), or
/// why it has none. A version covers the commit HEAD is at and, for the
/// change's path and a rename's original, what the index and the disk hold.
pub fn revert_versions(root: &Path, changes: &[Change]) -> Result<Vec<Result<String, String>>, String> {
    let listed = listed(root, &git_bytes(root, &STATUS)?);
    let head = head(root)?;
    let index = index(root)?;
    let paths: Vec<&str> = changes.iter().flat_map(affected).collect();
    let committed = committed(root, head.as_deref(), &paths)?;
    Ok(changes.iter().map(|change| only(&listed, &change.rel).and_then(|_| version(root, head.as_deref(), &index, &committed, change))).collect())
}

/// The lock of the working tree at `root`.
fn worktree_lock(root: &Path) -> Arc<Mutex<()>> {
    let mut locks = WORKTREES.lock().unwrap_or_else(PoisonError::into_inner);
    locks.entry(canonical_or_normalized(root)).or_default().clone()
}

/// The commit HEAD is at; `None` in a repository without commits yet. A HEAD
/// that can't be read is an error, never taken for one without commits.
fn head(root: &Path) -> Result<Option<String>, String> {
    let output = command(root, &["rev-parse", "--verify", "--quiet", "HEAD^{commit}"]).output().map_err(|error| format!("Could not run git: {error}"))?;
    if output.status.success() {
        return Ok(Some(String::from_utf8_lossy(&output.stdout).trim().to_owned()));
    }
    let branch = git_checked(root, &["symbolic-ref", "--quiet", "HEAD"]).map_err(|_| "git can't read the repository's HEAD".to_string())?;
    let unborn = command(root, &["show-ref", "--verify", "--quiet", branch.trim()]).output().is_ok_and(|output| output.status.code() == Some(1));
    if unborn {
        Ok(None)
    } else {
        Err("git can't read the repository's HEAD".into())
    }
}

/// The paths reverting `change` writes: a rename's original, then the change's own.
fn affected(change: &Change) -> impl Iterator<Item = &str> {
    change.original.as_deref().into_iter().chain([change.rel.as_str()])
}

/// The change git lists now at `rel`: the only one there, its paths exactly
/// as git wrote them.
fn only<'a>(listed: &'a [Listed], rel: &str) -> Result<&'a Change, String> {
    let mut found = listed.iter().filter(|listed| listed.change.rel == rel);
    match (found.next(), found.next()) {
        (None, _) => Err(format!("{rel} has no change any more: nothing was reverted. Look at the changes again.")),
        (Some(_), Some(_)) => Err(format!("git lists {rel} twice, as staged and as it is now: revert it on the computer.")),
        (Some(listed), None) if !listed.exact => Err(format!("{rel} isn't the name git gave, which isn't text: revert it on the computer.")),
        (Some(listed), None) => Ok(&listed.change),
    }
}

/// The operations that revert `reviewed`, checked against `listed`, the
/// working tree's changes now, and HEAD at `head`.
fn prepare<'a>(root: &Path, listed: &'a [Listed], head: Option<&str>, reviewed: &[Reviewed]) -> Result<Vec<Operation<'a>>, String> {
    let mut picked = Vec::new();
    for item in reviewed {
        let rel = item.rel();
        let change = only(listed, rel)?;
        if let Reviewed::Change(seen) = item
            && (seen.range.is_some() || seen.kind != change.kind || seen.original != change.original)
        {
            return Err(stale(rel));
        }
        picked.push(change);
    }
    let mut paths: Vec<&str> = Vec::new();
    for path in picked.iter().flat_map(|change| affected(change)) {
        if paths.iter().any(|other| overlaps(other, path)) {
            return Err(format!("{path} is in the revert twice: nothing was reverted."));
        }
        paths.push(path);
    }
    let index = index(root)?;
    for change in &picked {
        if let Some(original) = &change.original
            && (index.contains_key(original.as_bytes()) || on_disk(root, original)?.is_some())
        {
            return Err(format!("{original} holds a file again since {} was renamed from it: nothing was reverted. Move it away first.", change.rel));
        }
    }
    let committed = committed(root, head, &paths)?;
    let mut operations = Vec::new();
    for (item, change) in reviewed.iter().zip(picked) {
        let version = version(root, head, &index, &committed, change)?;
        if let Reviewed::Version { version: seen, .. } = item
            && *seen != version
        {
            return Err(stale(&change.rel));
        }
        let mut operation = Operation { change, version, tracked: Vec::new(), untracked: Vec::new() };
        for path in affected(change) {
            match committed.get(path.as_bytes()).and_then(|records| records.first()).map(|record| record.split_whitespace().nth(1)) {
                Some(Some("blob")) => operation.tracked.push(path),
                Some(_) => return Err(format!("{path} isn't a file in the last commit: nothing was reverted.")),
                None if index.contains_key(path.as_bytes()) => {
                    if head.is_none() && edited_since_staged(root, path)? {
                        return Err(format!("{path} was edited since it was staged, in a repository without commits: nothing was reverted. Revert it on the computer."));
                    }
                    operation.tracked.push(path);
                }
                None if on_disk(root, path)?.is_some() => operation.untracked.push(path),
                None => {}
            }
        }
        operations.push(operation);
    }
    Ok(operations)
}

/// What refuses a revert of the change at `rel` that moved on since it was looked at.
fn stale(rel: &str) -> String {
    format!("{rel} changed since it was looked at: nothing was reverted. Look at the changes again.")
}

/// Whether reverting `a` and `b` would write the same file: the same path, or
/// one inside the other.
fn overlaps(a: &str, b: &str) -> bool {
    let inside = |inner: &str, outer: &str| inner.strip_prefix(outer).is_some_and(|rest| rest.starts_with('/'));
    a == b || inside(a, b) || inside(b, a)
}

/// Whether the file at `path` differs from what the index holds for it.
fn edited_since_staged(root: &Path, path: &str) -> Result<bool, String> {
    let status = command(root, &["--literal-pathspecs", "diff", "--quiet", "--", path]).status().map_err(|error| format!("Could not run git: {error}"))?;
    match status.code() {
        Some(0) => Ok(false),
        Some(1) => Ok(true),
        _ => Err(format!("git can't compare {path} with what is staged")),
    }
}

/// Whether `operation` is still as its batch was checked: HEAD at `head`, and
/// its change at the version it was checked at.
fn still(root: &Path, head: Option<&str>, operation: &Operation) -> Result<(), String> {
    let rel = &operation.change.rel;
    if self::head(root)?.as_deref() != head {
        return Err(format!("HEAD moved while the revert ran: {rel} and what follows it weren't reverted."));
    }
    let paths: Vec<&str> = affected(operation.change).collect();
    let now = version(root, head, &index(root)?, &committed(root, head, &paths)?, operation.change)?;
    if now != operation.version {
        return Err(format!("{rel} changed while the revert ran: it and what follows it weren't reverted."));
    }
    Ok(())
}

/// Write `operation` in the working tree at `root`, HEAD at `head`.
fn write(root: &Path, head: Option<&str>, operation: &Operation) -> Result<(), String> {
    let deleted: Vec<&str> = match head {
        Some(commit) => {
            if !operation.tracked.is_empty() {
                let source = format!("--source={commit}");
                let mut args = vec!["--literal-pathspecs", "restore", source.as_str(), "--staged", "--worktree", "--"];
                args.extend(&operation.tracked);
                git_checked(root, &args)?;
            }
            operation.untracked.clone()
        }
        None => {
            if !operation.tracked.is_empty() {
                let mut args = vec!["--literal-pathspecs", "rm", "--cached", "--quiet", "--"];
                args.extend(&operation.tracked);
                git_checked(root, &args)?;
            }
            operation.tracked.iter().chain(&operation.untracked).copied().collect()
        }
    };
    for path in deleted {
        match std::fs::remove_file(root.join(native(path))) {
            Ok(()) => {}
            Err(error) if error.kind() == ErrorKind::NotFound => {}
            Err(error) => return Err(format!("Could not delete {path}: {error}")),
        }
    }
    Ok(())
}

/// The version of `change`: a digest of where it is, HEAD's commit, the
/// change's record, and the commit's, the index's and the disk's state of
/// each path it affects; why it has none when a path isn't a file's place
/// ([`placed`]).
fn version(root: &Path, head: Option<&str>, index: &Entries, committed: &Entries, change: &Change) -> Result<String, String> {
    let mut digest = Sha256::new();
    field(&mut digest, b"code-code revert");
    field(&mut digest, root.as_os_str().as_encoded_bytes());
    field(&mut digest, head.unwrap_or("unborn").as_bytes());
    field(&mut digest, change.kind.letter().as_bytes());
    field(&mut digest, change.rel.as_bytes());
    field(&mut digest, change.original.as_deref().unwrap_or("").as_bytes());
    for path in affected(change) {
        placed(root, index, path)?;
        field(&mut digest, path.as_bytes());
        field(&mut digest, committed.get(path.as_bytes()).map(|records| records.join("\n")).unwrap_or_default().as_bytes());
        field(&mut digest, index.get(path.as_bytes()).map(|records| records.join("\n")).unwrap_or_default().as_bytes());
        disk_state(&mut digest, root, path)?;
    }
    Ok(format!("{VERSION_PREFIX}{}", hex(&digest.finalize())))
}

/// Whether reverting `path` writes that one file and nothing else: none of
/// its folders is a file or a link, on the disk or in `index`, and at it is
/// nothing, a file or a link, with nothing of `index` inside it.
fn placed(root: &Path, index: &Entries, path: &str) -> Result<(), String> {
    let mut folder = String::new();
    let mut on_the_disk = true;
    let folders = path.split('/').collect::<Vec<_>>();
    for name in &folders[..folders.len() - 1] {
        if !folder.is_empty() {
            folder.push('/');
        }
        folder.push_str(name);
        if index.contains_key(folder.as_bytes()) {
            return Err(format!("{folder} is a staged file where {path}'s folder is: revert it on the computer."));
        }
        if on_the_disk {
            match on_disk(root, &folder)? {
                Some(metadata) if metadata.is_dir() => {}
                Some(_) => return Err(format!("{folder} is a file or a link where {path}'s folder is: revert it on the computer.")),
                None => on_the_disk = false,
            }
        }
    }
    if let Some(metadata) = on_disk(root, path)? {
        if metadata.is_dir() {
            return Err(format!("{path} is a folder now, which a revert would empty: revert it on the computer."));
        }
        if !metadata.is_file() && !metadata.file_type().is_symlink() {
            return Err(format!("{path} isn't a file or a link: revert it on the computer."));
        }
    }
    let inside = format!("{path}/").into_bytes();
    if index.range(inside.clone()..).next().is_some_and(|(staged, _)| staged.starts_with(&inside)) {
        return Err(format!("{path} has staged files inside it, which a revert would drop: revert it on the computer."));
    }
    Ok(())
}

/// Feed `digest` what is at `path` on the disk: nothing, a link's target
/// (not followed), or a file's mode and contents.
fn disk_state(digest: &mut Sha256, root: &Path, path: &str) -> Result<(), String> {
    let file = root.join(native(path));
    let Some(metadata) = on_disk(root, path)? else {
        field(digest, b"missing");
        return Ok(());
    };
    let unreadable = |error: std::io::Error| format!("{path} can't be read: {error}");
    if metadata.file_type().is_symlink() {
        field(digest, b"link");
        field(digest, std::fs::read_link(&file).map_err(unreadable)?.as_os_str().as_encoded_bytes());
        return Ok(());
    }
    field(digest, if executable(&metadata) {
        b"executable file"
    } else {
        b"file"
    });
    let mut reader = std::fs::File::open(&file).map_err(unreadable)?;
    let mut buffer = vec![0; 64 * 1024];
    let mut length: u64 = 0;
    loop {
        let read = reader.read(&mut buffer).map_err(unreadable)?;
        if read == 0 {
            break;
        }
        digest.update(&buffer[..read]);
        length += read as u64;
    }
    digest.update(length.to_le_bytes());
    Ok(())
}

/// What is at `path` of the working tree at `root`, not following a link;
/// `None` when nothing is.
fn on_disk(root: &Path, path: &str) -> Result<Option<Metadata>, String> {
    match std::fs::symlink_metadata(root.join(native(path))) {
        Ok(metadata) => Ok(Some(metadata)),
        Err(error) if matches!(error.kind(), ErrorKind::NotFound | ErrorKind::NotADirectory) => Ok(None),
        Err(error) => Err(format!("{path} can't be read: {error}")),
    }
}

#[cfg(unix)]
fn executable(metadata: &Metadata) -> bool {
    use std::os::unix::fs::PermissionsExt as _;
    metadata.permissions().mode() & 0o111 != 0
}

#[cfg(not(unix))]
fn executable(_: &Metadata) -> bool {
    false
}

/// Feed `digest` `bytes` after their length, so that no two series of fields
/// feed it the same.
fn field(digest: &mut Sha256, bytes: &[u8]) {
    digest.update((bytes.len() as u64).to_le_bytes());
    digest.update(bytes);
}

/// The whole index of the working tree at `root`.
fn index(root: &Path) -> Result<Entries, String> {
    let mut entries = Entries::new();
    records(&git_bytes(root, &["ls-files", "--stage", "-z"])?, |path, meta| entries.entry(path.to_vec()).or_default().push(meta));
    Ok(entries)
}

/// What the commit `head` has at `paths`, taken literally; nothing without a commit.
fn committed(root: &Path, head: Option<&str>, paths: &[&str]) -> Result<Entries, String> {
    let mut entries = Entries::new();
    let Some(head) = head else {
        return Ok(entries);
    };
    for chunk in paths.chunks(PATHS_PER_COMMAND) {
        let mut args = vec!["--literal-pathspecs", "ls-tree", "-z", "--full-tree", head, "--"];
        args.extend(chunk);
        records(&git_bytes(root, &args)?, |path, meta| {
            if chunk.iter().any(|asked| asked.as_bytes() == path) {
                entries.entry(path.to_vec()).or_default().push(meta);
            }
        });
    }
    Ok(entries)
}

/// Give `each` the path and what comes before it of each record of `out`, as
/// `ls-files --stage -z` and `ls-tree -z` write them.
fn records(out: &[u8], mut each: impl FnMut(&[u8], String)) {
    for record in out.split(|byte| *byte == 0) {
        if let Some(tab) = record.iter().position(|byte| *byte == b'\t') {
            each(&record[tab + 1..], String::from_utf8_lossy(&record[..tab]).into_owned());
        }
    }
}

#[cfg(test)]
mod tests;
