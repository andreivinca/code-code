//! A folder no plugin claims: its files, git, search and terminals, and nothing
//! to build or run.

use std::collections::HashSet;
use std::path::{Path, PathBuf};

use super::thread_workspace::{self, ThreadChoices};
use super::view::PluginFuture;
use super::{FOLDER_KIND, ProjectModel, ProjectPlugin, Scan, ToolInstall};
use crate::{explorer, git, paths};

/// The folder a project that opens as a folder was opened on.
pub struct ProjectFolder {
    pub dir: PathBuf,
    /// The folder's name, which is the project's.
    pub name: String,
}

impl ProjectFolder {
    /// The folder at `path`, which must be there.
    pub fn open(path: &Path) -> anyhow::Result<Self> {
        anyhow::ensure!(path.is_dir(), "No such folder: {}", path.display());
        let dir = paths::canonical(path).unwrap_or_else(|| path.to_path_buf());
        Ok(Self { name: paths::file_name(&dir), dir })
    }
}

impl Scan {
    /// The files of the folder `dir`: everything but `.git`, what git ignores and
    /// the folders in `also_ignored` (build output git may not know about).
    pub fn of_folder(dir: &Path, also_ignored: Vec<PathBuf>) -> Self {
        let (mut ignored, ignored_files) = git::ignored_under(dir, &[]);
        for folder in also_ignored {
            if !ignored.contains(&folder) {
                ignored.push(folder);
            }
        }
        let skip: HashSet<PathBuf> = ignored.iter().cloned().collect();
        Self { root: explorer::scan_folder(dir, &skip), ignored, ignored_files }
    }
}

/// The projects no other plugin claims.
pub(super) struct FolderPlugin;

impl ProjectPlugin for FolderPlugin {
    fn kind(&self) -> &'static str {
        FOLDER_KIND
    }

    fn open_label(&self) -> Option<&'static str> {
        None
    }

    fn claims(&self, path: &Path) -> bool {
        path.is_dir()
    }

    fn open(&self, path: &Path) -> anyhow::Result<Box<dyn ProjectModel>> {
        Ok(Box::new(FolderProject::open(path)?))
    }

    /// Frontends draw a folder with an icon of their own.
    fn icon(&self) -> &'static str {
        ""
    }

    fn missing_tools(&self) -> Option<ToolInstall> {
        None
    }

    fn thread_choices(&self, path: &Path) -> PluginFuture<ThreadChoices> {
        thread_workspace::checkout_choices(path)
    }
}

pub struct FolderProject {
    folder: ProjectFolder,
}

impl FolderProject {
    pub fn open(path: &Path) -> anyhow::Result<Self> {
        Ok(Self { folder: ProjectFolder::open(path)? })
    }
}

impl ProjectModel for FolderProject {
    fn path(&self) -> &Path {
        &self.folder.dir
    }

    fn dir(&self) -> &Path {
        &self.folder.dir
    }

    fn name(&self) -> &str {
        &self.folder.name
    }

    fn noun(&self) -> &'static str {
        "Folder"
    }

    fn explorer_title(&self) -> &'static str {
        "Explorer"
    }

    /// Everything but `.git` and what git ignores.
    fn scanner(&self) -> Box<dyn FnOnce() -> Scan + Send> {
        let dir = self.folder.dir.clone();
        Box::new(move || Scan::of_folder(&dir, Vec::new()))
    }
}
