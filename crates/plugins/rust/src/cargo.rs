//! A Cargo workspace as `cargo metadata` describes it: its packages and the
//! programs they build (binaries and examples), and where Cargo puts what it builds.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::time::SystemTime;

use anyhow::Context as _;
use code_code_core::{paths, process};
use serde::Deserialize;

use crate::toolchain;

/// The workspace the project's folder belongs to.
#[derive(Debug, PartialEq)]
pub struct Workspace {
    /// The folder of the workspace's `Cargo.toml`; Cargo prints paths relative to it.
    pub root: PathBuf,
    /// Where Cargo builds to (`target`).
    pub target_dir: PathBuf,
    pub packages: Vec<Package>,
    /// Each package's index, by its folder's [`paths::key`]: the explorer asks about
    /// every folder it shows.
    packages_by_dir: HashMap<PathBuf, usize>,
    /// Each program, as its package's index and its own, by its `main` file's [`paths::key`].
    programs_by_source: HashMap<PathBuf, (usize, usize)>,
}

/// A package of the workspace.
#[derive(Debug, PartialEq)]
pub struct Package {
    pub name: String,
    /// Its `Cargo.toml`.
    pub manifest: PathBuf,
    pub programs: Vec<Program>,
}

impl Package {
    /// The folder of its `Cargo.toml`.
    pub fn dir(&self) -> &Path {
        self.manifest.parent().unwrap_or(&self.manifest)
    }
}

/// A program a package builds.
#[derive(Clone, Debug, PartialEq)]
pub struct Program {
    pub name: String,
    pub kind: ProgramKind,
    /// Its `main` file.
    pub source: PathBuf,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ProgramKind {
    Binary,
    Example,
}

impl ProgramKind {
    /// The `cargo build` option that picks a program of this kind.
    pub fn option(self) -> &'static str {
        match self {
            ProgramKind::Binary => "--bin",
            ProgramKind::Example => "--example",
        }
    }

    /// What agents see it called.
    pub fn name(self) -> &'static str {
        match self {
            ProgramKind::Binary => "binary",
            ProgramKind::Example => "example",
        }
    }
}

/// A file or folder Cargo reads, and when it last changed (`None` while it is not there).
#[derive(Debug, PartialEq)]
struct FileStamp {
    path: PathBuf,
    modified: Option<SystemTime>,
}

/// What [`Workspace::fingerprint`] finds: it changes when the workspace has to be read again.
#[derive(Debug, PartialEq)]
pub struct Fingerprint(Vec<FileStamp>);

impl Workspace {
    /// The workspace of the folder `dir`, as `cargo metadata` describes it.
    pub fn read(dir: &Path) -> anyhow::Result<Self> {
        let cargo = toolchain::require_cargo()?;
        let mut command = process::command(&cargo);
        command.args(["metadata", "--no-deps", "--format-version", "1"]).current_dir(dir);
        let json = process::output_of(command).context("Could not read the Cargo workspace")?;
        Self::parse(&json)
    }

    fn parse(json: &str) -> anyhow::Result<Self> {
        let metadata: Metadata = serde_json::from_str(json).context("cargo metadata printed something else than its JSON")?;
        let packages = metadata
            .packages
            .into_iter()
            .map(|package| {
                let programs = package
                    .targets
                    .into_iter()
                    .filter_map(|target| {
                        let kind = if target.kind.iter().any(|kind| kind == "bin") {
                            ProgramKind::Binary
                        } else if target.kind.iter().any(|kind| kind == "example") {
                            ProgramKind::Example
                        } else {
                            return None;
                        };
                        Some(Program { name: target.name, kind, source: target.src_path })
                    })
                    .collect();
                Package { name: package.name, manifest: package.manifest_path, programs }
            })
            .collect();
        Ok(Self::new(metadata.workspace_root, metadata.target_directory, packages))
    }

    fn new(root: PathBuf, target_dir: PathBuf, packages: Vec<Package>) -> Self {
        let mut packages_by_dir = HashMap::new();
        let mut programs_by_source = HashMap::new();
        for (package_ix, package) in packages.iter().enumerate() {
            packages_by_dir.entry(paths::key(package.dir())).or_insert(package_ix);
            for (program_ix, program) in package.programs.iter().enumerate() {
                programs_by_source.entry(paths::key(&program.source)).or_insert((package_ix, program_ix));
            }
        }
        Self { root, target_dir, packages, packages_by_dir, programs_by_source }
    }

    /// The package whose folder is `dir`.
    pub fn package_in(&self, dir: &Path) -> Option<&Package> {
        self.packages_by_dir.get(&paths::key(dir)).map(|&ix| &self.packages[ix])
    }

    /// The program whose `main` file is `file`, with its package.
    pub fn program_at(&self, file: &Path) -> Option<(&Package, &Program)> {
        let &(package, program) = self.programs_by_source.get(&paths::key(file))?;
        let package = &self.packages[package];
        Some((package, &package.programs[program]))
    }

    /// The files whose changes can change what `cargo metadata` says: the manifests,
    /// and the folders and files Cargo finds programs in by their place.
    pub fn fingerprint(&self) -> Fingerprint {
        let mut files = vec![self.root.join("Cargo.toml")];
        for package in &self.packages {
            let dir = package.dir();
            files.extend([package.manifest.clone(), dir.join("src").join("main.rs"), dir.join("src").join("bin"), dir.join("examples")]);
        }
        let stamps = files.into_iter().map(|path| {
            let modified = std::fs::metadata(&path).and_then(|m| m.modified()).ok();
            FileStamp { path, modified }
        });
        Fingerprint(stamps.collect())
    }
}

/// The parts of `cargo metadata`'s JSON the plugin reads.
#[derive(Deserialize)]
struct Metadata {
    packages: Vec<MetadataPackage>,
    workspace_root: PathBuf,
    target_directory: PathBuf,
}

#[derive(Deserialize)]
struct MetadataPackage {
    name: String,
    manifest_path: PathBuf,
    targets: Vec<MetadataTarget>,
}

#[derive(Deserialize)]
struct MetadataTarget {
    name: String,
    kind: Vec<String>,
    src_path: PathBuf,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_the_programs_of_each_package() {
        let json = r#"{
            "packages": [
                { "name": "app", "manifest_path": "/w/app/Cargo.toml", "targets": [
                    { "name": "app", "kind": ["bin"], "src_path": "/w/app/src/main.rs" },
                    { "name": "app", "kind": ["lib"], "src_path": "/w/app/src/lib.rs" },
                    { "name": "demo", "kind": ["example"], "src_path": "/w/app/examples/demo.rs" }
                ] },
                { "name": "util", "manifest_path": "/w/util/Cargo.toml", "targets": [
                    { "name": "util", "kind": ["lib"], "src_path": "/w/util/src/lib.rs" }
                ] }
            ],
            "workspace_root": "/w",
            "target_directory": "/w/target",
            "version": 1
        }"#;
        let workspace = Workspace::parse(json).unwrap();
        assert_eq!(workspace.root, PathBuf::from("/w"));
        assert_eq!(workspace.target_dir, PathBuf::from("/w/target"));
        let app = &workspace.packages[0];
        assert_eq!(app.dir(), Path::new("/w/app"));
        let programs: Vec<_> = app.programs.iter().map(|p| (p.name.as_str(), p.kind)).collect();
        assert_eq!(programs, [("app", ProgramKind::Binary), ("demo", ProgramKind::Example)]);
        assert!(workspace.packages[1].programs.is_empty());
        assert_eq!(workspace.package_in(Path::new("/w/util")).map(|p| p.name.as_str()), Some("util"));
        assert_eq!(workspace.package_in(Path::new("/w/app/./src/..")).map(|p| p.name.as_str()), Some("app"));
        assert_eq!(workspace.package_in(Path::new("/w")), None);
        let demo = workspace.program_at(Path::new("/w/app/examples/demo.rs")).map(|(package, program)| (package.name.as_str(), program.name.as_str()));
        assert_eq!(demo, Some(("app", "demo")));
        assert!(workspace.program_at(Path::new("/w/app/src/lib.rs")).is_none());
    }
}
