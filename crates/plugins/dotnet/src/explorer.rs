//! The Solution Explorer's tree: a solution's folders, projects and their
//! files, without build output, and with dependent files nested under the file
//! they belong to, as Visual Studio shows them.

use std::collections::HashSet;
use std::path::{Path, PathBuf};

use code_code_core::explorer::{self, FolderEntry, Node, directory_entries};
use code_code_core::paths;

use crate::solution::{SlnNode, Solution};

/// Directories never shown (Visual Studio hides them as well).
const HIDDEN_DIRS: &[&str] = &["bin", "obj", "node_modules", ".vs", ".git", ".idea", ".angular", "TestResults"];

/// The project an explorer row stands for: its index in the solution.
pub fn project_of(id: &str) -> Option<usize> {
    explorer::project_key(id).and_then(|key| key.parse().ok())
}

/// The solution's tree: its folders and projects, and each project's files.
pub fn scan(solution: &Solution) -> Node {
    let project_dirs: HashSet<PathBuf> = solution.projects.iter().map(|p| p.dir.clone()).collect();
    let children = sln_nodes(&solution.root, solution, &project_dirs, "");
    let count = solution.projects.len();
    Node {
        id: explorer::ROOT_ID.into(),
        label: format!("Solution '{}' ({count} of {count} projects)", solution.name),
        children,
    }
}

fn sln_nodes(nodes: &[SlnNode], solution: &Solution, project_dirs: &HashSet<PathBuf>, parent: &str) -> Vec<Node> {
    nodes
        .iter()
        .map(|node| match node {
            SlnNode::Folder { name, children } => {
                let path = format!("{parent}/{name}");
                Node { id: explorer::group_id(&path), label: name.clone(), children: sln_nodes(children, solution, project_dirs, &path) }
            }
            SlnNode::Project(ix) => {
                let project = &solution.projects[*ix];
                Node {
                    id: explorer::project_id(&ix.to_string()),
                    label: project.name.clone(),
                    children: dir_nodes(&project.dir, &project.dir, project_dirs),
                }
            }
            SlnNode::File(path) => Node {
                id: explorer::file_id(path),
                label: paths::file_name(path),
                children: Vec::new(),
            },
        })
        .collect()
}

/// Files of a project directory, skipping build output and nested projects.
fn dir_nodes(dir: &Path, project_dir: &Path, project_dirs: &HashSet<PathBuf>) -> Vec<Node> {
    let mut dirs = Vec::new();
    let mut files = Vec::new();
    for FolderEntry { path, name, is_dir } in directory_entries(dir) {
        if is_dir {
            if HIDDEN_DIRS.iter().any(|h| h.eq_ignore_ascii_case(&name)) || (path != project_dir && project_dirs.contains(&path)) {
                continue;
            }
            dirs.push(Node { id: explorer::dir_id(&path), label: name, children: dir_nodes(&path, project_dir, project_dirs) });
        } else {
            let lower = name.to_ascii_lowercase();
            // The project file itself is the project node; .user files are VS state.
            if (dir == project_dir && lower.ends_with("proj")) || lower.ends_with(".user") {
                continue;
            }
            files.push(Node { id: explorer::file_id(&path), label: name, children: Vec::new() });
        }
    }
    let rank = |label: &str| match label.to_ascii_lowercase().as_str() {
        "properties" => 0,
        "wwwroot" => 1,
        _ => 2,
    };
    dirs.sort_by_key(|dir| (rank(&dir.label), dir.label.to_lowercase()));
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

#[cfg(test)]
mod tests {
    use super::*;

    fn file(label: &str) -> Node {
        Node { id: format!("f:{label}"), label: label.into(), children: Vec::new() }
    }

    #[test]
    fn project_filters_and_grouping_apply_on_top_of_the_shared_scan() {
        let dir = tempfile::tempdir().unwrap();
        for name in ["App.csproj", "App.csproj.user", ".code-code-123456abcdef.partial", "Page.razor", "Page.razor.cs"] {
            std::fs::write(dir.path().join(name), "").unwrap();
        }
        for name in ["bin", "Obj", "Nested", "Area", "Properties"] {
            std::fs::create_dir(dir.path().join(name)).unwrap();
        }
        let children = dir_nodes(dir.path(), dir.path(), &HashSet::from([dir.path().join("Nested")]));
        assert_eq!(children.iter().map(|n| n.label.as_str()).collect::<Vec<_>>(), ["Properties", "Area", "Page.razor"]);
        assert_eq!(children[2].children[0].label, "Page.razor.cs");
    }

    #[test]
    fn nests_dependent_files() {
        let out = nest_files(vec![file("appsettings.Development.json"), file("appsettings.json"), file("Index.razor"), file("Index.razor.cs"), file("Program.cs")]);
        let labels: Vec<_> = out.iter().map(|n| n.label.as_str()).collect();
        assert_eq!(labels, vec!["appsettings.json", "Index.razor", "Program.cs"]);
        assert_eq!(out[0].children[0].label, "appsettings.Development.json");
        assert_eq!(out[1].children[0].label, "Index.razor.cs");
    }

    #[test]
    fn project_rows_name_their_project() {
        assert_eq!(project_of(&explorer::project_id("3")), Some(3));
        assert_eq!(project_of(explorer::ROOT_ID), None);
    }
}
