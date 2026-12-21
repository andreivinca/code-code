//! Explorer model: the tree of a project's files, as its plugin arranges them
//! (a solution's folders, projects and their files), or the files of a folder.
//!
//! Scanning happens on a background thread into plain [`Node`]s (which are
//! `Send`); frontends turn them into the rows they draw.

use std::collections::HashSet;
use std::fs;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::paths;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NodeKind {
    /// The whole project, when the plugin's tree has a row for it (the solution).
    Root,
    /// A grouping of the plugin's that is no folder on disk (a solution folder).
    Group,
    /// A project of several in one (a solution's project).
    Project,
    Folder,
    File,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Node {
    pub id: String,
    pub label: String,
    pub children: Vec<Node>,
}

/// The row a new file's name is typed in, until the file exists.
pub const NEW_FILE_ID: &str = "new:file";
/// The row a new folder's name is typed in, until the folder exists.
pub const NEW_FOLDER_ID: &str = "new:folder";

/// Ids encode what a row is: `root:`, `group:<key>`, `p:<key>`, `d:<path>`, `f:<path>`,
/// and [`NEW_FILE_ID`] or [`NEW_FOLDER_ID`] for a name being typed. The keys are
/// the plugin's own.
pub fn kind_of(id: &str) -> NodeKind {
    if id == NEW_FOLDER_ID {
        return NodeKind::Folder;
    }
    match id.split_once(':').map(|(k, _)| k) {
        Some("root") => NodeKind::Root,
        Some("group") => NodeKind::Group,
        Some("p") => NodeKind::Project,
        Some("d") => NodeKind::Folder,
        _ => NodeKind::File,
    }
}

pub const ROOT_ID: &str = "root:";

pub fn group_id(key: &str) -> String {
    format!("group:{key}")
}

pub fn project_id(key: &str) -> String {
    format!("p:{key}")
}

/// The plugin's key of a project row.
pub fn project_key(id: &str) -> Option<&str> {
    id.strip_prefix("p:")
}

pub fn dir_id(path: &Path) -> String {
    format!("d:{}", path.display())
}

pub fn file_id(path: &Path) -> String {
    format!("f:{}", path.display())
}

pub fn path_of(id: &str) -> Option<PathBuf> {
    id.strip_prefix("f:").or_else(|| id.strip_prefix("d:")).map(PathBuf::from)
}

/// The folder a row stands for, when it is a folder's row.
pub fn folder_of(id: &str) -> Option<PathBuf> {
    path_of(id).filter(|_| kind_of(id) == NodeKind::Folder)
}

/// A directory entry for the explorer. Links are leaves, even when they point to directories.
pub struct FolderEntry {
    pub path: PathBuf,
    pub name: String,
    pub is_dir: bool,
}

/// Share filesystem traversal rules while each plugin chooses what to hide and how to group it.
pub fn directory_entries(dir: &Path) -> impl Iterator<Item = FolderEntry> {
    fs::read_dir(dir).into_iter().flatten().filter_map(|entry| {
        let entry = entry.ok()?;
        let path = entry.path();
        let is_dir = entry.file_type().ok()?.is_dir();
        if !is_dir && code_code_storage::is_partial(&path) {
            return None;
        }
        let name = entry.file_name().to_string_lossy().into_owned();
        Some(FolderEntry { path, name, is_dir })
    })
}

/// The files of a folder project: everything but `.git`, `node_modules` and the folders in `skip`.
pub(crate) fn scan_folder(dir: &Path, skip: &HashSet<PathBuf>) -> Node {
    Node { id: dir_id(dir), label: paths::file_name(dir), children: folder_nodes(dir, skip) }
}

fn folder_nodes(dir: &Path, skip: &HashSet<PathBuf>) -> Vec<Node> {
    let mut dirs = Vec::new();
    let mut files = Vec::new();
    for FolderEntry { path, name, is_dir } in directory_entries(dir) {
        if is_dir {
            if name == ".git" || name == "node_modules" || skip.contains(&path) {
                continue;
            }
            dirs.push(Node { id: dir_id(&path), label: name, children: folder_nodes(&path, skip) });
        } else {
            files.push(Node { id: file_id(&path), label: name, children: Vec::new() });
        }
    }
    dirs.sort_by_key(|d| d.label.to_lowercase());
    files.sort_by_key(|f| f.label.to_lowercase());
    dirs.extend(files);
    dirs
}

/// Put `child` first among the children of the node with id `parent`, at or below `node`.
pub fn insert_first(node: &mut Node, parent: &str, child: Node) -> bool {
    match find_mut(node, parent) {
        Some(parent) => {
            parent.children.insert(0, child);
            true
        }
        None => false,
    }
}

fn find_mut<'a>(node: &'a mut Node, id: &str) -> Option<&'a mut Node> {
    if node.id == id {
        return Some(node);
    }
    node.children.iter_mut().find_map(|child| find_mut(child, id))
}

/// The name a pasted `name` gets where `taken` names are in use, as Visual Studio
/// names it: `Program.cs`, else `Program - Copy.cs`, else `Program - Copy (2).cs`, ...
pub(crate) fn paste_name(name: &str, taken: impl Fn(&str) -> bool) -> String {
    if !taken(name) {
        return name.to_string();
    }
    let (stem, extension) = match name.rsplit_once('.') {
        Some((stem, extension)) if !stem.is_empty() => (stem, format!(".{extension}")),
        _ => (name, String::new()),
    };
    (1..)
        .map(|n| match n {
            1 => format!("{stem} - Copy{extension}"),
            n => format!("{stem} - Copy ({n}){extension}"),
        })
        .find(|candidate| !taken(candidate))
        .unwrap_or_default()
}

/// The paths of every file at or below `node`.
pub fn collect_files(node: &Node, out: &mut Vec<PathBuf>) {
    if let Some(path) = node.id.strip_prefix("f:") {
        out.push(PathBuf::from(path));
    }
    for child in &node.children {
        collect_files(child, out);
    }
}

/// Initial expansion: the solution, like VS, or the folder of a folder project.
pub fn default_expanded(root: &Node, out: &mut HashSet<String>) {
    out.insert(root.id.clone());
}

/// Ids from the root to the item for `path`, to reveal it in the tree.
pub fn ancestors_of(node: &Node, target: &str, trail: &mut Vec<String>) -> bool {
    if node.id == target {
        return true;
    }
    trail.push(node.id.clone());
    for child in &node.children {
        if ancestors_of(child, target, trail) {
            return true;
        }
    }
    trail.pop();
    false
}

#[cfg(test)]
mod tests {
    use super::*;

    fn file(label: &str) -> Node {
        Node { id: format!("f:{label}"), label: label.into(), children: Vec::new() }
    }

    #[test]
    fn scans_hide_partial_writes_and_keep_unrelated_files() {
        let dir = tempfile::tempdir().unwrap();
        for name in [".code-code-123456abcdef.partial", "notes.code-code-partial", "README"] {
            fs::write(dir.path().join(name), "").unwrap();
        }
        fs::create_dir(dir.path().join("node_modules")).unwrap();
        fs::create_dir(dir.path().join("src")).unwrap();
        #[cfg(unix)]
        std::os::unix::fs::symlink(dir.path(), dir.path().join("src/back")).unwrap();
        let root = scan_folder(dir.path(), &HashSet::new());
        assert_eq!(root.children.iter().map(|n| n.label.as_str()).collect::<Vec<_>>(), ["src", "notes.code-code-partial", "README"]);
        #[cfg(unix)]
        assert_eq!(kind_of(&root.children[0].children[0].id), NodeKind::File);
    }

    #[test]
    fn pasted_names_follow_visual_studio() {
        let taken = |names: &'static [&'static str]| move |name: &str| names.contains(&name);
        assert_eq!(paste_name("Program.cs", taken(&[])), "Program.cs");
        assert_eq!(paste_name("Program.cs", taken(&["Program.cs"])), "Program - Copy.cs");
        assert_eq!(paste_name("Program.cs", taken(&["Program.cs", "Program - Copy.cs"])), "Program - Copy (2).cs");
        assert_eq!(paste_name("Dockerfile", taken(&["Dockerfile"])), "Dockerfile - Copy");
        assert_eq!(paste_name(".gitignore", taken(&[".gitignore"])), ".gitignore - Copy");
    }

    #[test]
    fn inserts_first_under_the_parent() {
        let mut root = Node { id: "p:0".into(), label: "App".into(), children: vec![Node { id: "d:x".into(), label: "x".into(), children: vec![file("a")] }] };
        assert!(insert_first(&mut root, "d:x", file("new")));
        assert_eq!(root.children[0].children[0].label, "new");
        assert!(!insert_first(&mut root, "d:nope", file("new")));
    }
}
