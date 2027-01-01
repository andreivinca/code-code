//! The Git worktrees code-code's project threads work in: what the original checkout
//! has checked out when a thread is made (its branch and that branch's commit, pinned),
//! making the thread's worktree from that commit when its first message is sent,
//! checking a worktree made before, and the repository's other worktrees a thread may
//! work in instead. Blocking: callers run these off the async threads.
//!
//! Nothing here fetches, switches, stashes, commits, resets or deletes: the original
//! checkout's files, index and branch stay as they are, and a worktree that is not what
//! it should be is reported, never removed or reused by force.

use std::ffi::OsStr;
use std::path::{Component, Path, PathBuf};
use std::process::{Command, Stdio};

use anyhow::{Context as _, Result, bail, ensure};
use loft_protocol::{CheckoutOrigin, GitWorktree, ThreadBranch, WORKTREE_BRANCH_PREFIX};

/// How many times the branch and its commit are read again when the checkout changes
/// between the two reads.
const PIN_ATTEMPTS: usize = 3;

/// How many names are tried before giving up on finding a free one.
const NAME_ATTEMPTS: usize = 16;

/// The words a worktree's name starts with, short and easy to say.
const WORDS: [&str; 24] = [
    "alder", "aspen", "birch", "cedar", "cherry", "elm", "fir", "hazel", "holly", "juniper",
    "larch", "laurel", "linden", "maple", "oak", "olive", "pine", "plum", "poplar", "rowan",
    "spruce", "walnut", "willow", "yew",
];

/// The variables that would make Git work on another repository, index or work tree
/// than the folder it is run in.
const REDIRECTING: [&str; 7] = [
    "GIT_DIR",
    "GIT_WORK_TREE",
    "GIT_INDEX_FILE",
    "GIT_COMMON_DIR",
    "GIT_OBJECT_DIRECTORY",
    "GIT_ALTERNATE_OBJECT_DIRECTORIES",
    "GIT_NAMESPACE",
];

/// What a new thread's worktree starts from, read from the original checkout of the
/// project at `project` (its folder, or its project file), with a new name for the
/// worktree under `root`. Fails, saying what to do, for a project in no repository, a
/// detached HEAD or a branch with no commit, and when the checkout keeps changing while
/// it is read.
pub fn pin(project: &Path, root: &Path) -> Result<CheckoutOrigin> {
    let project = canonical(project)?;
    let (dir, project_file) = if project.is_dir() {
        (project, None)
    } else {
        let name = project
            .file_name()
            .with_context(|| format!("{} names no file", project.display()))?;
        let dir = project
            .parent()
            .with_context(|| format!("{} is in no folder", project.display()))?;
        (dir.to_path_buf(), Some(name.to_string_lossy().into_owned()))
    };
    let repo_root = top_level(&dir)?;
    let common_dir = common_dir(&dir)?;
    let relative_path = relative(&dir, &repo_root)?;
    let (base_branch, base_oid) = branch_and_commit(&dir)?;
    let worktree_name = free_name(&repo_root, root)?;
    Ok(CheckoutOrigin {
        base_branch,
        repo_root: text(&repo_root),
        common_dir: text(&common_dir),
        relative_path: relative_path.to_string_lossy().replace('\\', "/"),
        project_file,
        base_oid,
        worktree_name,
        worktree_branch: None,
    })
}

/// Where the worktree of `origin` is: its name under `root`.
pub fn worktree_path(root: &Path, origin: &CheckoutOrigin) -> PathBuf {
    root.join(&origin.worktree_name)
}

/// The folder a thread of the worktree at `worktree` works in: the project's folder there.
pub fn mapped_dir(worktree: &Path, origin: &CheckoutOrigin) -> PathBuf {
    match origin.relative_path.as_str() {
        "" => worktree.to_path_buf(),
        relative => worktree.join(relative),
    }
}

/// Make the worktree of `origin` under `root`, on the branch chosen for it or on its own
/// from its pinned commit, and check it; one made before (by a call whose answer was
/// lost) is checked instead.
pub fn prepare(root: &Path, origin: &CheckoutOrigin) -> Result<Checkout> {
    let worktree = worktree_path(root, origin);
    if worktree.exists() {
        return adopt(root, origin);
    }
    let repo_root = repository(origin)?;
    let (start, named) = match &origin.worktree_branch {
        Some(branch) => (
            format!("refs/heads/{branch}"),
            format!("the branch {branch}"),
        ),
        None => (
            origin.base_oid.clone(),
            format!("the commit {}", short(&origin.base_oid)),
        ),
    };
    ensure!(
        run(git(&repo_root).args(["cat-file", "-e", &format!("{start}^{{commit}}")])).is_ok(),
        "The worktree starts from {named}, which is no longer in the repository"
    );
    holds_project(&repo_root, &start, &named, origin)?;
    ensure!(
        !inside(&worktree, &repo_root),
        "The worktree would be inside the project's own checkout: {}",
        worktree.display()
    );
    std::fs::create_dir_all(root).with_context(|| format!("Could not make {}", root.display()))?;
    let mut add = git(&repo_root);
    add.args(["worktree", "add"]);
    match &origin.worktree_branch {
        Some(branch) => add.arg(&worktree).arg(branch),
        None => add
            .arg("-b")
            .arg(origin.branch())
            .arg(&worktree)
            .arg(&origin.base_oid),
    };
    run(&mut add).with_context(|| format!("Could not make the worktree {}", worktree.display()))?;
    check(root, origin, true)
}

/// The worktree of its own a thread of `origin` works in under `root`: made now, on the
/// branch chosen for it (checked out nowhere) or on its own from the pinned commit,
/// unless it was made before; one made before is checked, and must be on the branch
/// chosen, when one was.
pub fn own(root: &Path, origin: &CheckoutOrigin, created: bool) -> Result<Checkout> {
    if !created {
        if worktree_path(root, origin).exists() {
            return adopt(root, origin);
        }
        if let Some(branch) = &origin.worktree_branch {
            choosable(origin, branch)?;
        }
        return prepare(root, origin);
    }
    let checkout = reopen(root, origin)?;
    if let Some(branch) = &origin.worktree_branch {
        ensure!(
            checkout.branch == *branch,
            "The thread's worktree {} is on {}; switch its branch there instead",
            checkout.path.display(),
            checkout.branch
        );
    }
    Ok(checkout)
}

/// Check the worktree of `origin` under `root`, made before: the repository's, on a
/// branch, the project in it. The thread's own commits may have moved it on since, and
/// its branch may have been switched.
pub fn reopen(root: &Path, origin: &CheckoutOrigin) -> Result<Checkout> {
    check(root, origin, false)
}

/// Take a worktree found where `origin`'s goes as the one made for it, when it is just
/// what was made: the repository's, on its branch, at the pinned commit for a branch of
/// its own. Anything else is reported, and left as it is.
fn adopt(root: &Path, origin: &CheckoutOrigin) -> Result<Checkout> {
    check(root, origin, true).with_context(|| {
        format!(
            "{} is there already, and is not the worktree this thread was to have",
            worktree_path(root, origin).display()
        )
    })
}

/// Check the worktree of `origin` under `root`; `fresh` when it must still be as it was
/// made: on the branch it was made on, and at the pinned commit for a branch of its own.
fn check(root: &Path, origin: &CheckoutOrigin, fresh: bool) -> Result<Checkout> {
    let path = worktree_path(root, origin);
    ensure!(
        path.is_dir(),
        "The thread's worktree is gone: {}",
        path.display()
    );
    let worktree = registered(&path, origin)?;
    let branch = checked_out(&worktree)?;
    if fresh {
        ensure!(
            branch == origin.branch(),
            "{} is not on its branch {}",
            worktree.display(),
            origin.branch()
        );
    }
    if fresh && origin.worktree_branch.is_none() {
        let head = run(git(&worktree).args(["rev-parse", "--verify", "HEAD^{commit}"]))?;
        ensure!(
            head.trim() == origin.base_oid,
            "{} is not at the commit it was to start from ({})",
            worktree.display(),
            short(&origin.base_oid)
        );
    }
    let dir = project_dir(&worktree, origin)?;
    Ok(Checkout { path, branch, dir })
}

/// A worktree a thread works in, checked.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Checkout {
    /// The worktree's folder.
    pub path: PathBuf,
    /// The branch checked out in it.
    pub branch: String,
    /// The folder the thread works in: the project's folder there.
    pub dir: PathBuf,
}

/// The local branches of `origin`'s repository, most recently committed first, with the
/// folder each is checked out in.
pub fn branches(origin: &CheckoutOrigin) -> Result<Vec<ThreadBranch>> {
    let repo_root = repository(origin)?;
    let listed = run(git(&repo_root).args([
        "for-each-ref",
        "--sort=-committerdate",
        "--format=%(refname)%00%(worktreepath)",
        "refs/heads",
    ]))?;
    Ok(listed
        .lines()
        .filter_map(|line| {
            let (name, path) = line.split_once('\0')?;
            Some(ThreadBranch {
                name: name.strip_prefix("refs/heads/")?.to_owned(),
                checked_out_in: (!path.is_empty()).then(|| {
                    canonical(Path::new(path))
                        .map(|dir| dir.to_string_lossy().into_owned())
                        .unwrap_or_else(|_| path.to_owned())
                }),
            })
        })
        .collect())
}

/// Branch and changed files (including untracked) from the same Git snapshot.
pub fn checkout_status(dir: &Path) -> Option<(String, u32)> {
    let listed = run(git(dir).args([
        "status", "--porcelain=v1", "--branch", "-z", "--untracked-files=all",
    ])).ok()?;
    let (header, files) = listed.split_once('\0')?;
    // The branch precedes any "...upstream" and cannot contain spaces.
    let head = header.strip_prefix("## ")?;
    let head = head.strip_prefix("No commits yet on ").or_else(|| head.strip_prefix("Initial commit on ")).unwrap_or(head);
    let branch = head.split("...").next()?.split_whitespace().next()?;
    Some((branch.to_owned(), listed_files(files)))
}

/// The files `git status --porcelain=v1 -z` lists in `listed`: a renamed or copied file
/// is one, though its entry names it twice.
fn listed_files(listed: &str) -> u32 {
    let mut fields = listed.split('\0').filter(|field| !field.is_empty());
    let mut count = 0;
    while let Some(entry) = fields.next() {
        count += 1;
        if entry
            .get(..2)
            .is_some_and(|status| status.contains(['R', 'C']))
        {
            fields.next();
        }
    }
    count
}

/// Check that the worktree of `origin`, not made yet, can be made on `branch`: a branch
/// of the repository checked out nowhere, the project in it.
pub fn choosable(origin: &CheckoutOrigin, branch: &str) -> Result<()> {
    let found = branches(origin)?
        .into_iter()
        .find(|found| found.name == branch)
        .with_context(|| format!("The repository has no branch {branch}"))?;
    if let Some(path) = found.checked_out_in {
        bail!(
            "{branch} is checked out in {path}, and Git checks a branch out in one place at a time"
        );
    }
    holds_project(
        &repository(origin)?,
        &format!("refs/heads/{branch}"),
        &format!("the branch {branch}"),
        origin,
    )
}

/// Switch the checkout holding `dir` to its branch `branch`, as `git switch` does, forcing
/// nothing: Git refuses when the branch is checked out elsewhere or the changes not
/// committed would be lost. For a thread made with its project's commit pinned, whose
/// `origin` says so, it must be of that repository, and the branch hold the project.
/// Returns the branch it was on.
pub fn switch(dir: &Path, origin: Option<&CheckoutOrigin>, branch: &str) -> Result<Option<String>> {
    if let Some(origin) = origin {
        ensure!(
            common_dir(dir)? == Path::new(&origin.common_dir),
            "{} is no longer in the repository the thread was made in",
            dir.display()
        );
    }
    let start = format!("refs/heads/{branch}");
    ensure!(
        run(git(dir).args(["rev-parse", "-q", "--verify", &start])).is_ok(),
        "The repository has no branch {branch}"
    );
    if let Some(origin) = origin {
        holds_project(dir, &start, &format!("the branch {branch}"), origin)?;
    }
    let before = checked_out(dir).ok();
    run(git(dir).args(["switch", "--no-guess", branch]))?;
    Ok(before)
}

/// The top folder of the Git checkout holding `dir`; `None` outside Git.
pub fn checkout_root(dir: &Path) -> Option<PathBuf> {
    top_level(dir).ok()
}

/// The top folder of `origin`'s original checkout, checked to be still of its repository.
fn repository(origin: &CheckoutOrigin) -> Result<PathBuf> {
    let repo_root = canonical(Path::new(&origin.repo_root))?;
    ensure!(
        common_dir(&repo_root)? == Path::new(&origin.common_dir),
        "{} is no longer the repository the thread was made in",
        repo_root.display()
    );
    Ok(repo_root)
}

/// Fail unless the commit `start`, `named` so for people, holds the project of `origin`:
/// its folder, and its project file in it, each of its own type.
fn holds_project(dir: &Path, start: &str, named: &str, origin: &CheckoutOrigin) -> Result<()> {
    let folder = origin.relative_path.as_str();
    let mut entries = vec![(folder.to_owned(), "tree")];
    if let Some(file) = &origin.project_file {
        entries.push((join_entry(folder, file), "blob"));
    }
    for (entry, kind) in entries {
        let found = run(git(dir).args(["cat-file", "-t", &format!("{start}:{entry}")]))
            .unwrap_or_default();
        ensure!(
            found.trim() == kind,
            "{} is not in {named}",
            project_entry(origin)
        );
    }
    Ok(())
}

/// The project of `origin` in the folder `dir` a thread of it works in, made canonical:
/// that folder, or the project file in it. Fails when it is not there.
pub fn check_project(dir: &Path, origin: &CheckoutOrigin) -> Result<PathBuf> {
    ensure!(dir.is_dir(), "There is no folder {}", dir.display());
    match &origin.project_file {
        Some(file) => {
            let project = dir.join(file);
            ensure!(project.is_file(), "{} has no {file}", dir.display());
            canonical(&project)
        }
        None => canonical(dir),
    }
}

/// The project of `origin` as Git names it in a commit: its file, or its folder.
fn project_entry(origin: &CheckoutOrigin) -> String {
    match &origin.project_file {
        Some(file) => join_entry(&origin.relative_path, file),
        None if origin.relative_path.is_empty() => "The project's folder".to_owned(),
        None => origin.relative_path.clone(),
    }
}

/// `name` in the folder `folder` of a commit, `/` between them.
fn join_entry(folder: &str, name: &str) -> String {
    match folder {
        "" => name.to_owned(),
        folder => format!("{folder}/{name}"),
    }
}

/// The branch checked out in `dir`'s checkout.
pub(crate) fn checked_out(dir: &Path) -> Result<String> {
    let head = run(git(dir).args(["symbolic-ref", "-q", "HEAD"])).unwrap_or_default();
    head.trim()
        .strip_prefix("refs/heads/")
        .map(str::to_owned)
        .with_context(|| format!("{} has no branch checked out", dir.display()))
}

/// The worktrees of `origin`'s repository a thread may work in instead of its own under
/// `root`: those on a branch with the project in them, other than the original checkout
/// and the thread's own, by branch.
pub fn list(root: &Path, origin: &CheckoutOrigin) -> Result<Vec<GitWorktree>> {
    let repo_root = repository(origin)?;
    let own = canonical(&worktree_path(root, origin)).ok();
    let mut found: Vec<GitWorktree> = listed(&repo_root)?
        .into_iter()
        .filter_map(|entry| {
            let path = canonical(&entry.path).ok()?;
            let branch = entry.branch?;
            let usable = path != repo_root
                && Some(&path) != own.as_ref()
                && mapped_dir(&path, origin).is_dir();
            usable.then(|| GitWorktree {
                path: text(&path),
                branch,
                head: entry.head,
            })
        })
        .collect();
    found.sort_by(|a, b| a.branch.cmp(&b.branch));
    Ok(found)
}

/// Check the worktree at `path`, made before, for a thread of `origin`'s project to work
/// in on the branch it has: the repository's, registered with it, not the original
/// checkout nor the thread's own under `root`, on a branch, the project in it. Nothing is
/// switched or made.
pub fn existing(root: &Path, origin: &CheckoutOrigin, path: &Path) -> Result<Checkout> {
    ensure!(path.is_dir(), "There is no worktree at {}", path.display());
    let worktree = registered(path, origin)?;
    ensure!(
        worktree != canonical(Path::new(&origin.repo_root))?,
        "{} is the project's own checkout; work locally instead",
        worktree.display()
    );
    ensure!(
        canonical(&worktree_path(root, origin)).ok().as_ref() != Some(&worktree),
        "{} is the thread's own worktree; choose a new worktree instead",
        worktree.display()
    );
    let branch = checked_out(&worktree)?;
    let dir = project_dir(&worktree, origin)?;
    Ok(Checkout {
        path: worktree,
        branch,
        dir,
    })
}

/// A worktree as Git lists it.
struct Listed {
    path: PathBuf,
    head: String,
    /// The branch checked out in it, if any.
    branch: Option<String>,
}

/// The worktrees of the repository holding `dir`, the main one first, leaving out a bare
/// repository and worktrees whose folder is gone.
fn listed(dir: &Path) -> Result<Vec<Listed>> {
    let porcelain = run(git(dir).args(["worktree", "list", "--porcelain"]))?;
    let mut found = Vec::new();
    for entry in porcelain.split("\n\n") {
        let mut path = None;
        let mut head = String::new();
        let mut branch = None;
        let mut usable = true;
        for line in entry.lines() {
            if let Some(value) = line.strip_prefix("worktree ") {
                path = Some(PathBuf::from(value));
            } else if let Some(value) = line.strip_prefix("HEAD ") {
                head = value.to_owned();
            } else if let Some(value) = line.strip_prefix("branch refs/heads/") {
                branch = Some(value.to_owned());
            } else if line == "bare" || line.starts_with("prunable") {
                usable = false;
            }
        }
        if let (Some(path), true) = (path, usable) {
            found.push(Listed { path, head, branch });
        }
    }
    Ok(found)
}

/// `worktree` made canonical, checked to be a worktree of its own of `origin`'s
/// repository, registered with it.
fn registered(worktree: &Path, origin: &CheckoutOrigin) -> Result<PathBuf> {
    let worktree = canonical(worktree)?;
    ensure!(
        top_level(&worktree)? == worktree,
        "{} is not a worktree of its own",
        worktree.display()
    );
    ensure!(
        common_dir(&worktree)? == Path::new(&origin.common_dir),
        "{} is a worktree of another repository",
        worktree.display()
    );
    let listed = listed(&worktree)?
        .into_iter()
        .any(|entry| canonical(&entry.path).is_ok_and(|path| path == worktree));
    ensure!(
        listed,
        "{} is not registered with its repository",
        worktree.display()
    );
    Ok(worktree)
}

/// The folder a thread of `origin`'s project works in in the checked `worktree`: the
/// project's folder there, holding the project, both in it.
fn project_dir(worktree: &Path, origin: &CheckoutOrigin) -> Result<PathBuf> {
    let dir = mapped_dir(worktree, origin);
    let project = check_project(&dir, origin)
        .with_context(|| format!("{} has no {}", worktree.display(), project_entry(origin)))?;
    let dir = canonical(&dir)?;
    ensure!(
        dir.starts_with(worktree) && project.starts_with(worktree),
        "{} leads out of the worktree",
        project_entry(origin)
    );
    Ok(dir)
}

/// The branch checked out in `dir`'s checkout and the commit it is at, read until two
/// reads agree.
fn branch_and_commit(dir: &Path) -> Result<(String, String)> {
    for _ in 0..PIN_ATTEMPTS {
        let read = || -> Result<(String, String)> {
            let branch =
                run(git(dir).args(["symbolic-ref", "-q", "HEAD"])).map_err(|_| no_branch())?;
            let branch = branch
                .trim()
                .strip_prefix("refs/heads/")
                .ok_or_else(no_branch)?
                .to_owned();
            let commit = run(git(dir).args(["rev-parse", "-q", "--verify", "HEAD^{commit}"]))
                .map_err(|_| no_branch())?;
            Ok((branch, commit.trim().to_owned()))
        };
        let first = read()?;
        if read()? == first {
            return Ok(first);
        }
    }
    bail!(
        "The branch checked out in {} kept changing while it was read; try again",
        dir.display()
    )
}

fn no_branch() -> anyhow::Error {
    anyhow::anyhow!(
        "A new worktree starts from a checked-out branch with a commit, and the project has none checked out (a detached HEAD, or a branch with no commit yet). Check one out, or start a local thread."
    )
}

/// A name for a new worktree, free under `root` and as a branch of the repository at
/// `repo_root`: a word and six hex digits (`cedar-7f2a91`).
fn free_name(repo_root: &Path, root: &Path) -> Result<String> {
    for _ in 0..NAME_ATTEMPTS {
        let bytes = *uuid::Uuid::new_v4().as_bytes();
        let word = WORDS[usize::from(bytes[0]) % WORDS.len()];
        let name = format!("{word}-{:02x}{:02x}{:02x}", bytes[1], bytes[2], bytes[3]);
        let taken_branch = run(git(repo_root).args([
            "rev-parse",
            "-q",
            "--verify",
            &format!("refs/heads/{WORKTREE_BRANCH_PREFIX}{name}"),
        ]))
        .is_ok();
        if !root.join(&name).exists() && !taken_branch {
            return Ok(name);
        }
    }
    bail!("No free name for a worktree under {}", root.display())
}

/// The top folder of the checkout holding `dir`.
fn top_level(dir: &Path) -> Result<PathBuf> {
    let top = run(git(dir).args(["rev-parse", "--show-toplevel"]))
        .map_err(|_| anyhow::anyhow!("{} is in no Git repository", dir.display()))?;
    canonical(&resolved(dir, top.trim()))
}

/// The common Git folder of the repository holding `dir`, which its worktrees share.
fn common_dir(dir: &Path) -> Result<PathBuf> {
    let common = run(git(dir).args(["rev-parse", "--git-common-dir"]))?;
    canonical(&resolved(dir, common.trim()))
}

/// `path` as Git printed it, relative to `dir` when it is not absolute.
fn resolved(dir: &Path, path: &str) -> PathBuf {
    let path = PathBuf::from(path);
    if path.is_absolute() {
        path
    } else {
        dir.join(path)
    }
}

/// `dir` relative to `root`, which holds it.
fn relative(dir: &Path, root: &Path) -> Result<PathBuf> {
    let relative = dir
        .strip_prefix(root)
        .with_context(|| format!("{} is not inside {}", dir.display(), root.display()))?;
    ensure!(
        relative
            .components()
            .all(|part| matches!(part, Component::Normal(_))),
        "{} is not inside {}",
        dir.display(),
        root.display()
    );
    Ok(relative.to_path_buf())
}

/// Whether `path`, which may not be there yet, is `root` or inside it, compared through
/// the nearest folder of it that is there, made canonical.
fn inside(path: &Path, root: &Path) -> bool {
    for ancestor in path.ancestors() {
        if let Ok(found) = canonical(ancestor) {
            let rest = path.strip_prefix(ancestor).unwrap_or(Path::new(""));
            return found.join(rest).starts_with(root);
        }
    }
    path.starts_with(root)
}

/// `path` made canonical, without Windows' `\\?\` prefix, as Git and the user spell it.
fn canonical(path: &Path) -> Result<PathBuf> {
    let path = loft_config::canonicalize(path)
        .with_context(|| format!("No such folder: {}", path.display()))?;
    let text = path.to_string_lossy();
    Ok(match text.strip_prefix(r"\\?\") {
        Some(plain) if !plain.starts_with("UNC\\") => PathBuf::from(plain),
        _ => path,
    })
}

fn text(path: &Path) -> String {
    path.to_string_lossy().into_owned()
}

fn short(oid: &str) -> &str {
    oid.get(..7).unwrap_or(oid)
}

/// Git in `dir`, non-interactive, on the repository there whatever the environment says.
fn git(dir: &Path) -> Command {
    let mut command = Command::new("git");
    command
        .arg("-C")
        .arg(dir)
        .env("GIT_TERMINAL_PROMPT", "0")
        .env("GIT_OPTIONAL_LOCKS", "0")
        .env("LC_ALL", "C")
        .stdin(Stdio::null());
    for variable in REDIRECTING {
        command.env_remove(variable);
    }
    command
}

fn run(command: &mut Command) -> Result<String> {
    let output = command.output().context("Could not run git")?;
    if !output.status.success() {
        let args: Vec<&OsStr> = command.get_args().collect();
        bail!(
            "git {} failed: {}",
            args.iter()
                .map(|arg| arg.to_string_lossy())
                .collect::<Vec<_>>()
                .join(" "),
            String::from_utf8_lossy(&output.stderr).trim()
        );
    }
    Ok(String::from_utf8_lossy(&output.stdout).into_owned())
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    /// A repository in a folder of its own, on `develop`, with a project folder `backend`
    /// holding `Shop.slnx`, and a folder for worktrees beside it.
    pub(crate) struct Fixture {
        _dir: tempfile::TempDir,
        pub repo: PathBuf,
        pub worktrees: PathBuf,
    }

    impl Fixture {
        pub(crate) fn new() -> Self {
            let dir = tempfile::tempdir().unwrap();
            let base = canonical(dir.path()).unwrap();
            let repo = base.join("shop");
            std::fs::create_dir_all(repo.join("backend")).unwrap();
            std::fs::write(repo.join("backend").join("Shop.slnx"), "<Solution />").unwrap();
            let fixture = Self {
                _dir: dir,
                repo,
                worktrees: base.join("worktrees"),
            };
            fixture.git(&["init", "-q", "-b", "develop"]);
            fixture.commit("first");
            fixture
        }

        pub(crate) fn git(&self, args: &[&str]) -> String {
            run(git(&self.repo)
                .args(["-c", "user.name=me", "-c", "user.email=me@here"])
                .args(args))
            .unwrap()
        }

        pub(crate) fn commit(&self, message: &str) -> String {
            self.git(&["add", "-A"]);
            self.git(&["commit", "-q", "--allow-empty", "-m", message]);
            self.head()
        }

        pub(crate) fn head(&self) -> String {
            self.git(&["rev-parse", "HEAD"]).trim().to_owned()
        }

        pub(crate) fn backend(&self) -> PathBuf {
            self.repo.join("backend")
        }
    }

    #[test]
    fn the_files_changed_are_counted_once_each_and_untracked_ones_too() {
        let fixture = Fixture::new();
        assert_eq!(checkout_status(&fixture.backend()), Some(("develop".into(), 0)));
        std::fs::write(fixture.repo.join("first.txt"), "one").unwrap();
        fixture.commit("a file to rename");
        fixture.git(&["mv", "first.txt", "renamed.txt"]);
        std::fs::write(fixture.backend().join("Shop.slnx"), "<Solution></Solution>").unwrap();
        std::fs::write(fixture.backend().join("new file.cs"), "class A {}").unwrap();
        assert_eq!(checkout_status(&fixture.backend()), Some(("develop".into(), 3)));
        let outside = tempfile::tempdir().unwrap();
        assert_eq!(checkout_status(outside.path()), None);
    }

    #[test]
    fn the_branch_checked_out_and_its_commit_are_pinned() {
        let fixture = Fixture::new();
        let develop = fixture.head();
        let origin = pin(&fixture.backend(), &fixture.worktrees).unwrap();
        assert_eq!(
            (
                origin.base_branch.as_str(),
                origin.base_oid.as_str(),
                origin.relative_path.as_str()
            ),
            ("develop", develop.as_str(), "backend")
        );
        assert_eq!(PathBuf::from(&origin.repo_root), fixture.repo);
        assert!(
            origin.worktree_name.len() > 7 && !origin.worktree_name.contains('/'),
            "{}",
            origin.worktree_name
        );
        assert_eq!(
            pin(&fixture.repo, &fixture.worktrees)
                .unwrap()
                .relative_path,
            ""
        );
    }

    #[test]
    fn a_worktree_starts_at_the_pinned_commit_whatever_the_original_did_since() {
        let fixture = Fixture::new();
        let pinned = fixture.head();
        let origin = pin(&fixture.backend(), &fixture.worktrees).unwrap();
        fixture.git(&["switch", "-q", "-c", "release"]);
        std::fs::write(fixture.repo.join("later.txt"), "later").unwrap();
        fixture.commit("on release");
        std::fs::write(fixture.backend().join("uncommitted.txt"), "mine").unwrap();
        let status_before = fixture.git(&["status", "--porcelain"]);

        let dir = prepare(&fixture.worktrees, &origin).unwrap().dir;
        let worktree = worktree_path(&fixture.worktrees, &origin);
        assert_eq!(dir, canonical(&worktree.join("backend")).unwrap());
        assert_eq!(
            run(git(&worktree).args(["rev-parse", "HEAD"]))
                .unwrap()
                .trim(),
            pinned
        );
        assert_eq!(
            run(git(&worktree).args(["symbolic-ref", "--short", "HEAD"]))
                .unwrap()
                .trim(),
            origin.branch()
        );
        assert!(!worktree.join("later.txt").exists() && !dir.join("uncommitted.txt").exists());
        assert!(dir.join("Shop.slnx").is_file());
        assert_eq!(
            fixture.git(&["symbolic-ref", "--short", "HEAD"]).trim(),
            "release"
        );
        assert_eq!(fixture.git(&["status", "--porcelain"]), status_before);

        assert_eq!(
            prepare(&fixture.worktrees, &origin).unwrap().dir,
            dir,
            "a second prepare checks the one made"
        );
        assert_eq!(reopen(&fixture.worktrees, &origin).unwrap().dir, dir);
        std::fs::write(dir.join("work.txt"), "work").unwrap();
        run(git(&dir).args([
            "-c",
            "user.name=me",
            "-c",
            "user.email=me@here",
            "add",
            "-A",
        ]))
        .unwrap();
        run(git(&dir).args([
            "-c",
            "user.name=me",
            "-c",
            "user.email=me@here",
            "commit",
            "-q",
            "-m",
            "work",
        ]))
        .unwrap();
        assert_eq!(
            reopen(&fixture.worktrees, &origin).unwrap().dir,
            dir,
            "the thread's own commits move it on"
        );
        assert!(
            prepare(&fixture.worktrees, &origin).is_err(),
            "it is no longer what a crash would have left"
        );
    }

    #[test]
    fn an_original_that_is_itself_a_linked_worktree_pins_its_own_branch() {
        let fixture = Fixture::new();
        let linked = fixture.repo.parent().unwrap().join("linked");
        fixture.git(&[
            "worktree",
            "add",
            "-q",
            "-b",
            "feature",
            linked.to_str().unwrap(),
        ]);
        std::fs::write(linked.join("feature.txt"), "f").unwrap();
        run(git(&linked).args(["add", "-A"])).unwrap();
        run(git(&linked).args([
            "-c",
            "user.name=me",
            "-c",
            "user.email=me@here",
            "commit",
            "-q",
            "-m",
            "feature",
        ]))
        .unwrap();
        let feature = run(git(&linked).args(["rev-parse", "HEAD"]))
            .unwrap()
            .trim()
            .to_owned();
        let origin = pin(&linked.join("backend"), &fixture.worktrees).unwrap();
        assert_eq!(
            (origin.base_branch.as_str(), origin.base_oid.as_str()),
            ("feature", feature.as_str())
        );
        let dir = prepare(&fixture.worktrees, &origin).unwrap().dir;
        assert!(dir.parent().unwrap().join("feature.txt").is_file());
    }

    #[test]
    fn nothing_to_start_from_is_said_and_nothing_is_made() {
        let fixture = Fixture::new();
        let plain = tempfile::tempdir().unwrap();
        assert!(
            pin(plain.path(), &fixture.worktrees)
                .unwrap_err()
                .to_string()
                .contains("no Git repository")
        );
        let head = fixture.head();
        fixture.git(&["checkout", "-q", "--detach", &head]);
        assert!(
            pin(&fixture.backend(), &fixture.worktrees)
                .unwrap_err()
                .to_string()
                .contains("checked-out branch")
        );
        fixture.git(&["switch", "-q", "--orphan", "unborn"]);
        assert!(pin(&fixture.backend(), &fixture.worktrees).is_err());
        assert!(!fixture.worktrees.exists());
    }

    #[test]
    fn a_folder_in_the_way_is_reported_and_left_alone() {
        let fixture = Fixture::new();
        let origin = pin(&fixture.backend(), &fixture.worktrees).unwrap();
        let worktree = worktree_path(&fixture.worktrees, &origin);
        std::fs::create_dir_all(&worktree).unwrap();
        std::fs::write(worktree.join("mine.txt"), "keep").unwrap();
        assert!(prepare(&fixture.worktrees, &origin).is_err());
        assert_eq!(
            std::fs::read_to_string(worktree.join("mine.txt")).unwrap(),
            "keep"
        );
    }

    #[test]
    fn a_project_missing_at_the_pinned_commit_is_reported_before_anything_is_made() {
        let fixture = Fixture::new();
        let fresh = fixture.repo.join("fresh");
        std::fs::create_dir_all(&fresh).unwrap();
        std::fs::write(fresh.join("a.txt"), "uncommitted").unwrap();
        let origin = pin(&fresh, &fixture.worktrees).unwrap();
        assert!(
            prepare(&fixture.worktrees, &origin)
                .unwrap_err()
                .to_string()
                .contains("fresh")
        );
        assert!(!worktree_path(&fixture.worktrees, &origin).exists());
    }
}
