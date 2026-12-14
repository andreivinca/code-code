//! A Go module's main packages: the folders whose `.go` files (tests aside) are
//! `package main`. They are what F5 can start. Nested modules, `vendor`,
//! `testdata` and folders starting with `.` or `_` are not part of the module, as
//! `go build ./...` sees it.

use std::collections::HashMap;
use std::io::{BufRead as _, BufReader};
use std::path::{Path, PathBuf};
use std::time::SystemTime;

use code_code_core::paths;

/// What [`MainPackage::rel`] is for the package in the module's own folder.
const MODULE_ROOT: &str = ".";

/// A main package of the module.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MainPackage {
    pub dir: PathBuf,
    /// Its folder relative to the module's, with `/` (`cmd/api`); `.` for the module's own.
    pub rel: String,
}

impl MainPackage {
    /// Whether it is the package in the module's own folder.
    pub fn is_module_root(&self) -> bool {
        self.rel == MODULE_ROOT
    }

    /// What `go build` takes: `./cmd/api`, or `.`.
    pub fn pattern(&self) -> String {
        if self.is_module_root() {
            ".".to_string()
        } else {
            format!("./{}", self.rel)
        }
    }

    /// The program's name, as `go build` names it: its folder's.
    pub fn program_name(&self) -> String {
        self.dir.file_name().map_or_else(|| "main".to_string(), |name| name.to_string_lossy().into_owned())
    }
}

/// The `go build` pattern of every package in the folder `rel` of the module and below it.
pub fn packages_under(rel: &str) -> String {
    if rel.is_empty() || rel == MODULE_ROOT {
        "./...".to_string()
    } else {
        format!("./{rel}/...")
    }
}

/// `dir` relative to the module's folder `root`, with `/`; `None` when it is not in it.
pub fn slash_rel(dir: &Path, root: &Path) -> Option<String> {
    paths::relative_to(dir, root).map(|rel| rel.to_string_lossy().replace('\\', "/"))
}

/// A `.go` file as it was when last read.
struct SeenFile {
    /// When it last changed.
    modified: SystemTime,
    /// Whether it is `package main`.
    is_main: bool,
}

/// The main packages of the module in `root`, found again only from the files
/// that changed since the last look.
#[derive(Default)]
pub struct MainPackages {
    /// Each `.go` file seen, when it last changed, and whether it is `package main`.
    files: HashMap<PathBuf, SeenFile>,
    pub list: Vec<MainPackage>,
    /// Each package's index in `list`, by its folder's [`paths::key`]: the explorer
    /// asks about every folder it shows.
    by_dir: HashMap<PathBuf, usize>,
}

impl MainPackages {
    /// The files seen, for a refresh elsewhere, which reads again only those that
    /// changed; the list of packages stays here meanwhile.
    pub fn take_files(&mut self) -> MainPackages {
        MainPackages { files: std::mem::take(&mut self.files), list: self.list.clone(), by_dir: self.by_dir.clone() }
    }

    /// Look at the module's files again; a file read before is read again only when it changed.
    pub fn refresh(&mut self, root: &Path) {
        let mut seen = HashMap::new();
        let mut list = Vec::new();
        self.visit(root, root, &mut seen, &mut list);
        list.sort_by(|a: &MainPackage, b| (!a.is_module_root(), &a.rel).cmp(&(!b.is_module_root(), &b.rel)));
        self.files = seen;
        self.by_dir = list.iter().enumerate().map(|(ix, package)| (paths::key(&package.dir), ix)).collect();
        self.list = list;
    }

    /// The main package whose folder is `dir`.
    pub fn package_in(&self, dir: &Path) -> Option<&MainPackage> {
        self.by_dir.get(&paths::key(dir)).map(|&ix| &self.list[ix])
    }

    fn visit(&self, root: &Path, dir: &Path, seen: &mut HashMap<PathBuf, SeenFile>, list: &mut Vec<MainPackage>) {
        let Ok(entries) = std::fs::read_dir(dir) else {
            return;
        };
        let mut is_main = false;
        let mut folders = Vec::new();
        for entry in entries.flatten() {
            let path = entry.path();
            let name = entry.file_name().to_string_lossy().into_owned();
            let Ok(kind) = entry.file_type() else {
                continue;
            };
            if kind.is_dir() {
                if !skipped_folder(&name) && !path.join("go.mod").is_file() {
                    folders.push(path);
                }
                continue;
            }
            if !name.ends_with(".go") || name.ends_with("_test.go") {
                continue;
            }
            let modified = entry.metadata().and_then(|m| m.modified()).unwrap_or(SystemTime::UNIX_EPOCH);
            let main = match self.files.get(&path) {
                Some(file) if file.modified == modified => file.is_main,
                _ => package_name(&path).as_deref() == Some("main"),
            };
            seen.insert(path, SeenFile { modified, is_main: main });
            is_main |= main;
        }
        if is_main {
            let rel = slash_rel(dir, root).filter(|rel| !rel.is_empty() && rel != MODULE_ROOT);
            list.push(MainPackage { dir: dir.to_path_buf(), rel: rel.unwrap_or_else(|| MODULE_ROOT.to_string()) });
        }
        for folder in folders {
            self.visit(root, &folder, seen, list);
        }
    }
}

/// Folders `go build ./...` leaves out.
fn skipped_folder(name: &str) -> bool {
    name.starts_with('.') || name.starts_with('_') || name == "vendor" || name == "testdata" || name == "node_modules"
}

/// The package a `.go` file declares: the word after `package` on the first line
/// that is not blank or a comment.
fn package_name(path: &Path) -> Option<String> {
    let file = std::fs::File::open(path).ok()?;
    let mut in_comment = false;
    for line in BufReader::new(file).lines() {
        let line = line.ok()?;
        let mut rest = line.trim();
        if in_comment {
            let (_, after) = rest.split_once("*/")?;
            in_comment = false;
            rest = after.trim();
        }
        while let Some(after) = rest.strip_prefix("/*") {
            match after.split_once("*/") {
                Some((_, after)) => rest = after.trim(),
                None => {
                    in_comment = true;
                    rest = "";
                }
            }
        }
        if rest.is_empty() || rest.starts_with("//") {
            continue;
        }
        let name = rest.strip_prefix("package")?.split_whitespace().next()?;
        return Some(name.trim_end_matches(';').to_string());
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    fn write(path: &Path, text: &str) {
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, text).unwrap();
    }

    #[test]
    fn finds_the_main_packages_of_the_module() {
        let root = std::env::temp_dir().join(format!("code-code-go-packages-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        write(&root.join("go.mod"), "module example.com/app\n");
        write(&root.join("main.go"), "// Command app.\npackage main\n");
        write(&root.join("cmd/api/main.go"), "/* The API\n server */\npackage main\n");
        write(&root.join("cmd/api/main_test.go"), "package main_test\n");
        write(&root.join("internal/store/store.go"), "package store\n");
        write(&root.join("testdata/tool/main.go"), "package main\n");
        write(&root.join("tools/go.mod"), "module example.com/tools\n");
        write(&root.join("tools/gen/main.go"), "package main\n");
        let mut packages = MainPackages::default();
        packages.refresh(&root);
        let rels: Vec<_> = packages.list.iter().map(|p| p.rel.as_str()).collect();
        assert_eq!(rels, [".", "cmd/api"]);
        assert_eq!(packages.list[1].pattern(), "./cmd/api");
        assert_eq!(packages.list[1].program_name(), "api");
        assert_eq!(packages.package_in(&root.join("cmd/./api")).map(|p| p.rel.as_str()), Some("cmd/api"));
        assert!(packages.package_in(&root.join("internal/store")).is_none());

        write(&root.join("cmd/api/main.go"), "package api\n");
        let file = root.join("cmd/api/main.go");
        let later = SystemTime::now() + std::time::Duration::from_secs(5);
        std::fs::File::options().write(true).open(&file).unwrap().set_modified(later).unwrap();
        packages.refresh(&root);
        let rels: Vec<_> = packages.list.iter().map(|p| p.rel.as_str()).collect();
        assert_eq!(rels, ["."]);
        let _ = std::fs::remove_dir_all(&root);
    }
}
