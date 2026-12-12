//! The `.slnx` solution format (XML).

use std::fs;
use std::path::Path;

use anyhow::{Context as _, Result};
use quick_xml::Reader;
use quick_xml::events::Event;

use super::parse::{attribute, resolve};
use super::project::read_project;
use super::types::{SlnNode, Solution, SolutionFile, solution_shell};

pub(super) fn parse_slnx(path: &Path) -> Result<Solution> {
    let text = fs::read_to_string(path).with_context(|| format!("Reading {}", path.display()))?;
    let mut solution = solution_shell(path, SolutionFile::Slnx);
    let mut reader = Reader::from_str(&text);
    // Stack of solution folder paths ("/A/B/") we are currently inside.
    let mut folder_stack: Vec<String> = Vec::new();
    let mut folders: Vec<(String, Vec<SlnNode>)> = Vec::new();
    let mut in_configurations = false;

    fn folder_entry<'a>(folders: &'a mut Vec<(String, Vec<SlnNode>)>, name: &str) -> &'a mut Vec<SlnNode> {
        let ix = match folders.iter().position(|(n, _)| n == name) {
            Some(ix) => ix,
            None => {
                folders.push((name.to_string(), Vec::new()));
                folders.len() - 1
            }
        };
        &mut folders[ix].1
    }

    loop {
        let event = reader.read_event()?;
        let (e, is_empty) = match &event {
            Event::Start(e) => (e.clone(), false),
            Event::Empty(e) => (e.clone(), true),
            Event::End(e) => {
                match e.name().as_ref() {
                    b"Folder" => {
                        folder_stack.pop();
                    }
                    b"Configurations" => in_configurations = false,
                    _ => {}
                }
                continue;
            }
            Event::Eof => break,
            _ => continue,
        };
        let attr = |name: &[u8]| attribute(&e, name);
        match e.name().as_ref() {
            b"Folder" => {
                let name = attr(b"Name").unwrap_or_default();
                folder_entry(&mut folders, &name);
                if !is_empty {
                    folder_stack.push(name);
                }
            }
            b"Project" => {
                if let Some(rel) = attr(b"Path") {
                    let ix = solution.projects.len();
                    solution.projects.push(read_project(&resolve(&solution.dir, &rel), attr(b"DisplayName")));
                    match folder_stack.last() {
                        Some(f) => folder_entry(&mut folders, f).push(SlnNode::Project(ix)),
                        None => solution.root.push(SlnNode::Project(ix)),
                    }
                }
            }
            b"File" => {
                if let Some(rel) = attr(b"Path") {
                    let file = SlnNode::File(resolve(&solution.dir, &rel));
                    match folder_stack.last() {
                        Some(f) => folder_entry(&mut folders, f).push(file),
                        None => solution.root.push(file),
                    }
                }
            }
            b"Configurations" => in_configurations = !is_empty,
            b"BuildType" if in_configurations => {
                if let Some(name) = attr(b"Name") {
                    solution.configurations.push(name);
                }
            }
            _ => {}
        }
    }

    // Folder names are full paths ("/Services/Workers/"); nest them.
    let mut roots = nest_folders(folders);
    roots.append(&mut solution.root);
    solution.root = roots;
    Ok(solution)
}

fn nest_folders(folders: Vec<(String, Vec<SlnNode>)>) -> Vec<SlnNode> {
    #[derive(Default)]
    struct Tmp {
        children: Vec<(String, Tmp)>,
        items: Vec<SlnNode>,
    }
    fn get<'a>(node: &'a mut Tmp, parts: &[&str]) -> &'a mut Tmp {
        let Some((first, rest)) = parts.split_first() else {
            return node;
        };
        let ix = match node.children.iter().position(|(n, _)| n == first) {
            Some(ix) => ix,
            None => {
                node.children.push((first.to_string(), Tmp::default()));
                node.children.len() - 1
            }
        };
        get(&mut node.children[ix].1, rest)
    }
    fn into_nodes(tmp: Tmp) -> Vec<SlnNode> {
        let mut out: Vec<SlnNode> = tmp
            .children
            .into_iter()
            .map(|(name, t)| SlnNode::Folder { name, children: into_nodes(t) })
            .collect();
        out.extend(tmp.items);
        out
    }
    let mut root = Tmp::default();
    for (name, items) in folders {
        let parts: Vec<&str> = name.split('/').filter(|s| !s.is_empty()).collect();
        get(&mut root, &parts).items.extend(items);
    }
    into_nodes(root)
}
