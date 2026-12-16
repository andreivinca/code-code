//! Reverting changes of a working tree. A batch is checked whole before anything
//! is written: paths are taken literally, a rename never overwrites what has
//! taken its original's place, and a change reverted by its version is refused
//! once anything of it changed since it was looked at.

use std::collections::HashMap;
use std::fs::Metadata;
use std::io::{ErrorKind, Read as _};
use std::path::Path;
use std::sync::{Mutex, PoisonError};

use sha2::{Digest as _, Sha256};

use super::{Change, command, git_checked, native, parse_status};

/// One revert at a time: two never check the same files and then both write them.
static REVERTING: Mutex<()> = Mutex::new(());

/// How many paths one git command is given at most, well clear of the
/// system's limit on a command line.
const PATHS_PER_COMMAND: usize = 256;

/// What starts a version of [`revert_versions`]: the encoding it was made with.
const VERSION_PREFIX: &str = "v1:";

/// The records git lists for paths, by path: what each record says before
/// the path (`<mode> <object> <stage>` in the index, `<mode> <type> <object>`
/// in a commit), several for a path in conflict.
type Entries = HashMap<String, Vec<String>>;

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

/// One path to write: back to what the commit `from` has, else (`None`) out
/// of the index and off the disk.
struct Step<'a> {
    path: &'a str,
    from: Option<&'a str>,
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
/// touch the same path, or when a rename's original has a file in its place.
/// A failure while writing names what was reverted before it.
pub fn revert_reviewed(root: &Path, reviewed: &[Reviewed]) -> Result<(), String> {
    if reviewed.is_empty() {
        return Err("Nothing to revert".into());
    }
    let _alone = REVERTING.lock().unwrap_or_else(PoisonError::into_inner);
    let changes = parse_status(root, &git_checked(root, &["status", "--porcelain=v1", "-z", "--untracked-files=all"])?);
    let head = head(root)?;
    let steps = prepare(root, &changes, head.as_deref(), reviewed)?;
    for (ix, step) in steps.iter().enumerate() {
        if let Err(error) = write(root, step) {
            let done: Vec<&str> = steps[..ix].iter().map(|step| step.path).collect();
            if done.is_empty() {
                return Err(error);
            }
            return Err(format!("{error} ({} reverted before it)", done.join(", ")));
        }
    }
    Ok(())
}

/// The version of each of `changes` of the working tree at `root` (as
/// [`super::status`] lists them) to revert it by ([`Reviewed::Version`]), or
/// why it has none. A version covers the commit HEAD is at and, for the
/// change's path and a rename's original, what the index and the disk hold.
pub fn revert_versions(root: &Path, changes: &[Change]) -> Result<Vec<Result<String, String>>, String> {
    let head = head(root)?;
    let changes: Vec<&Change> = changes.iter().collect();
    versions(root, head.as_deref(), &changes)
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

/// The steps that revert `reviewed`, checked against `changes`, the working
/// tree's now, and HEAD at `head`.
fn prepare<'a>(root: &Path, changes: &'a [Change], head: Option<&'a str>, reviewed: &[Reviewed]) -> Result<Vec<Step<'a>>, String> {
    let mut picked = Vec::new();
    for item in reviewed {
        let rel = item.rel();
        let change = changes.iter().find(|change| change.rel == rel).ok_or_else(|| format!("{rel} has no change any more: nothing was reverted. Look at the changes again."))?;
        if let Reviewed::Change(seen) = item
            && (seen.kind != change.kind || seen.original != change.original)
        {
            return Err(stale(rel));
        }
        picked.push(change);
    }
    let versioned: Vec<(&Change, &str)> = reviewed
        .iter()
        .zip(&picked)
        .filter_map(|(item, change)| match item {
            Reviewed::Version { version, .. } => Some((*change, version.as_str())),
            Reviewed::Change(_) => None,
        })
        .collect();
    let now = versions(root, head, &versioned.iter().map(|(change, _)| *change).collect::<Vec<_>>())?;
    for ((change, seen), now) in versioned.iter().zip(now) {
        if now? != *seen {
            return Err(stale(&change.rel));
        }
    }
    let mut paths: Vec<&str> = Vec::new();
    for path in picked.iter().flat_map(|change| affected(change)) {
        if paths.iter().any(|other| overlaps(other, path)) {
            return Err(format!("{path} is in the revert twice: nothing was reverted."));
        }
        paths.push(path);
    }
    let originals: Vec<(&str, &str)> = picked.iter().filter_map(|change| change.original.as_deref().map(|original| (original, change.rel.as_str()))).collect();
    let indexed = entries(root, &["ls-files", "--stage", "-z"], &originals.iter().map(|(original, _)| *original).collect::<Vec<_>>())?;
    for (original, rel) in &originals {
        if indexed.contains_key(*original) || on_disk(root, original)?.is_some() {
            return Err(format!("{original} holds a file again since {rel} was renamed from it: nothing was reverted. Move it away first."));
        }
    }
    let committed = match head {
        Some(head) => entries(root, &["ls-tree", "-z", "--full-tree", head], &paths)?,
        None => Entries::new(),
    };
    paths
        .into_iter()
        .map(|path| match committed.get(path).and_then(|records| records.first()).map(|record| record.split_whitespace().nth(1)) {
            None => Ok(Step { path, from: None }),
            Some(Some("blob")) => Ok(Step { path, from: head }),
            Some(_) => Err(format!("{path} isn't a file in the last commit: nothing was reverted.")),
        })
        .collect()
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

/// Write `step` of a revert of the working tree at `root`.
fn write(root: &Path, step: &Step) -> Result<(), String> {
    if let Some(commit) = step.from {
        let source = format!("--source={commit}");
        return git_checked(root, &["--literal-pathspecs", "restore", &source, "--staged", "--worktree", "--", step.path]).map(|_| ());
    }
    git_checked(root, &["--literal-pathspecs", "rm", "--cached", "--quiet", "--ignore-unmatch", "--", step.path])?;
    match std::fs::remove_file(root.join(native(step.path))) {
        Ok(()) => Ok(()),
        Err(error) if error.kind() == ErrorKind::NotFound => Ok(()),
        Err(error) => Err(format!("Could not delete {}: {error}", step.path)),
    }
}

/// The version of each of `changes`, else why it has none; HEAD is at `head`.
fn versions(root: &Path, head: Option<&str>, changes: &[&Change]) -> Result<Vec<Result<String, String>>, String> {
    let paths: Vec<&str> = changes.iter().flat_map(|change| affected(change)).collect();
    let indexed = entries(root, &["ls-files", "--stage", "-z"], &paths)?;
    let committed = match head {
        Some(head) => entries(root, &["ls-tree", "-z", "--full-tree", head], &paths)?,
        None => Entries::new(),
    };
    Ok(changes.iter().map(|change| version(root, head, &indexed, &committed, change)).collect())
}

/// The version of `change`: a digest of where it is, HEAD's commit, the
/// change's record, and the commit's, the index's and the disk's state of
/// each path it affects.
fn version(root: &Path, head: Option<&str>, indexed: &Entries, committed: &Entries, change: &Change) -> Result<String, String> {
    let mut digest = Sha256::new();
    field(&mut digest, b"code-code revert");
    field(&mut digest, root.as_os_str().as_encoded_bytes());
    field(&mut digest, head.unwrap_or("unborn").as_bytes());
    field(&mut digest, change.kind.letter().as_bytes());
    field(&mut digest, change.rel.as_bytes());
    field(&mut digest, change.original.as_deref().unwrap_or("").as_bytes());
    for path in affected(change) {
        field(&mut digest, path.as_bytes());
        field(&mut digest, committed.get(path).map(|records| records.join("\n")).unwrap_or_default().as_bytes());
        field(&mut digest, indexed.get(path).map(|records| records.join("\n")).unwrap_or_default().as_bytes());
        disk_state(&mut digest, root, path)?;
    }
    Ok(format!("{VERSION_PREFIX}{:x}", digest.finalize()))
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
    if !metadata.is_file() {
        field(digest, b"folder");
        return Ok(());
    }
    field(digest, if executable(&metadata) { b"executable file" } else { b"file" });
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

/// The records git lists for `paths` with `args` (`ls-files --stage -z`,
/// `ls-tree -z <commit>`), the paths taken literally; only exact ones are kept.
fn entries(root: &Path, args: &[&str], paths: &[&str]) -> Result<Entries, String> {
    let mut entries = Entries::new();
    for chunk in paths.chunks(PATHS_PER_COMMAND) {
        let mut all = vec!["--literal-pathspecs"];
        all.extend(args);
        all.push("--");
        all.extend(chunk);
        for record in git_checked(root, &all)?.split('\0') {
            let Some((meta, path)) = record.split_once('\t') else {
                continue;
            };
            if chunk.contains(&path) {
                entries.entry(path.to_owned()).or_default().push(meta.to_owned());
            }
        }
    }
    Ok(entries)
}

#[cfg(test)]
mod tests;
