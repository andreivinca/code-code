//! The classic `.sln` solution format (line based).

use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};

use anyhow::{Context as _, Result};

use super::parse::resolve;
use super::project::read_project;
use super::types::{SlnNode, Solution, SolutionFile, solution_shell};

const SOLUTION_FOLDER_TYPE: &str = "2150E333-8FDC-42A3-9474-1A3956D46DE8";

/// What a `Project(...)` line of the file declares, by its GUID.
struct Entry {
    guid: String,
    kind: EntryKind,
}

/// What an [`Entry`] is.
enum EntryKind {
    /// A solution folder, with the solution items listed in it.
    Folder { name: String, files: Vec<PathBuf> },
    /// A project, by its index in the solution.
    Project(usize),
}

/// The part of the file the current line belongs to.
#[derive(Clone, Copy)]
enum Section {
    Other,
    SolutionItems,
    NestedProjects,
    Configurations,
}

/// What the lines of the file say, before its folders are nested.
struct SlnFile {
    entries: Vec<Entry>,
    nested: HashMap<String, String>, // child -> parent
    configurations: Vec<String>,
}

pub(super) fn parse_sln(path: &Path) -> Result<Solution> {
    let text = fs::read_to_string(path).with_context(|| format!("Reading {}", path.display()))?;
    let mut solution = solution_shell(path, SolutionFile::Sln);
    let file = read_lines(&text, &mut solution);
    solution.root = build_tree(&file);
    solution.configurations = file.configurations;
    Ok(solution)
}

/// Read the lines of the file: its folders and projects (the projects are added to
/// `solution`), what is nested in what, and the configurations.
fn read_lines(text: &str, solution: &mut Solution) -> SlnFile {
    let mut file = SlnFile { entries: Vec::new(), nested: HashMap::new(), configurations: Vec::new() };
    let mut section = Section::Other;
    for raw in text.lines() {
        let line = raw.trim();
        if let Some(rest) = line.strip_prefix("Project(\"{") {
            read_entry(line, rest, solution, &mut file.entries);
            continue;
        }
        if let Some(opened) = section_change(line) {
            section = opened;
            continue;
        }
        let Some((left, right)) = line.split_once(" = ") else {
            continue;
        };
        match section {
            Section::SolutionItems => {
                if let Some(Entry { kind: EntryKind::Folder { files, .. }, .. }) = file.entries.last_mut() {
                    files.push(resolve(&solution.dir, left.trim()));
                }
            }
            Section::NestedProjects => {
                file.nested.insert(left.trim().to_ascii_uppercase(), right.trim().to_ascii_uppercase());
            }
            Section::Configurations => {
                let config = left.split('|').next().unwrap_or_default().trim().to_string();
                if !config.is_empty() && !file.configurations.contains(&config) {
                    file.configurations.push(config);
                }
            }
            Section::Other => {}
        }
    }
    file
}

/// Read a `Project(...)` line, whose text after `Project("{` is `rest`: a solution
/// folder, or a project, which is read and added to `solution`.
fn read_entry(line: &str, rest: &str, solution: &mut Solution, entries: &mut Vec<Entry>) {
    // Project("{TYPE}") = "Name", "Path", "{GUID}"
    let type_guid = rest.split('}').next().unwrap_or_default().to_ascii_uppercase();
    let parts: Vec<&str> = line.split('"').collect();
    if parts.len() >= 8 {
        let (name, rel, guid) = (parts[3], parts[5], parts[7].to_ascii_uppercase());
        if type_guid == SOLUTION_FOLDER_TYPE {
            entries.push(Entry { guid, kind: EntryKind::Folder { name: name.to_string(), files: Vec::new() } });
        } else if rel.to_ascii_lowercase().contains("proj") {
            let ix = solution.projects.len();
            solution.projects.push(read_project(&resolve(&solution.dir, rel), Some(name.to_string())));
            entries.push(Entry { guid, kind: EntryKind::Project(ix) });
        }
    }
}

/// The section `line` opens, or the one it goes back to by closing one; `None`
/// when it does neither.
fn section_change(line: &str) -> Option<Section> {
    if line.starts_with("ProjectSection(SolutionItems)") {
        return Some(Section::SolutionItems);
    }
    if line.starts_with("GlobalSection(NestedProjects)") {
        return Some(Section::NestedProjects);
    }
    if line.starts_with("GlobalSection(SolutionConfigurationPlatforms)") {
        return Some(Section::Configurations);
    }
    if line.starts_with("EndProjectSection") || line.starts_with("EndGlobalSection") {
        return Some(Section::Other);
    }
    None
}

/// Build the folder tree from the nesting map.
fn build_tree(file: &SlnFile) -> Vec<SlnNode> {
    let mut root: Vec<SlnNode> = file
        .entries
        .iter()
        .filter(|entry| !file.nested.contains_key(&entry.guid))
        .filter_map(|entry| node_of(&entry.guid, file))
        .collect();
    root.sort_by_key(|n| !matches!(n, SlnNode::Folder { .. }));
    root
}

/// The node of the entry `guid`, with what is nested in it.
fn node_of(guid: &str, file: &SlnFile) -> Option<SlnNode> {
    let entry = file.entries.iter().find(|entry| entry.guid == guid)?;
    Some(match &entry.kind {
        EntryKind::Project(ix) => SlnNode::Project(*ix),
        EntryKind::Folder { name, files } => {
            let mut children: Vec<SlnNode> = file
                .entries
                .iter()
                .filter(|child| file.nested.get(&child.guid).map(String::as_str) == Some(guid))
                .filter_map(|child| node_of(&child.guid, file))
                .collect();
            children.sort_by_key(|n| !matches!(n, SlnNode::Folder { .. }));
            children.extend(files.iter().cloned().map(SlnNode::File));
            SlnNode::Folder { name: name.clone(), children }
        }
    })
}
