//! Changing the project's files, as the Solution Explorer and agents do it:
//! renaming, new files and folders, copying, moving and deleting. Each returns
//! where the file or folder is now, and keeps open documents, the navigation
//! history and breakpoints with what moved or went.

use std::fs;
use std::path::{Path, PathBuf};

use super::Workspace;
use crate::explorer::{self, NodeKind};
use crate::paths::{self, same_path};

impl Workspace {
    /// The folder an explorer row stands for, where new and pasted files go: a folder, or a project's.
    pub fn folder_of_row(&self, id: &str) -> Option<PathBuf> {
        match explorer::kind_of(id) {
            NodeKind::Folder => explorer::path_of(id),
            NodeKind::Project => explorer::project_of(id).and_then(|ix| self.solution().map(|s| s.projects[ix].dir.clone())),
            _ => None,
        }
    }

    /// Where pasting or dropping on a row puts things: into the folder or project
    /// the row is, or into the folder of the file it is.
    pub fn folder_at_row(&self, id: &str) -> Option<PathBuf> {
        match explorer::kind_of(id) {
            NodeKind::File => explorer::path_of(id).and_then(|p| p.parent().map(Path::to_path_buf)),
            _ => self.folder_of_row(id),
        }
    }

    /// Open documents and breakpoints in what moved go with it.
    fn follow_move(&mut self, from: &Path, to: &Path) {
        self.navigation.rename(from, to);
        for ix in 0..self.docs.len() {
            let Some(path) = paths::moved(&self.docs[ix].path, from, to) else { continue };
            let old = self.docs[ix].path.clone();
            let doc = &mut self.docs[ix];
            doc.title = paths::file_name(&path);
            doc.path = path.clone();
            if !doc.is_diff() {
                self.csharp_doc_moved(&old, &path);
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
        self.rescan_tree();
        Ok(to)
    }

    /// Create an empty file (opened in a tab) or a folder named `name` in `dir`.
    pub fn create_path(&mut self, dir: &Path, name: &str, folder: bool) -> anyhow::Result<PathBuf> {
        anyhow::ensure!(dir.is_dir(), "No such folder: {}", dir.display());
        check_name(name)?;
        let path = dir.join(name);
        anyhow::ensure!(!path.exists(), "'{name}' already exists");
        if folder {
            fs::create_dir(&path).map_err(|e| anyhow::anyhow!("Could not create folder {name}: {e}"))?;
        } else {
            fs::OpenOptions::new().write(true).create_new(true).open(&path).map_err(|e| anyhow::anyhow!("Could not create {name}: {e}"))?;
            self.open_file(&path, true);
        }
        self.rescan_tree();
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
        self.rescan_tree();
        Ok(to)
    }

    /// Copy the file `from` into `folder`, as `Name - Copy.ext` when its name is taken there.
    pub fn copy_path(&mut self, from: &Path, folder: &Path) -> anyhow::Result<PathBuf> {
        anyhow::ensure!(from.is_file(), "No such file: {}", from.display());
        anyhow::ensure!(folder.is_dir(), "No such folder: {}", folder.display());
        let name = explorer::paste_name(&paths::file_name(from), |name| folder.join(name).exists());
        let to = folder.join(&name);
        fs::copy(from, &to).map_err(|e| anyhow::anyhow!("Could not copy to {name}: {e}"))?;
        self.rescan_tree();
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
            self.close_document(ix);
        }
        if self.marks.breakpoints.remove(path) {
            self.refresh_debug_marks();
        }
        self.persist();
        self.rescan_tree();
        Ok(())
    }

    /// The project's own folder (or one holding it) is not renamed, moved or deleted from inside it.
    pub fn check_not_project_folder(&self, path: &Path) -> anyhow::Result<()> {
        let inside = self.project.as_ref().is_some_and(|p| p.dir().starts_with(path));
        anyhow::ensure!(!inside, "{} holds the project; close the project to change it", path.display());
        Ok(())
    }
}

/// A file or folder name: one path component.
fn check_name(name: &str) -> anyhow::Result<()> {
    anyhow::ensure!(!name.is_empty() && !name.contains(['/', '\\']) && name != "." && name != "..", "'{name}' is not a valid name");
    Ok(())
}
