//! The classic `.sln` solution format (line based).

use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};

use anyhow::{Context as _, Result};

use super::parse::resolve;
use super::project::read_project;
use super::solution::{SlnNode, Solution, solution_shell};

const SOLUTION_FOLDER_TYPE: &str = "2150E333-8FDC-42A3-9474-1A3956D46DE8";

pub(super) fn parse_sln(path: &Path) -> Result<Solution> {
    let text = fs::read_to_string(path).with_context(|| format!("Reading {}", path.display()))?;
    let mut solution = solution_shell(path);

    enum Entry {
        Folder { name: String, files: Vec<PathBuf> },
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
    let mut entries: Vec<(String, Entry)> = Vec::new(); // (guid, entry)
    let mut nested: HashMap<String, String> = HashMap::new(); // child -> parent
    let mut configurations: Vec<String> = Vec::new();
    let mut section = Section::Other;

    for raw in text.lines() {
        let line = raw.trim();
        if let Some(rest) = line.strip_prefix("Project(\"{") {
            // Project("{TYPE}") = "Name", "Path", "{GUID}"
            let type_guid = rest.split('}').next().unwrap_or_default().to_ascii_uppercase();
            let parts: Vec<&str> = line.split('"').collect();
            if parts.len() >= 8 {
                let (name, rel, guid) = (parts[3], parts[5], parts[7].to_ascii_uppercase());
                if type_guid == SOLUTION_FOLDER_TYPE {
                    entries.push((guid, Entry::Folder { name: name.to_string(), files: Vec::new() }));
                } else if rel.to_ascii_lowercase().contains("proj") {
                    let ix = solution.projects.len();
                    solution.projects.push(read_project(&resolve(&solution.dir, rel), Some(name.to_string())));
                    entries.push((guid, Entry::Project(ix)));
                }
            }
            continue;
        }
        if line.starts_with("ProjectSection(SolutionItems)") {
            section = Section::SolutionItems;
            continue;
        }
        if line.starts_with("GlobalSection(NestedProjects)") {
            section = Section::NestedProjects;
            continue;
        }
        if line.starts_with("GlobalSection(SolutionConfigurationPlatforms)") {
            section = Section::Configurations;
            continue;
        }
        if line.starts_with("EndProjectSection") || line.starts_with("EndGlobalSection") {
            section = Section::Other;
            continue;
        }
        let Some((left, right)) = line.split_once(" = ") else { continue };
        match section {
            Section::SolutionItems => {
                if let Some((_, Entry::Folder { files, .. })) = entries.last_mut() {
                    files.push(resolve(&solution.dir, left.trim()));
                }
            }
            Section::NestedProjects => {
                nested.insert(left.trim().to_ascii_uppercase(), right.trim().to_ascii_uppercase());
            }
            Section::Configurations => {
                let config = left.split('|').next().unwrap_or_default().trim().to_string();
                if !config.is_empty() && !configurations.contains(&config) {
                    configurations.push(config);
                }
            }
            Section::Other => {}
        }
    }

    // Build the folder tree from the nesting map.
    fn build(guid: &str, entries: &[(String, Entry)], nested: &HashMap<String, String>) -> Option<SlnNode> {
        let (_, entry) = entries.iter().find(|(g, _)| g == guid)?;
        Some(match entry {
            Entry::Project(ix) => SlnNode::Project(*ix),
            Entry::Folder { name, files } => {
                let mut children: Vec<SlnNode> = entries
                    .iter()
                    .filter(|(g, _)| nested.get(g).map(String::as_str) == Some(guid))
                    .filter_map(|(g, _)| build(g, entries, nested))
                    .collect();
                children.sort_by_key(|n| !matches!(n, SlnNode::Folder { .. }));
                children.extend(files.iter().cloned().map(SlnNode::File));
                SlnNode::Folder { name: name.clone(), children }
            }
        })
    }
    let mut root: Vec<SlnNode> = entries
        .iter()
        .filter(|(g, _)| !nested.contains_key(g))
        .filter_map(|(g, _)| build(g, &entries, &nested))
        .collect();
    root.sort_by_key(|n| !matches!(n, SlnNode::Folder { .. }));
    solution.root = root;
    solution.configurations = configurations;
    Ok(solution)
}
