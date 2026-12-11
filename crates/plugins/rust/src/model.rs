//! An open Cargo package or workspace: its binaries and examples are what F5
//! builds and starts, `cargo build` builds it, CodeLLDB debugs it and
//! rust-analyzer reads its code.

use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::time::SystemTime;

use code_code_core::explorer::{dir_id, file_id, scan_folder};
use code_code_core::language_server::LanguageServerSpec;
use code_code_core::plugin::{
    App, BuildPlan, BuildScope, DebugSetup, Diagnostic, ProjectModel, RowAction, RowCommand, RunChoice, RunMenu, RunSection, Scan, Settings,
    StartPlan,
};
use code_code_core::{explorer, git, paths};
use serde_json::{Value, json};

use crate::cargo::{Package, Program, ProgramKind, Workspace};
use crate::diagnostics::parse_diagnostic;
use crate::{codelldb, toolchain};

const STARTUP: &str = "Startup";
const CONFIGURATION: &str = "Configuration";

/// Cargo's `dev` profile, with debug information.
const DEBUG: &str = "Debug";
/// Cargo's `release` profile (`--release`).
const RELEASE: &str = "Release";

/// Where Cargo builds to, which the explorer and the watcher leave out.
const TARGET: &str = "target";

/// Run menu choice ids of examples start with it; those of binaries are `package/binary`.
const EXAMPLE_CHOICE: &str = "example:";

pub struct RustProject {
    dir: PathBuf,
    name: String,
    workspace: Workspace,
    /// What [`Workspace::fingerprint`] was when the workspace was read.
    fingerprint: Vec<(PathBuf, Option<SystemTime>)>,
    /// The program the user chose for F5, by its choice id; it may since have gone.
    startup: Option<String>,
    configuration: String,
}

impl RustProject {
    /// The package or workspace in the folder `path`.
    pub fn open(path: &Path) -> anyhow::Result<Self> {
        anyhow::ensure!(path.is_dir(), "No such folder: {}", path.display());
        let dir = paths::canonical(path).unwrap_or_else(|| path.to_path_buf());
        let workspace = Workspace::read(&dir)?;
        let fingerprint = workspace.fingerprint();
        Ok(Self { name: paths::file_name(&dir), dir, workspace, fingerprint, startup: None, configuration: DEBUG.into() })
    }

    /// The programs F5 can start, with the package each belongs to, binaries first.
    fn programs(&self) -> Vec<(&Package, &Program)> {
        let all = self.workspace.packages.iter().flat_map(|package| package.programs.iter().map(move |program| (package, program)));
        let (binaries, examples): (Vec<_>, Vec<_>) = all.partition(|(_, program)| program.kind == ProgramKind::Binary);
        binaries.into_iter().chain(examples).collect()
    }

    /// The run menu's id of `program`.
    fn choice_id(package: &Package, program: &Program) -> String {
        match program.kind {
            ProgramKind::Binary => format!("{}/{}", package.name, program.name),
            ProgramKind::Example => format!("{EXAMPLE_CHOICE}{}/{}", package.name, program.name),
        }
    }

    /// What the run menu calls `program`: its name, with its package's when the
    /// workspace has several packages.
    fn label(&self, package: &Package, program: &Program) -> String {
        let name = match program.kind {
            ProgramKind::Binary => program.name.clone(),
            ProgramKind::Example => format!("{} (example)", program.name),
        };
        if self.workspace.packages.len() > 1 && package.name != program.name {
            format!("{} › {name}", package.name)
        } else {
            name
        }
    }

    /// What F5 starts: the chosen program while it is still there, else the package's
    /// own binary in the opened folder, else the first binary.
    fn startup(&self) -> Option<(&Package, &Program)> {
        let programs = self.programs();
        let chosen = self.startup.as_deref().and_then(|id| programs.iter().find(|(package, program)| Self::choice_id(package, program) == id));
        let here = || programs.iter().find(|(package, program)| program.kind == ProgramKind::Binary && paths::same_path(package.dir(), &self.dir));
        let first = || programs.iter().find(|(_, program)| program.kind == ProgramKind::Binary);
        chosen.or_else(here).or_else(first).copied()
    }

    /// The program an explorer row stands for: its `main` file.
    fn program_of_row(&self, row: &str) -> Option<(&Package, &Program)> {
        let file = explorer::path_of(row)?;
        self.programs().into_iter().find(|(_, program)| paths::same_path(&program.source, &file))
    }

    /// Where Cargo builds `program` to with the configuration's profile.
    fn program_path(&self, program: &Program) -> PathBuf {
        let profile = if self.configuration == RELEASE {
            "release"
        } else {
            "debug"
        };
        let mut dir = self.workspace.target_dir.join(profile);
        if program.kind == ProgramKind::Example {
            dir = dir.join("examples");
        }
        dir.join(format!("{}{}", program.name, toolchain::EXE))
    }

    /// `cargo build` with the configuration's profile and errors Cargo prints one per line, and `rest`.
    fn cargo_build(&self, rest: &[String]) -> anyhow::Result<BuildPlan> {
        let cargo = toolchain::require_cargo()?;
        let mut args = vec!["build".to_string(), "--message-format=short".to_string()];
        if self.configuration == RELEASE {
            args.push("--release".into());
        }
        args.extend_from_slice(rest);
        Ok(BuildPlan { command: (cargo.to_string_lossy().into_owned(), args), dir: self.dir.clone() })
    }

    /// What picks `program` of `package` for `cargo build`.
    fn select_program(package: &Package, program: &Program) -> Vec<String> {
        vec!["--package".into(), package.name.clone(), program.kind.option().into(), program.name.clone()]
    }

    fn app(&self, package: &Package, program: &Program) -> App {
        let (path, dir, name) = (self.program_path(program), self.dir.clone(), self.label(package, program));
        let (debugged, debug_name) = (path.clone(), name.clone());
        let notice = codelldb::find_codelldb().is_none().then(|| "Downloading the Rust debugger (CodeLLDB), only this once...".to_string());
        App {
            name,
            dir: self.dir.clone(),
            run: (path.to_string_lossy().into_owned(), Vec::new()),
            browser_url: None,
            debug: DebugSetup { notice, prepare: Box::new(move || codelldb::launch(&debugged, &dir, &debug_name)) },
        }
    }
}

impl ProjectModel for RustProject {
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
        if self.workspace.packages.len() > 1 {
            "Workspace"
        } else {
            "Package"
        }
    }

    fn explorer_title(&self) -> &'static str {
        "Explorer"
    }

    /// Everything but `.git`, what Cargo builds and what git ignores.
    fn scanner(&self) -> Box<dyn FnOnce() -> Scan + Send> {
        let (dir, target) = (self.dir.clone(), self.workspace.target_dir.clone());
        Box::new(move || {
            let mut ignored = git::ignored_dirs(&dir);
            if !ignored.contains(&target) {
                ignored.push(target);
            }
            let skip: HashSet<PathBuf> = ignored.iter().cloned().collect();
            Scan { root: scan_folder(&dir, &skip), ignored }
        })
    }

    fn ignored_dir_names(&self) -> &'static [&'static str] {
        &[TARGET]
    }

    /// The workspace is read again when a manifest, or a place Cargo finds programs
    /// in, changed; while a `Cargo.toml` is half edited, the old one stays.
    fn files_changed(&mut self) {
        if self.workspace.fingerprint() == self.fingerprint {
            return;
        }
        if let Ok(workspace) = Workspace::read(&self.dir) {
            self.workspace = workspace;
        }
        self.fingerprint = self.workspace.fingerprint();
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
        let selected = self.startup().map(|(package, program)| Self::choice_id(package, program));
        let choice = |package: &Package, program: &Program| {
            let id = Self::choice_id(package, program);
            RunChoice { checked: Some(&id) == selected.as_ref(), id, label: self.label(package, program) }
        };
        let programs = self.programs();
        let binaries: Vec<RunChoice> = programs.iter().filter(|(_, p)| p.kind == ProgramKind::Binary).map(|(package, program)| choice(package, program)).collect();
        let examples: Vec<RunChoice> = programs.iter().filter(|(_, p)| p.kind == ProgramKind::Example).map(|(package, program)| choice(package, program)).collect();
        let configurations = [DEBUG, RELEASE].map(|c| RunChoice { id: c.into(), label: c.into(), checked: self.configuration == c }).to_vec();
        Some(RunMenu {
            label: self.startup().map_or_else(|| "No binaries".to_string(), |(package, program)| self.label(package, program)),
            detail: self.configuration.clone(),
            sections: vec![
                RunSection { title: STARTUP.into(), groups: [binaries, examples].into_iter().filter(|group| !group.is_empty()).collect() },
                RunSection { title: CONFIGURATION.into(), groups: vec![configurations] },
            ],
        })
    }

    fn select(&mut self, choices: &[(String, String)]) -> anyhow::Result<()> {
        let (mut startup, mut configuration) = (None, None);
        for (section, choice) in choices {
            if section.eq_ignore_ascii_case(STARTUP) {
                let found = self
                    .programs()
                    .into_iter()
                    .find(|(package, program)| Self::choice_id(package, program) == *choice || self.label(package, program).eq_ignore_ascii_case(choice) || program.name == *choice)
                    .map(|(package, program)| Self::choice_id(package, program));
                startup = Some(found.ok_or_else(|| anyhow::anyhow!("{} has no binary or example '{choice}'", self.name))?);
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

    /// Build the program, then run what Cargo built.
    fn start_plan(&self) -> anyhow::Result<StartPlan> {
        let (package, program) = self.startup().ok_or_else(|| anyhow::anyhow!("{} has no binary to start", self.name))?;
        let build = self.cargo_build(&Self::select_program(package, program))?;
        Ok(StartPlan { build: Some(build), apps: vec![self.app(package, program)] })
    }

    /// `cargo build` of the workspace, the startup program or a package. Cargo builds
    /// only what changed and has no rebuild.
    fn build_plan(&self, scope: &BuildScope, rebuild: bool) -> anyhow::Result<BuildPlan> {
        anyhow::ensure!(!rebuild, "Cargo builds what changed and has no rebuild; run `cargo clean` in a terminal, then Build");
        let rest = match scope {
            BuildScope::All => vec!["--workspace".to_string()],
            BuildScope::Startup => match self.startup() {
                Some((package, program)) => Self::select_program(package, program),
                None => vec!["--workspace".to_string()],
            },
            BuildScope::Row(row) => {
                let dir = explorer::path_of(row).ok_or_else(|| anyhow::anyhow!("{row} is no folder of {}", self.name))?;
                let package = self.workspace.package_in(&dir).ok_or_else(|| anyhow::anyhow!("{} is no package of {}", dir.display(), self.name))?;
                vec!["--package".to_string(), package.name.clone()]
            }
        };
        self.cargo_build(&rest)
    }

    fn parse_diagnostic(&self, line: &str) -> Option<Diagnostic> {
        parse_diagnostic(line, &self.workspace.root)
    }

    /// The `main` file of the startup program.
    fn emphasized_rows(&self) -> Vec<String> {
        self.startup().map(|(_, program)| file_id(&program.source)).into_iter().collect()
    }

    /// A program's `main` file can become what F5 starts; a package's folder builds it.
    fn row_actions(&self, row: &str) -> Vec<RowAction> {
        let action = |label: &str, command: RowCommand| RowAction { label: label.into(), command };
        if let Some((package, program)) = self.program_of_row(row) {
            return vec![action("Set as Startup Program", RowCommand::Select { section: STARTUP.into(), choice: Self::choice_id(package, program) })];
        }
        let Some(dir) = explorer::path_of(row).filter(|_| explorer::kind_of(row) == explorer::NodeKind::Folder) else {
            return Vec::new();
        };
        let mut actions = Vec::new();
        if row == dir_id(&self.workspace.root) && self.workspace.packages.len() > 1 {
            actions.push(action("Build Workspace", RowCommand::Build(BuildScope::All)));
        }
        if self.workspace.package_in(&dir).is_some() {
            actions.push(action("Build", RowCommand::Build(BuildScope::Row(row.to_string()))));
        }
        actions
    }

    fn file_of_row(&self, row: &str) -> Option<PathBuf> {
        let dir = explorer::path_of(row).filter(|_| explorer::kind_of(row) == explorer::NodeKind::Folder)?;
        self.workspace.package_in(&dir).map(|package| package.manifest.clone())
    }

    fn language_server(&self) -> Option<LanguageServerSpec> {
        Some(LanguageServerSpec {
            name: "Rust",
            language_id: toolchain::language_id,
            find: toolchain::find_rust_analyzer,
            install: toolchain::ensure_rust_analyzer,
            args: &[],
            root: self.workspace.root.clone(),
            open: Vec::new(),
            loaded: None,
        })
    }

    fn agent_status(&self) -> Value {
        let packages: Vec<Value> = self
            .workspace
            .packages
            .iter()
            .map(|package| {
                let programs: Vec<Value> = package
                    .programs
                    .iter()
                    .map(|program| json!({ "name": program.name, "kind": format!("{:?}", program.kind).to_lowercase(), "source": program.source, "choice": Self::choice_id(package, program) }))
                    .collect();
                json!({ "name": package.name, "manifest": package.manifest, "programs": programs })
            })
            .collect();
        json!({
            "workspace_root": self.workspace.root,
            "target_dir": self.workspace.target_dir,
            "packages": packages,
            "startup": self.startup().map(|(package, program)| Self::choice_id(package, program)),
            "configuration": self.configuration,
            "cargo": toolchain::find_cargo(),
        })
    }
}
