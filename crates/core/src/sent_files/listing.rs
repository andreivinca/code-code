//! What of a checkout is sent to a test machine: the files Git knows or would add, for a folder
//! in a repository, else all but the output of builds.

use std::collections::VecDeque;
use std::fs;
use std::path::{Path, PathBuf};
use std::thread;

use anyhow::Context as _;

use super::{Content, FileList, SentFile, hash_of, stays_inside};
use crate::{git, paths};

/// The most files a checkout is sent with: with more, a folder was opened that is no project.
const MOST_FILES: usize = 200_000;

/// The folder where Git keeps a checkout's history, which is never sent.
const GIT_DIR: &str = ".git";

/// The folders of a project that a test machine gets.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SentFolders {
    /// The folder that holds them all.
    root: PathBuf,
    folders: Vec<PathBuf>,
    /// The names of the folders with the output of builds.
    ignored: &'static [&'static str],
}

/// The files of a checkout, as they are now.
#[derive(Debug)]
pub struct Listed {
    pub list: FileList,
    /// The paths of those that cannot be sent: links out of the checkout, and files whose
    /// names are no text.
    pub left_out: Vec<String>,
}

/// A file found, before it is read.
enum Found {
    File { path: PathBuf, executable: bool },
    Link(PathBuf),
}

impl SentFolders {
    /// What the tests of the project in `dir` need: its whole checkout when it is in one, and
    /// the folders `beside` it that it is made of. `ignored` names the folders with the output
    /// of builds, for what is in no repository.
    pub fn of(dir: &Path, beside: &[PathBuf], ignored: &'static [&'static str]) -> Self {
        let mut folders: Vec<PathBuf> = Vec::new();
        for folder in std::iter::once(dir).chain(beside.iter().map(PathBuf::as_path)) {
            if folders.iter().any(|known| folder.starts_with(known)) {
                continue;
            }
            let folder = git::repo_root(folder).and_then(|root| paths::canonical(&root)).unwrap_or_else(|| folder.to_path_buf());
            folders.retain(|known| !known.starts_with(&folder));
            folders.push(folder);
        }
        let root = folders.iter().skip(1).fold(folders[0].clone(), |root, folder| common(&root, folder));
        Self { root, folders, ignored }
    }

    /// The folder that holds all that is sent.
    pub fn root(&self) -> &Path {
        &self.root
    }

    /// List the files as they are now, reading them all.
    pub fn list(&self) -> anyhow::Result<Listed> {
        let mut found = Vec::new();
        for folder in &self.folders {
            match git::repo_root(folder) {
                Some(_) => find_in_checkout(folder, &mut found)?,
                None => self.find_in_folder(folder, &mut found)?,
            }
            anyhow::ensure!(found.len() <= MOST_FILES, "{} has more than {MOST_FILES} files: open the project itself", folder.display());
        }
        let readers = thread::available_parallelism().map_or(1, usize::from).div_ceil(2);
        let share = found.len().div_ceil(readers).max(1);
        let read: Vec<Option<anyhow::Result<Result<SentFile, String>>>> = thread::scope(|scope| {
            let reading: Vec<_> = found.chunks(share).map(|found| scope.spawn(move || found.iter().map(|found| self.read(found).transpose()).collect::<Vec<_>>())).collect();
            reading.into_iter().flat_map(|reading| reading.join().unwrap_or_else(|panic| std::panic::resume_unwind(panic))).collect()
        });
        let (mut list, mut left_out) = (FileList::default(), Vec::new());
        for file in read.into_iter().flatten() {
            match file? {
                Ok(file) => list.files.push(file),
                Err(path) => left_out.push(path),
            }
        }
        Ok(Listed { list, left_out })
    }

    /// Add to `found` the files below `folder`, which is in no repository.
    fn find_in_folder(&self, folder: &Path, found: &mut Vec<Found>) -> anyhow::Result<()> {
        let mut folders = VecDeque::from([folder.to_path_buf()]);
        while let Some(folder) = folders.pop_front() {
            for entry in fs::read_dir(&folder).with_context(|| format!("Could not read {}", folder.display()))? {
                let entry = entry?;
                let (path, kind, name) = (entry.path(), entry.file_type()?, entry.file_name());
                if kind.is_symlink() {
                    found.push(Found::Link(path));
                } else if kind.is_file() {
                    found.push(Found::File { executable: is_executable(&path), path });
                } else if kind.is_dir() && name != GIT_DIR && !self.ignored.iter().any(|ignored| name.eq_ignore_ascii_case(ignored)) {
                    folders.push_back(path);
                }
            }
            if found.len() > MOST_FILES {
                break;
            }
        }
        Ok(())
    }

    /// The file `found`, or the path of one that cannot be sent; `None` when it was deleted.
    fn read(&self, found: &Found) -> anyhow::Result<Option<Result<SentFile, String>>> {
        let (Found::File { path, .. } | Found::Link(path)) = found;
        let Some(sent) = self.spelled(path) else {
            return Ok(Some(Err(path.display().to_string())));
        };
        let content = match found {
            Found::Link(_) => {
                let to = fs::read_link(path).with_context(|| format!("Could not read {}", path.display()))?;
                match to.to_str().map(|to| to.replace('\\', "/")).filter(|to| stays_inside(&sent, to)) {
                    Some(to) => Content::Link { to },
                    None => return Ok(Some(Err(sent))),
                }
            }
            Found::File { executable, .. } => {
                let file = match fs::File::open(path) {
                    Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
                    opened => opened.with_context(|| format!("Could not read {}", path.display()))?,
                };
                let size = file.metadata()?.len();
                let hash = hash_of(file).with_context(|| format!("Could not read {}", path.display()))?;
                Content::File { size, hash, executable: *executable }
            }
        };
        Ok(Some(Ok(SentFile { path: sent, content })))
    }

    /// `path` from the top folder sent, as the list writes it; `None` when a name in it is no text.
    fn spelled(&self, path: &Path) -> Option<String> {
        let names: Option<Vec<&str>> = path.strip_prefix(&self.root).ok()?.components().map(|name| name.as_os_str().to_str()).collect();
        Some(names?.join("/"))
    }
}

/// Add to `found` the files Git knows in the folder `dir` of a checkout, or would add, and
/// those of its submodules.
fn find_in_checkout(dir: &Path, found: &mut Vec<Found>) -> anyhow::Result<()> {
    for file in git::files(dir).map_err(anyhow::Error::msg)? {
        let path = file.path;
        let Ok(metadata) = fs::symlink_metadata(&path) else {
            continue;
        };
        if metadata.is_symlink() {
            found.push(Found::Link(path));
        } else if metadata.is_file() {
            found.push(Found::File { executable: file.executable || is_executable(&path), path });
        } else if file.is_submodule && path.join(GIT_DIR).exists() {
            find_in_checkout(&path, found)?;
        }
    }
    Ok(())
}

/// The deepest folder that holds both `one` and `other`.
fn common(one: &Path, other: &Path) -> PathBuf {
    one.components().zip(other.components()).take_while(|(one, other)| one == other).map(|(one, _)| one).collect()
}

#[cfg(unix)]
fn is_executable(path: &Path) -> bool {
    use std::os::unix::fs::PermissionsExt as _;
    fs::metadata(path).is_ok_and(|metadata| metadata.permissions().mode() & 0o100 != 0)
}

/// Windows does not say it of a file: only Git does.
#[cfg(not(unix))]
fn is_executable(_: &Path) -> bool {
    false
}

#[cfg(all(test, unix))]
mod tests {
    use std::fs;
    use std::os::unix::fs::{PermissionsExt as _, symlink};
    use std::path::Path;
    use std::process::Command;

    use super::{Content, Listed, SentFolders};

    fn write(path: &Path, text: &str) {
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, text).unwrap();
    }

    fn paths(listed: &Listed) -> Vec<&str> {
        let mut paths: Vec<&str> = listed.list.files.iter().map(|file| file.path.as_str()).collect();
        paths.sort_unstable();
        paths
    }

    #[test]
    fn a_checkout_is_sent_whole_without_what_git_ignores() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().canonicalize().unwrap();
        write(&root.join("app/run.sh"), "echo");
        write(&root.join("lib/new.txt"), "new");
        write(&root.join("app/out/built"), "built");
        write(&root.join("gone"), "gone");
        write(&root.join(".gitignore"), "out\n");
        fs::set_permissions(root.join("app/run.sh"), fs::Permissions::from_mode(0o755)).unwrap();
        symlink("../lib", root.join("app/lib")).unwrap();
        symlink("/etc/hosts", root.join("app/hosts")).unwrap();
        assert!(Command::new("git").args(["init", "-q"]).current_dir(&root).status().unwrap().success());
        assert!(Command::new("git").args(["add", "gone", "app/run.sh"]).current_dir(&root).status().unwrap().success());
        fs::remove_file(root.join("gone")).unwrap();

        let folders = SentFolders::of(&root.join("app"), &[], &[]);
        assert_eq!(folders.root(), root);
        let listed = folders.list().unwrap();
        assert_eq!(paths(&listed), [".gitignore", "app/lib", "app/run.sh", "lib/new.txt"]);
        assert_eq!(listed.left_out, ["app/hosts"]);
        let run = listed.list.files.iter().find(|file| file.path == "app/run.sh").unwrap();
        assert!(matches!(&run.content, Content::File { size: 4, executable: true, .. }));
    }

    #[test]
    fn a_project_in_no_repository_is_sent_with_the_folders_it_is_made_of() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().canonicalize().unwrap();
        write(&root.join("app/app.txt"), "app");
        write(&root.join("app/bin/built"), "built");
        write(&root.join("lib/lib.txt"), "lib");
        write(&root.join("other/other.txt"), "other");
        let folders = SentFolders::of(&root.join("app"), &[root.join("app/inner"), root.join("lib")], &["bin"]);
        assert_eq!(folders.root(), root);
        assert_eq!(paths(&folders.list().unwrap()), ["app/app.txt", "lib/lib.txt"]);
    }
}
