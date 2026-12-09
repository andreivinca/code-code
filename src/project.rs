//! What a project in code-code is: a .NET solution, or a folder of files. The
//! kind decides what the IDE offers for it; files, git, search and terminals
//! work in every kind.

use std::path::{Path, PathBuf};
use std::rc::Rc;

use serde::{Deserialize, Serialize};

use crate::dotnet::Solution;
use crate::paths;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ProjectKind {
    /// A `.sln`, `.slnx` or project file: build, run, debug and C# code intelligence.
    DotNet,
    /// A folder, with nothing but its files.
    Folder,
}

impl ProjectKind {
    /// The kind of project `path` opens as: a folder is a folder, a file a .NET solution.
    pub fn of(path: &Path) -> Self {
        if path.is_dir() {
            ProjectKind::Folder
        } else {
            ProjectKind::DotNet
        }
    }

    /// The name agents see.
    pub fn as_str(self) -> &'static str {
        match self {
            ProjectKind::DotNet => "dotnet",
            ProjectKind::Folder => "folder",
        }
    }
}

/// An open project.
pub enum Project {
    DotNet(Rc<Solution>),
    Folder {
        path: PathBuf,
        name: String,
    },
}

impl Project {
    pub fn open(path: &Path, kind: ProjectKind) -> anyhow::Result<Self> {
        match kind {
            ProjectKind::DotNet => Ok(Project::DotNet(Rc::new(Solution::open(path)?))),
            ProjectKind::Folder => {
                anyhow::ensure!(path.is_dir(), "No such folder: {}", path.display());
                let path = paths::canonical(path).unwrap_or_else(|| path.to_path_buf());
                Ok(Project::Folder { name: paths::file_name(&path), path })
            }
        }
    }

    pub fn kind(&self) -> ProjectKind {
        match self {
            Project::DotNet(_) => ProjectKind::DotNet,
            Project::Folder { .. } => ProjectKind::Folder,
        }
    }

    /// What was opened: the solution file, or the folder.
    pub fn path(&self) -> &Path {
        match self {
            Project::DotNet(solution) => &solution.path,
            Project::Folder { path, .. } => path,
        }
    }

    /// The folder holding the project's files.
    pub fn dir(&self) -> &Path {
        match self {
            Project::DotNet(solution) => &solution.dir,
            Project::Folder { path, .. } => path,
        }
    }

    pub fn name(&self) -> &str {
        match self {
            Project::DotNet(solution) => &solution.name,
            Project::Folder { name, .. } => name,
        }
    }

    /// The .NET solution, for a .NET project.
    pub fn solution(&self) -> Option<&Rc<Solution>> {
        match self {
            Project::DotNet(solution) => Some(solution),
            Project::Folder { .. } => None,
        }
    }
}
