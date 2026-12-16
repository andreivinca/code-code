//! What a client is told of this machine's folders and of the projects in its list.

use std::path::{Path, PathBuf};

use anyhow::Context as _;
use code_code_core::ide::ProjectEntry;
use code_code_core::plugin::remote::RemoteProjectInfo;
use code_code_core::plugin::{FOLDER_KIND, Plugins};
use code_code_remote_protocol::{Entry, Listing};

/// What is in the folder at `path` here, else in the home folder: its folders, and
/// the files one of `plugins` opens as a project.
pub(super) fn list_directory(plugins: &Plugins, path: Option<PathBuf>) -> anyhow::Result<Listing> {
    let path = match path {
        Some(path) => std::path::absolute(&path).with_context(|| format!("Could not read {}", path.display()))?,
        None => dirs::home_dir().ok_or_else(|| anyhow::anyhow!("There is no home folder"))?,
    };
    let kind = |path: &Path| Some(plugins.kind_of(path)).filter(|kind| *kind != FOLDER_KIND).map(str::to_string);
    let mut entries: Vec<Entry> = std::fs::read_dir(&path)
        .with_context(|| format!("Could not read {}", path.display()))?
        .flatten()
        .filter(|entry| !entry.file_name().to_string_lossy().starts_with('.'))
        .filter_map(|entry| {
            let path = entry.path();
            let folder = path.is_dir();
            let kind = kind(&path);
            (folder || kind.is_some()).then(|| Entry { name: entry.file_name().to_string_lossy().into_owned(), path, folder, kind })
        })
        .collect();
    entries.sort_by(|a, b| b.folder.cmp(&a.folder).then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase())));
    let parent = path.parent().map(Path::to_path_buf);
    Ok(Listing { path, parent, entries })
}

/// What a client's project list shows of a project of this machine.
pub(super) fn info_of(project: &ProjectEntry) -> RemoteProjectInfo {
    RemoteProjectInfo {
        name: project.name().to_string(),
        path: project.path().to_path_buf(),
        dir: project.dir().to_path_buf(),
        kind: project.kind().to_string(),
        detail: project.detail().to_string(),
    }
}
