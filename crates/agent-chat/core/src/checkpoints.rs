//! The checkpoints taken around each turn, as code-code's: commits of the work tree
//! kept under hidden refs ([`REF_PREFIX`]), made by code-code rather than Agentloft,
//! without touching the user's index or branches.

use std::path::Path;
use std::process::{Command, Stdio};

use anyhow::{Context as _, Result, bail};

/// Where the checkpoints are kept: `<prefix>/<thread>/<turn>-before` and `-after`.
pub(crate) const REF_PREFIX: &str = "refs/code-code/checkpoints";

/// Who makes the checkpoint commits, as their author and committer.
const NAME: &str = "code-code";
const EMAIL: &str = "checkpoints@code-code.local";

/// Commit the work tree under `dir` as it is (tracked and untracked files, as
/// `.gitignore` allows) and keep it under `ref_name`; the commit's parent is `HEAD`
/// as it was when the snapshot began. Returns the commit's id. Blocking.
pub(crate) fn checkpoint(dir: &Path, ref_name: &str, message: &str) -> Result<String> {
    let head = run(git(dir).args(["rev-parse", "--verify", "-q", "HEAD"])).ok().map(|head| head.trim().to_owned()).filter(|head| !head.is_empty());
    let tree = loft_git::snapshot_tree(dir)?;
    let mut commit = git(dir);
    commit
        .args(["commit-tree", &tree, "-m", message])
        .env("GIT_AUTHOR_NAME", NAME)
        .env("GIT_AUTHOR_EMAIL", EMAIL)
        .env("GIT_COMMITTER_NAME", NAME)
        .env("GIT_COMMITTER_EMAIL", EMAIL);
    if let Some(parent) = &head {
        commit.args(["-p", parent]);
    }
    let commit = run(&mut commit)?.trim().to_owned();
    run(git(dir).args(["update-ref", ref_name, &commit]))?;
    Ok(commit)
}

fn git(dir: &Path) -> Command {
    let mut cmd = Command::new("git");
    cmd.current_dir(dir).env("GIT_OPTIONAL_LOCKS", "0").env("GIT_TERMINAL_PROMPT", "0").env("LC_ALL", "C").stdin(Stdio::null());
    cmd
}

fn run(cmd: &mut Command) -> Result<String> {
    let out = cmd.output().context("run git")?;
    if !out.status.success() {
        bail!("git {:?} failed: {}", cmd.get_args().collect::<Vec<_>>(), String::from_utf8_lossy(&out.stderr).trim());
    }
    Ok(String::from_utf8_lossy(&out.stdout).into_owned())
}

#[cfg(test)]
mod tests {
    use super::{REF_PREFIX, checkpoint, git, run};

    #[test]
    fn a_checkpoint_is_code_codes_and_leaves_the_index_and_branch_alone() {
        let repo = tempfile::tempdir().unwrap();
        let dir = repo.path();
        run(git(dir).args(["init", "-q"])).unwrap();
        std::fs::write(dir.join("a.txt"), "one").unwrap();
        run(git(dir).args(["add", "a.txt"])).unwrap();
        run(git(dir).args(["-c", "user.name=me", "-c", "user.email=me@here", "commit", "-q", "-m", "first"])).unwrap();
        let head = run(git(dir).args(["rev-parse", "HEAD"])).unwrap();
        std::fs::write(dir.join("b.txt"), "two").unwrap();

        let ref_name = format!("{REF_PREFIX}/t/1-after");
        let sha = checkpoint(dir, &ref_name, "code-code checkpoint").unwrap();

        assert_eq!(run(git(dir).args(["rev-parse", &ref_name])).unwrap().trim(), sha);
        assert_eq!(run(git(dir).args(["log", "-1", "--format=%an <%ae>|%cn|%P", &sha])).unwrap().trim(), format!("code-code <checkpoints@code-code.local>|code-code|{}", head.trim()));
        assert_eq!(run(git(dir).args(["show", &format!("{sha}:b.txt")])).unwrap(), "two");
        assert_eq!(run(git(dir).args(["rev-parse", "HEAD"])).unwrap(), head);
        assert_eq!(run(git(dir).args(["status", "--porcelain"])).unwrap(), "?? b.txt\n");
    }
}
