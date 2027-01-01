//! Changing the project's files, as the Solution Explorer and agents do it:
//! renaming, new files and folders, copying, moving and deleting. Each returns
//! where the file or folder is now, and keeps open documents, the navigation
//! history and breakpoints with what moved or went.

use std::fs;
use std::path::{Path, PathBuf};

use super::Workspace;
use super::WorkspaceState as _;
use crate::explorer;
use crate::paths::{self, same_path};

impl Workspace {
    /// Open documents and breakpoints in what moved go with it.
    fn follow_move(&mut self, from: &Path, to: &Path) {
        self.navigation.rename(from, to);
        for editors in self.frontends.others_mut() {
            editors.navigation.rename(from, to);
        }
        for ix in 0..self.docs.len() {
            let Some(path) = paths::moved(&self.docs[ix].path, from, to) else {
                continue;
            };
            let old = self.docs[ix].path.clone();
            let doc = &mut self.docs[ix];
            doc.move_to(path.clone());
            if !doc.is_diff() {
                self.server_doc_moved(&old, &path);
            }
        }
        if self.marks.breakpoints.rename(from, to) {
            self.refresh_debug_marks();
        }
        self.persist();
        self.changed();
    }

    /// Rename the file or folder `from` to `name` (in the same folder).
    pub fn rename_path(&mut self, from: &Path, name: &str) -> anyhow::Result<PathBuf> {
        anyhow::ensure!(from.exists(), "No such file or folder: {}", from.display());
        self.check_not_project_folder(from)?;
        if name == paths::file_name(from) {
            return Ok(from.to_path_buf());
        }
        check_name(name)?;
        let to = from.with_file_name(name);
        // A change of case only is the same file on Windows.
        anyhow::ensure!(!to.exists() || same_path(&to, from), "'{name}' already exists");
        fs::rename(from, &to).map_err(|e| anyhow::anyhow!("Could not rename {}: {e}", paths::file_name(from)))?;
        self.follow_move(from, &to);
        self.refresh_paths(&[from, &to]);
        Ok(to)
    }

    /// Create an empty file (opened in a tab) or a folder named `name` in `dir`.
    pub fn create_path(&mut self, dir: &Path, name: &str, folder: bool) -> anyhow::Result<PathBuf> {
        let path = if folder {
            create_folder(dir, name)?
        } else {
            let path = new_path(dir, name)?;
            fs::OpenOptions::new().write(true).create_new(true).open(&path).map_err(|e| anyhow::anyhow!("Could not create {name}: {e}"))?;
            self.open_file(&path, true);
            path
        };
        self.refresh_paths(&[&path]);
        Ok(path)
    }

    /// Move the file or folder `from` into `folder`, keeping its name.
    pub fn move_path(&mut self, from: &Path, folder: &Path) -> anyhow::Result<PathBuf> {
        anyhow::ensure!(from.exists(), "No such file or folder: {}", from.display());
        anyhow::ensure!(folder.is_dir(), "No such folder: {}", folder.display());
        self.check_not_project_folder(from)?;
        let name = paths::file_name(from);
        anyhow::ensure!(paths::can_move_into(from, folder), "'{name}' cannot move into {}", folder.display());
        let to = folder.join(&name);
        anyhow::ensure!(!to.exists(), "'{name}' already exists in {}", paths::file_name(folder));
        fs::rename(from, &to).map_err(|e| anyhow::anyhow!("Could not move {name}: {e}"))?;
        self.follow_move(from, &to);
        self.refresh_paths(&[from, &to]);
        Ok(to)
    }

    /// Copy the file `from` into `folder`, as `Name - Copy.ext` when its name is taken there.
    pub fn copy_path(&mut self, from: &Path, folder: &Path) -> anyhow::Result<PathBuf> {
        anyhow::ensure!(from.is_file(), "No such file: {}", from.display());
        anyhow::ensure!(folder.is_dir(), "No such folder: {}", folder.display());
        let name = explorer::paste_name(&paths::file_name(from), |name| folder.join(name).exists());
        let to = folder.join(&name);
        fs::copy(from, &to).map_err(|e| anyhow::anyhow!("Could not copy to {name}: {e}"))?;
        self.refresh_paths(&[&to]);
        Ok(to)
    }

    /// Delete `path` and what is in it for good; its open documents close, unsaved or not.
    pub fn delete_path(&mut self, path: &Path) -> anyhow::Result<()> {
        self.check_not_project_folder(path)?;
        let deleted = match path.is_dir() {
            true => fs::remove_dir_all(path),
            false => fs::remove_file(path),
        };
        deleted.map_err(|e| anyhow::anyhow!("Could not delete {}: {e}", path.display()))?;
        while let Some(ix) = self.docs.position(|d| !d.is_diff() && d.path.starts_with(path)) {
            self.remove_document(ix, true);
        }
        if self.marks.breakpoints.remove(path) {
            self.refresh_debug_marks();
        }
        self.persist();
        self.refresh_paths(&[path]);
        Ok(())
    }
}

/// Create a folder named `name` in `dir`, of a project or not: where it is.
pub fn create_folder(dir: &Path, name: &str) -> anyhow::Result<PathBuf> {
    let path = new_path(dir, name)?;
    fs::create_dir(&path).map_err(|e| anyhow::anyhow!("Could not create folder {name}: {e}"))?;
    Ok(path)
}

/// Where a new file or folder named `name` in `dir` goes, when nothing is there yet.
fn new_path(dir: &Path, name: &str) -> anyhow::Result<PathBuf> {
    anyhow::ensure!(dir.is_dir(), "No such folder: {}", dir.display());
    check_name(name)?;
    let path = dir.join(name);
    anyhow::ensure!(!path.exists(), "'{name}' already exists");
    Ok(path)
}

/// A file or folder name: one path component.
fn check_name(name: &str) -> anyhow::Result<()> {
    anyhow::ensure!(!name.is_empty() && !name.contains(['/', '\\']) && name != "." && name != "..", "'{name}' is not a valid name");
    Ok(())
}
