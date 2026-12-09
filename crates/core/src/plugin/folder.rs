//! A folder no plugin claims: its files, git, search and terminals, and nothing
//! to build or run.

use std::path::{Path, PathBuf};

use super::{ProjectModel, Scan};
use crate::{explorer, git, paths};

pub struct FolderProject {
    path: PathBuf,
    name: String,
}

impl FolderProject {
    pub fn open(path: &Path) -> anyhow::Result<Self> {
        anyhow::ensure!(path.is_dir(), "No such folder: {}", path.display());
        let path = paths::canonical(path).unwrap_or_else(|| path.to_path_buf());
        Ok(Self { name: paths::file_name(&path), path })
    }
}

impl ProjectModel for FolderProject {
    fn path(&self) -> &Path {
        &self.path
    }

    fn dir(&self) -> &Path {
        &self.path
    }

    fn name(&self) -> &str {
        &self.name
    }

    fn noun(&self) -> &'static str {
        "Folder"
    }

    fn explorer_title(&self) -> &'static str {
        "Explorer"
    }

    /// Everything but `.git` and what git ignores.
    fn scanner(&self) -> Box<dyn FnOnce() -> Scan + Send> {
        let dir = self.path.clone();
        Box::new(move || {
            let ignored = git::ignored_dirs(&dir);
            Scan { root: explorer::scan_folder(&dir, &ignored.iter().cloned().collect()), ignored }
        })
    }
}
