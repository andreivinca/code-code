//! A checkout has one Git metadata directory, even when it contains several projects.
//! The IDE and agent host are separate processes. The OS releases their locks on exit.
//! Keep the empty file in place so overlapping openers always lock the same inode.

use std::fs::{File, OpenOptions};
use std::io;
use std::path::Path;

/// A shared turn or exclusive branch switch, held until dropped.
#[must_use]
pub struct Lease {
    file: File,
}

impl Drop for Lease {
    fn drop(&mut self) {
        // A concurrent fork can briefly inherit the open file until exec. Release
        // the lock at the end of our operation even while that copy is open.
        let _ = self.file.unlock();
    }
}

impl Lease {
    /// Reserve the checkout while an agent reads and modifies its files.
    pub fn turn(root: &Path) -> io::Result<Self> {
        let file = open(root)?;
        file.try_lock_shared()?;
        Ok(Self { file })
    }

    /// Refuse immediately if a turn or another switch holds this checkout.
    pub fn switch(root: &Path) -> io::Result<Self> {
        let file = open(root)?;
        file.try_lock()?;
        Ok(Self { file })
    }

    /// Do `work` while this turn holds its checkout alone, as a switch does. Refused
    /// immediately if another turn or a switch holds it. The turn goes on holding it after.
    pub fn alone<T>(&self, work: impl FnOnce() -> T) -> io::Result<T> {
        // Not every OS turns a shared lock into an exclusive one in place.
        self.file.unlock()?;
        let done = match self.file.try_lock() {
            Ok(()) => {
                let done = work();
                self.file.unlock()?;
                Ok(done)
            }
            Err(held) => Err(held.into()),
        };
        self.file.lock_shared()?;
        done
    }
}

/// A linked checkout or submodule points to its private Git directory via a gitfile.
fn open(root: &Path) -> io::Result<File> {
    let mut metadata = root.join(".git");
    if metadata.is_file() {
        let gitfile = std::fs::read_to_string(&metadata)?;
        let dir = gitfile
            .trim_end_matches(['\r', '\n'])
            .strip_prefix("gitdir: ")
            .ok_or_else(|| {
                io::Error::new(io::ErrorKind::InvalidData, "Invalid Git worktree metadata")
            })?;
        metadata = root.join(dir);
    }
    OpenOptions::new()
        .create(true)
        .truncate(false)
        .read(true)
        .write(true)
        .open(metadata.join("code-code.activity"))
}
