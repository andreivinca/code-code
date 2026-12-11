//! An open Go module: its main packages are what F5 builds and starts, `go build`
//! builds it, Delve debugs it and gopls reads its code.

use std::collections::hash_map::DefaultHasher;
use std::collections::HashSet;
use std::hash::{Hash as _, Hasher as _};
use std::path::{Path, PathBuf};

use code_code_core::explorer::{dir_id, scan_folder};
use code_code_core::language_server::LanguageServerSpec;
use code_code_core::plugin::{
    App, BuildPlan, BuildScope, DebugSetup, Diagnostic, ProjectModel, RowAction, RowCommand, RunChoice, RunMenu, RunSection, Scan, Settings,
    StartPlan,
};
use code_code_core::{explorer, git, paths};
use serde_json::{Value, json};

use crate::diagnostics::parse_diagnostic;
use crate::packages::{MainPackage, MainPackages};
use crate::{delve, toolchain};

const STARTUP: &str = "Startup";
const CONFIGURATION: &str = "Configuration";

/// Built for the debugger: no optimizations, nothing inlined.
const DEBUG: &str = "Debug";
/// Built as `go build` builds by default.
const RELEASE: &str = "Release";

/// Where `go build` discards what it builds when a single main package would be written out.
const NULL_DEVICE: &str = if cfg!(windows) {
    "NUL"
} else {
    "/dev/null"
};

pub struct GoProject {
    dir: PathBuf,
    name: String,
    /// The module's path in `go.mod`, when it has one.
    module: Option<String>,
    packages: MainPackages,
    /// The main package the user chose for F5, by its [`MainPackage::rel`]; it may since have gone.
    startup: Option<String>,
    configuration: String,
}

impl GoProject {
    /// The module (or workspace) in the folder `path`.
    pub fn open(path: &Path) -> anyhow::Result<Self> {
        anyhow::ensure!(path.is_dir(), "No such folder: {}", path.display());
        let dir = paths::canonical(path).unwrap_or_else(|| path.to_path_buf());
        let mut packages = MainPackages::default();
        packages.refresh(&dir);
        Ok(Self { name: paths::file_name(&dir), module: module_path(&dir), dir, packages, startup: None, configuration: DEBUG.into() })
    }

    /// The main package F5 starts: the chosen one while it is still there, else the module's own, else the first.
    fn startup(&self) -> Option<&MainPackage> {
        let list = &self.packages.list;
        let chosen = self.startup.as_deref().and_then(|rel| list.iter().find(|p| p.rel == rel));
        chosen.or_else(|| list.first())
    }

    /// What the run menu calls `package`.
    fn label(&self, package: &MainPackage) -> String {
        if package.rel == "." {
            self.name.clone()
        } else {
            package.rel.clone()
        }
    }

    /// The main package an explorer row stands for: its folder.
    fn package_of_row(&self, row: &str) -> Option<&MainPackage> {
        let dir = explorer::path_of(row)?;
        self.packages.list.iter().find(|p| paths::same_path(&p.dir, &dir))
    }

    /// Where F5 builds `package` to: a folder of the system's temporary files per
    /// module, so building never adds files to the project.
    fn program_path(&self, package: &MainPackage) -> PathBuf {
        let mut hasher = DefaultHasher::new();
        self.dir.hash(&mut hasher);
        let folder = std::env::temp_dir().join("code-code-go").join(format!("{}-{:016x}", self.name, hasher.finish()));
        folder.join(format!("{}{}", package.program_name(), toolchain::EXE))
    }

    /// `go build` with the configuration's flags, and `rest`.
    fn go_build(&self, go: &Path, rest: &[String]) -> BuildPlan {
        let mut args = vec!["build".to_string()];
        if self.configuration == DEBUG {
            args.extend(["-gcflags".to_string(), "all=-N -l".to_string()]);
        }
        args.extend_from_slice(rest);
        BuildPlan { command: (go.to_string_lossy().into_owned(), args), dir: self.dir.clone() }
    }

    /// The `go build` pattern of every package in the folder `rel` of the module and below it.
    fn packages_under(rel: &str) -> String {
        if rel.is_empty() || rel == "." {
            "./...".to_string()
        } else {
            format!("./{rel}/...")
        }
    }

    fn app(&self, package: &MainPackage, program: PathBuf) -> App {
        let (dir, name, debugged) = (self.dir.clone(), self.label(package), program.clone());
        let notice = toolchain::find_delve().is_none().then(|| "Installing the Go debugger (Delve), only this once...".to_string());
        App {
            name: name.clone(),
            dir: self.dir.clone(),
            run: (program.to_string_lossy().into_owned(), Vec::new()),
            browser_url: None,
            debug: DebugSetup { notice, prepare: Box::new(move || delve::launch(&debugged, &dir, &name)) },
        }
    }
}

impl ProjectModel for GoProject {
    fn path(&self) -> &Path {
        &self.dir
    }

    fn dir(&self) -> &Path {
        &self.dir
    }

    fn name(&self) -> &str {
        &self.name
    }

    fn noun(&self) -> &'static str {
        "Module"
    }

    fn explorer_title(&self) -> &'static str {
        "Explorer"
    }

    /// Everything but `.git` and what git ignores.
    fn scanner(&self) -> Box<dyn FnOnce() -> Scan + Send> {
        let dir = self.dir.clone();
        Box::new(move || {
            let ignored = git::ignored_dirs(&dir);
            let skip: HashSet<PathBuf> = ignored.iter().cloned().collect();
            Scan { root: scan_folder(&dir, &skip), ignored }
        })
    }

    /// Packages may have become, or stopped being, main packages.
    fn files_changed(&mut self) {
        self.packages.refresh(&self.dir);
        self.module = module_path(&self.dir);
    }

    fn restore(&mut self, saved: &Settings) {
        self.startup = saved.get("startup").and_then(Value::as_str).map(str::to_string);
        if let Some(configuration) = saved.get("configuration").and_then(Value::as_str).filter(|c| [DEBUG, RELEASE].contains(c)) {
            self.configuration = configuration.to_string();
        }
    }

    fn save(&self, settings: &mut Settings) {
        match &self.startup {
            Some(startup) => settings.insert("startup".into(), Value::String(startup.clone())),
            None => settings.remove("startup"),
        };
        settings.insert("configuration".into(), Value::String(self.configuration.clone()));
    }

    fn run_menu(&self) -> Option<RunMenu> {
        let selected = self.startup();
        let packages = self
            .packages
            .list
            .iter()
            .map(|package| RunChoice { id: package.rel.clone(), label: self.label(package), checked: Some(package) == selected })
            .collect();
        let configurations = [DEBUG, RELEASE].map(|c| RunChoice { id: c.into(), label: c.into(), checked: self.configuration == c }).to_vec();
        Some(RunMenu {
            label: selected.map_or_else(|| "No main package".to_string(), |package| self.label(package)),
            detail: self.configuration.clone(),
            sections: vec![
                RunSection { title: STARTUP.into(), groups: vec![packages] },
                RunSection { title: CONFIGURATION.into(), groups: vec![configurations] },
            ],
        })
    }

    fn select(&mut self, choices: &[(String, String)]) -> anyhow::Result<()> {
        let (mut startup, mut configuration) = (None, None);
        for (section, choice) in choices {
            if section.eq_ignore_ascii_case(STARTUP) {
                let package = self
                    .packages
                    .list
                    .iter()
                    .find(|p| p.rel == *choice || self.label(p).eq_ignore_ascii_case(choice))
                    .ok_or_else(|| anyhow::anyhow!("{} has no main package '{choice}'", self.name))?;
                startup = Some(package.rel.clone());
            } else if section.eq_ignore_ascii_case(CONFIGURATION) {
                let found = [DEBUG, RELEASE].into_iter().find(|c| c.eq_ignore_ascii_case(choice));
                configuration = Some(found.ok_or_else(|| anyhow::anyhow!("Unknown configuration '{choice}' (have: {DEBUG}, {RELEASE})"))?);
            } else {
                anyhow::bail!("Unknown run option '{section}' (have: {STARTUP}, {CONFIGURATION})");
            }
        }
        if let Some(startup) = startup {
            self.startup = Some(startup);
        }
        if let Some(configuration) = configuration {
            self.configuration = configuration.to_string();
        }
        Ok(())
    }

    /// Build the main package into the system's temporary files, then run what was built.
    fn start_plan(&self) -> anyhow::Result<StartPlan> {
        let package = self.startup().ok_or_else(|| anyhow::anyhow!("{} has no main package to start", self.name))?;
        let go = toolchain::require_go()?;
        let program = self.program_path(package);
        let build = self.go_build(&go, &["-o".into(), program.to_string_lossy().into_owned(), package.pattern()]);
        Ok(StartPlan { build: Some(build), apps: vec![self.app(package, program)] })
    }

    /// `go build` of the whole module, the startup package or a folder's packages; a
    /// rebuild builds everything again (`-a`).
    fn build_plan(&self, scope: &BuildScope, rebuild: bool) -> anyhow::Result<BuildPlan> {
        let go = toolchain::require_go()?;
        let mut rest: Vec<String> = Vec::new();
        if rebuild {
            rest.push("-a".into());
        }
        match (scope, self.startup()) {
            (BuildScope::Startup, Some(package)) => {
                rest.extend(["-o".into(), NULL_DEVICE.into(), package.pattern()]);
            }
            (BuildScope::Row(row), _) => {
                let dir = explorer::path_of(row).ok_or_else(|| anyhow::anyhow!("{row} is no folder of {}", self.name))?;
                let rel = paths::relative_to(&dir, &self.dir).map(|rel| rel.to_string_lossy().replace('\\', "/")).unwrap_or_default();
                rest.push(Self::packages_under(&rel));
            }
            (BuildScope::All | BuildScope::Startup, _) => {
                rest.push("./...".into());
            }
        }
        Ok(self.go_build(&go, &rest))
    }

    fn parse_diagnostic(&self, line: &str) -> Option<Diagnostic> {
        parse_diagnostic(line, &self.dir)
    }

    /// The folder of the startup package.
    fn emphasized_rows(&self) -> Vec<String> {
        self.startup().map(|package| dir_id(&package.dir)).into_iter().collect()
    }

    /// The module's folder builds it all; a main package's folder can become what F5 starts.
    fn row_actions(&self, row: &str) -> Vec<RowAction> {
        let action = |label: &str, command: RowCommand| RowAction { label: label.into(), command };
        let mut actions = Vec::new();
        if let Some(package) = self.package_of_row(row) {
            actions.push(action("Set as Startup Package", RowCommand::Select { section: STARTUP.into(), choice: package.rel.clone() }));
        }
        if row == dir_id(&self.dir) {
            actions.push(action("Build Module", RowCommand::Build(BuildScope::All)));
        } else if explorer::kind_of(row) == explorer::NodeKind::Folder {
            actions.push(action("Build", RowCommand::Build(BuildScope::Row(row.to_string()))));
        }
        actions
    }

    fn language_server(&self) -> Option<LanguageServerSpec> {
        Some(LanguageServerSpec {
            name: "Go",
            language_id: toolchain::language_id,
            find: toolchain::find_gopls,
            install: toolchain::ensure_gopls,
            args: &[],
            root: self.dir.clone(),
            open: Vec::new(),
            loaded: None,
        })
    }

    fn agent_status(&self) -> Value {
        let packages: Vec<Value> = self.packages.list.iter().map(|p| json!({ "package": p.rel, "dir": p.dir, "label": self.label(p) })).collect();
        json!({
            "module": self.module,
            "main_packages": packages,
            "startup": self.startup().map(|p| p.rel.clone()),
            "configuration": self.configuration,
            "go": toolchain::find_go(),
        })
    }
}

/// The module path `go.mod` in `dir` declares.
fn module_path(dir: &Path) -> Option<String> {
    let text = std::fs::read_to_string(dir.join("go.mod")).ok()?;
    text.lines().find_map(|line| line.trim().strip_prefix("module ")).map(|path| path.trim().trim_matches('"').to_string())
}
