//! Folder projects share the Explorer listing. Matching a name never opens a
//! model, checks the toolchain or reads the manifest.
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::explorer::{Node, NodeKind, kind_of};

#[derive(Clone, Copy)]
pub enum Marker {
    /// The containing folder is opened, e.g. for package.json.
    Name(&'static str),
    /// The file itself is opened, e.g. for a solution.
    Extension(&'static str),
}

#[derive(Default)]
pub(crate) struct Markers {
    names: HashMap<&'static str, &'static str>,
    extensions: HashMap<&'static str, &'static str>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct DiscoveredProject {
    pub kind: String,
    /// Relative to the containing Explorer row.
    pub manifest: String,
    pub open_file: bool,
}

pub(crate) type Catalog = HashMap<String, Vec<DiscoveredProject>>;

impl Markers {
    pub fn register(&mut self, kind: &'static str, markers: &[Marker]) {
        for marker in markers {
            match marker {
                Marker::Name(name) => self.names.entry(name).or_insert(kind),
                Marker::Extension(ext) => self.extensions.entry(ext).or_insert(kind),
            };
        }
    }

    fn lookup(&self, name: &str) -> Option<(&'static str, bool)> {
        if let Some(kind) = self.names.get(name) {
            return Some((kind, false));
        }
        let ext = Path::new(name).extension()?.to_str()?;
        let kind = if ext.bytes().any(|b| b.is_ascii_uppercase()) {
            self.extensions.get(ext.to_ascii_lowercase().as_str())
        } else {
            self.extensions.get(ext)
        }?;
        Some((kind, true))
    }

    pub fn collect(&self, dir: &Node, catalog: &mut Catalog, ignored: &HashSet<PathBuf>) {
        if kind_of(&dir.id) != NodeKind::Folder {
            return;
        }
        self.update(dir, catalog, ignored);
        for child in &dir.children {
            if kind_of(&child.id) == NodeKind::Folder && !excluded(&child.label) {
                self.collect(child, catalog, ignored);
            }
        }
    }

    pub fn update(&self, dir: &Node, catalog: &mut Catalog, ignored: &HashSet<PathBuf>) {
        let mut found = Vec::new();
        for file in &dir.children {
            if kind_of(&file.id) != NodeKind::File {
                continue;
            }
            if let Some((kind, open_file)) = self.lookup(&file.label) {
                if !ignored.is_empty() && crate::explorer::path_of(&file.id).is_some_and(|path| ignored.contains(&path)) {
                    continue;
                }
                // go.mod and go.work in one folder open the same project.
                if !open_file && found.iter().any(|p: &DiscoveredProject| !p.open_file && p.kind == kind) {
                    continue;
                }
                found.push(DiscoveredProject { kind: kind.into(), manifest: file.label.clone(), open_file });
            }
        }
        if found.is_empty() {
            catalog.remove(&dir.id);
        } else {
            // The language plugin supplies the primary icon when Make coexists.
            found.sort_by_key(|project| project.kind == super::make::KIND);
            catalog.insert(dir.id.clone(), found);
        }
    }
}

pub(crate) fn excluded(name: &str) -> bool {
    matches!(name, "node_modules" | "target" | "obj" | ".vs" | "vendor")
}
