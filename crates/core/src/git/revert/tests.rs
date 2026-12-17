use std::path::{Path, PathBuf};
use std::process::Command;

use super::super::{Change, status};
use super::{Reviewed, revert, revert_reviewed, revert_versions};

/// A repository of its own in the temporary folder, gone with it.
struct Repo(PathBuf);

impl Repo {
    /// A repository named after `name`, with `files` committed, each holding "committed".
    fn new(name: &str, files: &[&str]) -> Self {
        let repo = Self::empty(name);
        for file in files {
            repo.put(file, "committed");
        }
        repo.git(&["add", "--", "."]);
        repo.git(&["-c", "user.name=t", "-c", "user.email=t@t", "commit", "-q", "-m", "base"]);
        repo
    }

    /// A repository named after `name`, without a commit.
    fn empty(name: &str) -> Self {
        let dir = std::env::temp_dir().join(format!("code-code-revert-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let repo = Self(dir);
        repo.git(&["init", "-q", "-b", "main"]);
        repo
    }

    fn path(&self) -> &Path {
        &self.0
    }

    fn git(&self, args: &[&str]) -> String {
        let output = Command::new("git").arg("-C").arg(&self.0).args(args).output().unwrap();
        assert!(output.status.success(), "git {args:?}: {}", String::from_utf8_lossy(&output.stderr));
        String::from_utf8_lossy(&output.stdout).trim().to_owned()
    }

    fn put(&self, file: &str, text: &str) {
        std::fs::write(self.0.join(file), text).unwrap();
    }

    fn read(&self, file: &str) -> String {
        std::fs::read_to_string(self.0.join(file)).unwrap()
    }

    /// The object the index holds for `file`.
    fn staged(&self, file: &str) -> String {
        self.git(&["--literal-pathspecs", "rev-parse", &format!(":{file}")])
    }

    /// The change at `rel`, as git lists it now.
    fn change(&self, rel: &str) -> Change {
        status(&self.0).unwrap().into_iter().find(|change| change.rel == rel).unwrap()
    }
}

impl Drop for Repo {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

#[test]
fn a_path_with_brackets_reverts_that_file_alone() {
    let repo = Repo::new("brackets", &["[id].tsx", "i.tsx"]);
    for file in ["[id].tsx", "i.tsx"] {
        repo.put(file, "staged");
        repo.git(&["add", "--", file]);
        repo.put(file, "edited");
    }
    let staged = repo.staged("i.tsx");
    revert(repo.path(), &repo.change("[id].tsx")).unwrap();
    assert_eq!(repo.read("[id].tsx"), "committed");
    assert_eq!(repo.read("i.tsx"), "edited");
    assert_eq!(repo.staged("i.tsx"), staged, "the index lost the other file's staged version");
}

#[test]
fn a_new_file_with_brackets_leaves_the_index_of_the_others() {
    let repo = Repo::new("added", &["base.txt"]);
    for file in ["[ab].txt", "a.txt"] {
        repo.put(file, "new");
        repo.git(&["add", "--", file]);
    }
    revert(repo.path(), &repo.change("[ab].txt")).unwrap();
    assert!(!repo.path().join("[ab].txt").exists());
    assert_eq!(repo.read("a.txt"), "new");
    assert_eq!(repo.staged("a.txt"), repo.git(&["hash-object", "a.txt"]));
}

#[test]
fn names_that_look_like_options_or_plain_ones_revert() {
    let repo = Repo::new("dash", &["-n.txt", "plain.txt"]);
    for file in ["-n.txt", "plain.txt"] {
        repo.put(file, "edited");
        revert(repo.path(), &repo.change(file)).unwrap();
        assert_eq!(repo.read(file), "committed");
    }
}

#[test]
fn a_rename_whose_original_holds_new_work_is_refused_untouched() {
    let repo = Repo::new("rename-taken", &["old.txt", "other.txt"]);
    repo.git(&["mv", "old.txt", "moved.txt"]);
    repo.put("old.txt", "new work");
    repo.put("other.txt", "edited");
    let moved = repo.change("moved.txt");
    assert_eq!(moved.original.as_deref(), Some("old.txt"));
    let batch = [Reviewed::Change(repo.change("other.txt")), Reviewed::Change(moved)];
    let error = revert_reviewed(repo.path(), &batch).unwrap_err();
    assert!(error.contains("old.txt"), "{error}");
    assert_eq!(repo.read("old.txt"), "new work");
    assert_eq!(repo.read("moved.txt"), "committed");
    assert_eq!(repo.read("other.txt"), "edited", "a change before the refused one was written");
}

#[test]
fn a_rename_reverts_to_its_original() {
    let repo = Repo::new("rename", &["old.txt"]);
    repo.git(&["mv", "old.txt", "moved.txt"]);
    revert(repo.path(), &repo.change("moved.txt")).unwrap();
    assert_eq!(repo.read("old.txt"), "committed");
    assert!(!repo.path().join("moved.txt").exists());
    assert_eq!(status(repo.path()).unwrap(), vec![]);
}

#[cfg(unix)]
#[test]
fn a_dangling_link_in_a_rename_s_original_place_counts_as_taken() {
    let repo = Repo::new("rename-link", &["old.txt"]);
    repo.git(&["mv", "old.txt", "moved.txt"]);
    std::os::unix::fs::symlink("nowhere", repo.path().join("old.txt")).unwrap();
    assert!(revert(repo.path(), &repo.change("moved.txt")).is_err());
    assert!(std::fs::symlink_metadata(repo.path().join("old.txt")).unwrap().file_type().is_symlink());
}

#[test]
fn a_change_reverted_by_its_version_is_refused_once_it_moved_on() {
    let repo = Repo::new("versions", &["a.txt", "b.txt"]);
    repo.put("a.txt", "first");
    let version = |repo: &Repo, rel: &str| revert_versions(repo.path(), &[repo.change(rel)]).unwrap().remove(0).unwrap();
    let seen = version(&repo, "a.txt");
    repo.put("b.txt", "elsewhere");
    assert_eq!(version(&repo, "a.txt"), seen, "an edit of another file changed the version");
    repo.put("a.txt", "fresh");
    assert_ne!(version(&repo, "a.txt"), seen, "an edit of the same size kept the version");
    let reviewed = [Reviewed::Version { rel: "a.txt".into(), version: seen }];
    assert!(revert_reviewed(repo.path(), &reviewed).is_err());
    assert_eq!(repo.read("a.txt"), "fresh");
    repo.git(&["add", "a.txt"]);
    let staged = version(&repo, "a.txt");
    assert_ne!(staged, version(&repo, "b.txt"));
    repo.git(&["-c", "user.name=t", "-c", "user.email=t@t", "commit", "-q", "-m", "more", "--", "b.txt"]);
    assert_ne!(version(&repo, "a.txt"), staged, "a new commit kept the version");
    let reviewed = [Reviewed::Version { rel: "a.txt".into(), version: version(&repo, "a.txt") }];
    revert_reviewed(repo.path(), &reviewed).unwrap();
    assert_eq!(repo.read("a.txt"), "committed");
}

#[test]
fn a_change_named_twice_is_refused() {
    let repo = Repo::new("twice", &["a.txt"]);
    repo.put("a.txt", "edited");
    let change = Reviewed::Change(repo.change("a.txt"));
    assert!(revert_reviewed(repo.path(), &[change.clone(), change]).is_err());
    assert_eq!(repo.read("a.txt"), "edited");
}

#[test]
fn without_commits_a_new_file_is_removed() {
    let repo = Repo::empty("unborn");
    repo.put("new.txt", "new");
    repo.git(&["add", "new.txt"]);
    revert(repo.path(), &repo.change("new.txt")).unwrap();
    assert!(!repo.path().join("new.txt").exists());
}

#[test]
fn a_head_that_does_not_read_deletes_nothing() {
    let repo = Repo::new("broken", &["kept.txt"]);
    repo.put("new.txt", "new");
    let change = repo.change("new.txt");
    std::fs::write(repo.path().join(".git/refs/heads/main"), "1234567890123456789012345678901234567890\n").unwrap();
    assert!(revert(repo.path(), &change).is_err());
    assert_eq!(repo.read("new.txt"), "new");
}

/// Revert the changes at `paths` by the versions they have now, as the phone does.
fn revert_as_reviewed(repo: &Repo, paths: &[&str]) -> Result<(), String> {
    let changes: Vec<Change> = paths.iter().map(|rel| repo.change(rel)).collect();
    let versions = revert_versions(repo.path(), &changes)?;
    let reviewed = changes
        .into_iter()
        .zip(versions)
        .map(|(change, version)| Ok(Reviewed::Version { rel: change.rel, version: version? }))
        .collect::<Result<Vec<_>, String>>()?;
    revert_reviewed(repo.path(), &reviewed)
}

#[test]
fn a_folder_in_a_file_s_place_and_its_ignored_files_survive() {
    let repo = Repo::new("folder", &["first", "a"]);
    repo.put("first", "edited");
    repo.put(".git/info/exclude", "a/notes\n");
    std::fs::remove_file(repo.path().join("a")).unwrap();
    std::fs::create_dir(repo.path().join("a")).unwrap();
    repo.put("a/notes", "valuable");
    let error = revert_reviewed(repo.path(), &[Reviewed::Change(repo.change("first")), Reviewed::Change(repo.change("a"))]).unwrap_err();
    assert!(error.contains("folder"), "{error}");
    assert_eq!(repo.read("a/notes"), "valuable");
    assert_eq!(repo.read("first"), "edited", "a change before the refused one was written");
    assert!(revert_as_reviewed(&repo, &["a"]).is_err(), "the folder had a version to revert it by");
}

#[test]
fn a_staged_file_inside_a_reverted_path_survives() {
    let repo = Repo::new("index-child", &["a"]);
    std::fs::remove_file(repo.path().join("a")).unwrap();
    std::fs::create_dir(repo.path().join("a")).unwrap();
    repo.put("a/notes", "valuable");
    repo.git(&["add", "-A"]);
    let index = repo.git(&["ls-files", "--stage"]);
    assert!(revert(repo.path(), &repo.change("a")).is_err());
    assert_eq!(repo.git(&["ls-files", "--stage"]), index);
    assert_eq!(repo.read("a/notes"), "valuable");
}

#[test]
fn a_file_in_a_folder_s_place_survives() {
    let repo = Repo::empty("ancestor");
    std::fs::create_dir(repo.path().join("a")).unwrap();
    repo.put("a/f", "committed");
    repo.git(&["add", "."]);
    repo.git(&["-c", "user.name=t", "-c", "user.email=t@t", "commit", "-qm", "base"]);
    std::fs::remove_file(repo.path().join("a/f")).unwrap();
    std::fs::remove_dir(repo.path().join("a")).unwrap();
    repo.put("a", "valuable");
    assert!(revert(repo.path(), &repo.change("a/f")).is_err());
    assert_eq!(repo.read("a"), "valuable");
}

#[test]
fn a_path_git_lists_twice_is_refused() {
    let repo = Repo::new("ambiguous", &["same"]);
    repo.git(&["rm", "-q", "same"]);
    repo.put("same", "new work");
    assert_eq!(status(repo.path()).unwrap().len(), 2);
    assert!(revert_as_reviewed(&repo, &["same"]).is_err());
    assert!(revert(repo.path(), &repo.change("same")).is_err());
    assert_eq!(repo.read("same"), "new work");
}

#[cfg(unix)]
#[test]
fn an_edit_made_while_the_revert_runs_survives() {
    let repo = Repo::new("late", &["first", "last"]);
    repo.put("first", "edit-1");
    repo.put("last", "edit-2");
    // Restoring `first` runs this filter, which saves `last` as an editor would.
    repo.put(".git/info/attributes", "first filter=editor\n");
    repo.git(&["config", "filter.editor.smudge", "printf fresh > last && printf ran > marker && cat"]);
    let error = revert_as_reviewed(&repo, &["first", "last"]).unwrap_err();
    assert_eq!(repo.read("marker"), "ran");
    assert_eq!(repo.read("last"), "fresh", "{error}");
    assert!(error.contains("last") && error.contains("first reverted before it"), "{error}");
}

#[test]
fn an_edited_rename_reverts_whole() {
    let repo = Repo::new("rename-edited", &["old"]);
    repo.git(&["mv", "old", "new"]);
    repo.put("new", "edited since staging");
    revert_as_reviewed(&repo, &["new"]).unwrap();
    assert_eq!(repo.read("old"), "committed");
    assert!(!repo.path().join("new").exists());
    assert_eq!(status(repo.path()).unwrap(), vec![]);
}

#[test]
fn without_commits_a_file_edited_since_it_was_staged_is_refused() {
    let repo = Repo::empty("unborn-edited");
    repo.put("new.txt", "staged");
    repo.git(&["add", "new.txt"]);
    repo.put("new.txt", "edited");
    let index = repo.git(&["ls-files", "--stage"]);
    assert!(revert(repo.path(), &repo.change("new.txt")).is_err());
    assert_eq!(repo.read("new.txt"), "edited");
    assert_eq!(repo.git(&["ls-files", "--stage"]), index);
}

/// macOS refuses to name a file with bytes that aren't UTF-8.
#[cfg(all(unix, not(target_os = "macos")))]
#[test]
fn a_name_that_is_not_text_deletes_nothing_else() {
    use std::os::unix::ffi::OsStrExt as _;
    let repo = Repo::new("bytes", &["base"]);
    let ignored = "odd-\u{fffd}";
    repo.put(".git/info/exclude", &format!("{ignored}\n"));
    repo.put(ignored, "unrelated");
    std::fs::write(repo.path().join(std::ffi::OsStr::from_bytes(b"odd-\xff")), "changed").unwrap();
    let change = repo.change(ignored);
    assert!(revert_versions(repo.path(), std::slice::from_ref(&change)).unwrap()[0].is_err());
    assert!(revert(repo.path(), &change).is_err());
    assert_eq!(repo.read(ignored), "unrelated");
}

#[test]
fn a_staged_file_at_a_rename_s_original_is_kept() {
    let repo = Repo::new("staged-replacement", &["old"]);
    repo.git(&["mv", "old", "new"]);
    repo.put("old", "new work");
    repo.git(&["add", "old"]);
    let staged = repo.staged("old");
    let _ = revert_as_reviewed(&repo, &["new"]);
    assert_eq!(repo.read("old"), "new work");
    assert_eq!(repo.staged("old"), staged);
}
