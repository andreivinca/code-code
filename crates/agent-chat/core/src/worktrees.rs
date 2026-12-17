//! The Git worktrees code-code's project threads work in: what the original checkout
//! has checked out when a thread is made (its branch and that branch's commit, pinned),
//! making the thread's worktree from that commit when its first message is sent, and
//! checking a worktree made before. Blocking: callers run these off the async threads.
//!
//! Nothing here fetches, switches, stashes, commits, resets or deletes: the original
//! checkout's files, index and branch stay as they are, and a worktree that is not what
//! it should be is reported, never removed or reused by force.

use std::ffi::OsStr;
use std::path::{Component, Path, PathBuf};
use std::process::{Command, Stdio};

use anyhow::{Context as _, Result, bail, ensure};
use loft_protocol::CheckoutOrigin;

/// The prefix of the branches of code-code's worktrees: `code-code/<name>`.
pub const BRANCH_PREFIX: &str = "code-code/";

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
/// project folder `dir`, with a new name for the worktree under `root`. Fails, saying
/// what to do, for a folder in no repository, a detached HEAD or a branch with no
/// commit, and when the checkout keeps changing while it is read.
pub fn pin(dir: &Path, root: &Path) -> Result<CheckoutOrigin> {
    let dir = canonical(dir)?;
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
        base_oid,
        worktree_name,
    })
}

/// Where the worktree of `origin` is: its name under `root`.
pub fn worktree_path(root: &Path, origin: &CheckoutOrigin) -> PathBuf {
    root.join(&origin.worktree_name)
}

/// The branch of the worktree of `origin`.
pub fn branch(origin: &CheckoutOrigin) -> String {
    format!("{BRANCH_PREFIX}{}", origin.worktree_name)
}

/// The folder a thread of the worktree at `worktree` works in: the project's folder there.
pub fn mapped_dir(worktree: &Path, origin: &CheckoutOrigin) -> PathBuf {
    match origin.relative_path.as_str() {
        "" => worktree.to_path_buf(),
        relative => worktree.join(relative),
    }
}

/// Make the worktree of `origin` under `root`, from its pinned commit, on its own branch,
/// and check it; one made before (by a call whose answer was lost) is checked instead.
/// Returns the folder the thread works in.
pub fn prepare(root: &Path, origin: &CheckoutOrigin) -> Result<PathBuf> {
    let worktree = worktree_path(root, origin);
    if worktree.exists() {
        return adopt(root, origin);
    }
    let repo_root = PathBuf::from(&origin.repo_root);
    ensure!(
        common_dir(&repo_root)? == Path::new(&origin.common_dir),
        "{} is no longer the repository the thread was made in",
        repo_root.display()
    );
    ensure!(
        run(git(&repo_root).args(["cat-file", "-e", &format!("{}^{{commit}}", origin.base_oid)]))
            .is_ok(),
        "The commit the worktree starts from ({}) is no longer in the repository",
        short(&origin.base_oid)
    );
    if !origin.relative_path.is_empty() {
        let tree = format!("{}:{}", origin.base_oid, origin.relative_path);
        ensure!(
            run(git(&repo_root).args(["cat-file", "-e", &tree])).is_ok(),
            "{} is not in the commit the worktree starts from ({})",
            origin.relative_path,
            short(&origin.base_oid)
        );
    }
    ensure!(
        !inside(&worktree, &repo_root),
        "The worktree would be inside the project's own checkout: {}",
        worktree.display()
    );
    std::fs::create_dir_all(root).with_context(|| format!("Could not make {}", root.display()))?;
    let branch = branch(origin);
    run(git(&repo_root)
        .arg("worktree")
        .arg("add")
        .arg("-b")
        .arg(&branch)
        .arg(&worktree)
        .arg(&origin.base_oid))
    .with_context(|| format!("Could not make the worktree {}", worktree.display()))?;
    check(root, origin, true)
}

/// Check the worktree of `origin` under `root`, made before: the repository's, on its
/// branch, the project in it. The thread's own commits may have moved it on since.
/// Returns the folder the thread works in.
pub fn reopen(root: &Path, origin: &CheckoutOrigin) -> Result<PathBuf> {
    check(root, origin, false)
}

/// Take a worktree found where `origin`'s goes as the one made for it, when it is just
/// what was made: the repository's, on its branch, at the pinned commit. Anything else is
/// reported, and left as it is.
fn adopt(root: &Path, origin: &CheckoutOrigin) -> Result<PathBuf> {
    check(root, origin, true).with_context(|| {
        format!(
            "{} is there already, and is not the worktree this thread was to have",
            worktree_path(root, origin).display()
        )
    })
}

/// Check the worktree of `origin` under `root`; `fresh` when it must still be at the
/// pinned commit. Returns the folder the thread works in.
fn check(root: &Path, origin: &CheckoutOrigin, fresh: bool) -> Result<PathBuf> {
    let worktree = worktree_path(root, origin);
    ensure!(
        worktree.is_dir(),
        "The thread's worktree is gone: {}",
        worktree.display()
    );
    let worktree = canonical(&worktree)?;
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
    let registered = run(git(&worktree).args(["worktree", "list", "--porcelain"]))?;
    let listed = registered
        .lines()
        .filter_map(|line| line.strip_prefix("worktree "))
        .any(|path| canonical(Path::new(path)).is_ok_and(|path| path == worktree));
    ensure!(
        listed,
        "{} is not registered with its repository",
        worktree.display()
    );
    let head_branch = run(git(&worktree).args(["symbolic-ref", "-q", "HEAD"])).unwrap_or_default();
    let expected = format!("refs/heads/{}", branch(origin));
    ensure!(
        head_branch.trim() == expected,
        "{} is not on its branch {}",
        worktree.display(),
        branch(origin)
    );
    if fresh {
        let head = run(git(&worktree).args(["rev-parse", "--verify", "HEAD^{commit}"]))?;
        ensure!(
            head.trim() == origin.base_oid,
            "{} is not at the commit it was to start from ({})",
            worktree.display(),
            short(&origin.base_oid)
        );
    }
    let dir = mapped_dir(&worktree, origin);
    ensure!(
        dir.is_dir(),
        "{} has no {}",
        worktree.display(),
        origin.relative_path
    );
    let dir = canonical(&dir)?;
    ensure!(
        dir.starts_with(&worktree),
        "{} leads out of the worktree",
        origin.relative_path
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
            &format!("refs/heads/{BRANCH_PREFIX}{name}"),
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
    let path = std::fs::canonicalize(path)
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

        let dir = prepare(&fixture.worktrees, &origin).unwrap();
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
            branch(&origin)
        );
        assert!(!worktree.join("later.txt").exists() && !dir.join("uncommitted.txt").exists());
        assert!(dir.join("Shop.slnx").is_file());
        assert_eq!(
            fixture.git(&["symbolic-ref", "--short", "HEAD"]).trim(),
            "release"
        );
        assert_eq!(fixture.git(&["status", "--porcelain"]), status_before);

        assert_eq!(
            prepare(&fixture.worktrees, &origin).unwrap(),
            dir,
            "a second prepare checks the one made"
        );
        assert_eq!(reopen(&fixture.worktrees, &origin).unwrap(), dir);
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
            reopen(&fixture.worktrees, &origin).unwrap(),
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
        let dir = prepare(&fixture.worktrees, &origin).unwrap();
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
