//! Explorer model: a solution's folders, projects and their files, or the files
//! of a folder.
//!
//! Scanning happens on a background thread into plain [`Node`]s (which are
//! `Send`); [`to_tree_items`] converts them to tree items on the UI thread.

use std::collections::HashSet;
use std::fs;
use std::path::{Path, PathBuf};

use gpui_kit::component::tree::TreeItem;

use crate::dotnet::{SlnNode, Solution};
use crate::paths;

/// Directories never shown (Visual Studio hides them as well).
const HIDDEN_DIRS: &[&str] = &["bin", "obj", "node_modules", ".vs", ".git", ".idea", ".angular", "TestResults"];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NodeKind {
    Solution,
    SolutionFolder,
    Project,
    Folder,
    File,
}

#[derive(Debug, Clone)]
pub struct Node {
    pub id: String,
    pub label: String,
    pub children: Vec<Node>,
}

/// The row a new file's name is typed in, until the file exists.
pub const NEW_FILE_ID: &str = "new:file";
/// The row a new folder's name is typed in, until the folder exists.
pub const NEW_FOLDER_ID: &str = "new:folder";

/// Ids encode what a row is: `sln:`, `sf:<name>`, `p:<index>`, `d:<path>`, `f:<path>`,
/// and [`NEW_FILE_ID`] or [`NEW_FOLDER_ID`] for a name being typed.
pub fn kind_of(id: &str) -> NodeKind {
    if id == NEW_FOLDER_ID {
        return NodeKind::Folder;
    }
    match id.split_once(':').map(|(k, _)| k) {
        Some("sln") => NodeKind::Solution,
        Some("sf") => NodeKind::SolutionFolder,
        Some("p") => NodeKind::Project,
        Some("d") => NodeKind::Folder,
        _ => NodeKind::File,
    }
}

pub fn file_id(path: &Path) -> String {
    format!("f:{}", path.display())
}

pub fn path_of(id: &str) -> Option<PathBuf> {
    id.strip_prefix("f:").or_else(|| id.strip_prefix("d:")).map(PathBuf::from)
}

pub fn project_of(id: &str) -> Option<usize> {
    id.strip_prefix("p:").and_then(|n| n.parse().ok())
}

pub fn scan(solution: &Solution) -> Node {
    let project_dirs: HashSet<PathBuf> = solution.projects.iter().map(|p| p.dir.clone()).collect();
    let children = sln_nodes(&solution.root, solution, &project_dirs, "");
    let count = solution.projects.len();
    Node {
        id: "sln:".into(),
        label: format!("Solution '{}' ({count} of {count} projects)", solution.name),
        children,
    }
}

/// The files of a folder project: everything but `.git` and the folders in `skip`.
pub fn scan_folder(dir: &Path, skip: &HashSet<PathBuf>) -> Node {
    Node { id: format!("d:{}", dir.display()), label: paths::file_name(dir), children: folder_nodes(dir, skip) }
}

fn folder_nodes(dir: &Path, skip: &HashSet<PathBuf>) -> Vec<Node> {
    let Ok(entries) = fs::read_dir(dir) else { return Vec::new() };
    let mut dirs = Vec::new();
    let mut files = Vec::new();
    for entry in entries.flatten() {
        let path = entry.path();
        let name = entry.file_name().to_string_lossy().into_owned();
        let Ok(ft) = entry.file_type() else { continue };
        if ft.is_dir() {
            if name == ".git" || skip.contains(&path) {
                continue;
            }
            dirs.push(Node { id: format!("d:{}", path.display()), label: name, children: folder_nodes(&path, skip) });
        } else {
            files.push(Node { id: file_id(&path), label: name, children: Vec::new() });
        }
    }
    dirs.sort_by_key(|d| d.label.to_lowercase());
    files.sort_by_key(|f| f.label.to_lowercase());
    dirs.extend(files);
    dirs
}

fn sln_nodes(nodes: &[SlnNode], solution: &Solution, project_dirs: &HashSet<PathBuf>, parent: &str) -> Vec<Node> {
    nodes
        .iter()
        .map(|node| match node {
            SlnNode::Folder { name, children } => {
                let path = format!("{parent}/{name}");
                Node { id: format!("sf:{path}"), label: name.clone(), children: sln_nodes(children, solution, project_dirs, &path) }
            }
            SlnNode::Project(ix) => {
                let project = &solution.projects[*ix];
                Node {
                    id: format!("p:{ix}"),
                    label: project.name.clone(),
                    children: dir_nodes(&project.dir, &project.dir, project_dirs),
                }
            }
            SlnNode::File(path) => Node {
                id: file_id(path),
                label: paths::file_name(path),
                children: Vec::new(),
            },
        })
        .collect()
}

/// Files of a project directory, skipping build output and nested projects.
fn dir_nodes(dir: &Path, project_dir: &Path, project_dirs: &HashSet<PathBuf>) -> Vec<Node> {
    let Ok(entries) = fs::read_dir(dir) else { return Vec::new() };
    let mut dirs = Vec::new();
    let mut files = Vec::new();
    for entry in entries.flatten() {
        let path = entry.path();
        let name = entry.file_name().to_string_lossy().into_owned();
        let Ok(ft) = entry.file_type() else { continue };
        if ft.is_dir() {
            if HIDDEN_DIRS.iter().any(|h| h.eq_ignore_ascii_case(&name)) || (path != project_dir && project_dirs.contains(&path)) {
                continue;
            }
            dirs.push(Node { id: format!("d:{}", path.display()), label: name, children: dir_nodes(&path, project_dir, project_dirs) });
        } else {
            let lower = name.to_ascii_lowercase();
            // The project file itself is the project node; .user files are VS state.
            if (dir == project_dir && lower.ends_with("proj")) || lower.ends_with(".user") {
                continue;
            }
            files.push(Node { id: file_id(&path), label: name, children: Vec::new() });
        }
    }
    let rank = |label: &str| match label.to_ascii_lowercase().as_str() {
        "properties" => 0,
        "wwwroot" => 1,
        _ => 2,
    };
    dirs.sort_by(|a, b| (rank(&a.label), a.label.to_lowercase()).cmp(&(rank(&b.label), b.label.to_lowercase())));
    files.sort_by_key(|f| f.label.to_lowercase());
    dirs.extend(nest_files(files));
    dirs
}

/// Nest dependent files like Visual Studio: `appsettings.Development.json`
/// under `appsettings.json`, `Page.razor.cs` under `Page.razor`.
fn nest_files(files: Vec<Node>) -> Vec<Node> {
    let names: HashSet<String> = files.iter().map(|f| f.label.to_lowercase()).collect();
    let parent_of = |label: &str| -> Option<String> {
        let lower = label.to_lowercase();
        // Page.razor.cs -> Page.razor, View.cshtml.cs -> View.cshtml
        if let Some((stem, _)) = lower.rsplit_once('.') {
            if (stem.ends_with(".razor") || stem.ends_with(".cshtml") || stem.ends_with(".resx")) && names.contains(stem) {
                return Some(stem.to_string());
            }
            if lower.ends_with(".designer.cs") {
                let base = lower.trim_end_matches(".designer.cs");
                for ext in [".resx", ".settings", ".cs"] {
                    let candidate = format!("{base}{ext}");
                    if names.contains(&candidate) {
                        return Some(candidate);
                    }
                }
            }
        }
        // appsettings.Development.json -> appsettings.json
        let parts: Vec<&str> = lower.split('.').collect();
        if parts.len() >= 3 {
            let candidate = format!("{}.{}", parts[0], parts[parts.len() - 1]);
            if candidate != lower && names.contains(&candidate) {
                return Some(candidate);
            }
        }
        None
    };
    let mut top: Vec<Node> = Vec::new();
    let mut nested: Vec<(String, Node)> = Vec::new();
    for file in files {
        match parent_of(&file.label) {
            Some(parent) => nested.push((parent, file)),
            None => top.push(file),
        }
    }
    for (parent, child) in nested {
        match top.iter_mut().find(|f| f.label.to_lowercase() == parent) {
            Some(p) => p.children.push(child),
            None => top.push(child),
        }
    }
    top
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
pub fn paste_name(name: &str, taken: impl Fn(&str) -> bool) -> String {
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

/// Convert to tree items, keeping the given ids expanded.
pub fn to_tree_items(node: &Node, expanded: &HashSet<String>) -> TreeItem {
    let is_expanded = expanded.contains(&node.id);
    TreeItem::new(node.id.clone(), node.label.clone())
        .children(node.children.iter().map(|c| to_tree_items(c, expanded)))
        .expanded(is_expanded)
}

/// Ids of the currently expanded items, so a rescan can restore them.
pub fn expanded_ids(items: &[TreeItem], out: &mut HashSet<String>) {
    for item in items {
        if item.is_expanded() {
            out.insert(item.id.to_string());
        }
        expanded_ids(&item.children, out);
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

    #[test]
    fn nests_dependent_files() {
        let out = nest_files(vec![file("appsettings.Development.json"), file("appsettings.json"), file("Index.razor"), file("Index.razor.cs"), file("Program.cs")]);
        let labels: Vec<_> = out.iter().map(|n| n.label.as_str()).collect();
        assert_eq!(labels, vec!["appsettings.json", "Index.razor", "Program.cs"]);
        assert_eq!(out[0].children[0].label, "appsettings.Development.json");
        assert_eq!(out[1].children[0].label, "Index.razor.cs");
    }
}
