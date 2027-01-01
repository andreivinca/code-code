//! An open Go module: its main packages are what F5 builds and starts, `go build`
//! builds it, Delve debugs it and gopls reads its code.

use std::any::Any;
use std::collections::hash_map::DefaultHasher;
use std::hash::{Hash as _, Hasher as _};
use std::path::{Path, PathBuf};

use code_code_core::explorer::dir_id;
use code_code_core::language_server::LanguageServerSpec;
use code_code_core::plugin::{
    App, BuildPlan, BuildScope, CommandLine, Configuration, DebugSetup, Diagnostic, ProgramChoice, ProjectFolder, ProjectModel, RowAction, RowCommand,
    RunChoice, RunMenu, Refresh, RunSection, STARTUP_TITLE, Scan, Settings, StartPlan, TestGroup, TestName, TestReader, TestSearch, TestSearchBy, TestSearchNeeds,
};
use code_code_core::{explorer, paths};
use serde_json::{Value, json};

use crate::diagnostics::parse_diagnostic;
use crate::packages::{MainPackage, MainPackages, packages_under, slash_rel};
use crate::test_output::{self, GoListReader, GoTestReader};
use crate::{delve, gopls, toolchain};

/// Built for the debugger: no optimizations, nothing inlined.
const DEBUG: Configuration = Configuration::Debug;

/// Where `go build` discards what it builds when a single main package would be written out.
const NULL_DEVICE: &str = if cfg!(windows) {
    "NUL"
} else {
    "/dev/null"
};

pub struct GoProject {
    folder: ProjectFolder,
    /// The module's path in `go.mod`, when it has one.
    module: Option<String>,
    packages: MainPackages,
    /// The main package chosen for F5, by its [`MainPackage::rel`], and its configuration.
    run: ProgramChoice,
}

impl GoProject {
    /// The module (or workspace) in the folder `path`.
    pub fn open(path: &Path) -> anyhow::Result<Self> {
        let folder = ProjectFolder::open(path)?;
        let mut packages = MainPackages::default();
        packages.refresh(&folder.dir);
        Ok(Self { module: module_path(&folder.dir), folder, packages, run: ProgramChoice::default() })
    }

    /// The main package F5 starts: the chosen one while it is still there, else the module's own, else the first.
    fn startup(&self) -> Option<&MainPackage> {
        let list = &self.packages.list;
        let chosen = self.run.startup.as_deref().and_then(|rel| list.iter().find(|p| p.rel == rel));
        chosen.or_else(|| list.first())
    }

    /// What the run menu calls `package`.
    fn label(&self, package: &MainPackage) -> String {
        if package.is_module_root() {
            self.folder.name.clone()
        } else {
            package.rel.clone()
        }
    }

    /// The choice id of the main package `choice` names, as the run menu or its folder does.
    fn package_named(&self, choice: &str) -> anyhow::Result<String> {
        let found = self.packages.list.iter().find(|p| p.rel == choice || self.label(p).eq_ignore_ascii_case(choice));
        found.map(|package| package.rel.clone()).ok_or_else(|| anyhow::anyhow!("{} has no main package '{choice}'", self.folder.name))
    }

    /// The main package an explorer row stands for: its folder.
    fn package_of_row(&self, row: &str) -> Option<&MainPackage> {
        self.packages.package_in(&explorer::path_of(row)?)
    }

    /// Where F5 builds `package` to: a folder of the system's temporary files per
    /// module, so building never adds files to the project.
    fn program_path(&self, package: &MainPackage) -> PathBuf {
        let mut hasher = DefaultHasher::new();
        self.folder.dir.hash(&mut hasher);
        let folder = std::env::temp_dir().join("code-code-go").join(format!("{}-{:016x}", self.folder.name, hasher.finish()));
        folder.join(paths::program_name(&package.program_name()))
    }

    /// `go build` with the configuration's flags, and `rest`.
    fn go_build(&self, go: &Path, rest: &[String]) -> BuildPlan {
        let mut args = vec!["build".to_string()];
        if self.run.configuration == DEBUG {
            args.extend(["-gcflags".to_string(), "all=-N -l".to_string()]);
        }
        args.extend_from_slice(rest);
        BuildPlan { command: CommandLine::new(go, args), dir: self.folder.dir.clone() }
    }

    fn app(&self, package: &MainPackage, program: PathBuf) -> App {
        let name = self.label(package);
        let (dir, debug_name, debugged) = (self.folder.dir.clone(), name.clone(), program.clone());
        let debug = DebugSetup::new(delve::find_delve, "Installing the Go debugger (Delve), only this once...", move || delve::launch(&debugged, &dir, &debug_name));
        App::of_program(name, self.folder.dir.clone(), &program, debug)
    }
}

impl ProjectModel for GoProject {
    fn path(&self) -> &Path {
        &self.folder.dir
    }

    fn dir(&self) -> &Path {
        &self.folder.dir
    }

    fn name(&self) -> &str {
        &self.folder.name
    }

    fn noun(&self) -> &'static str {
        "Module"
    }

    fn explorer_title(&self) -> &'static str {
        "Explorer"
    }

    /// Everything but `.git` and what git ignores.
    fn scanner(&self) -> Box<dyn FnOnce() -> Scan + Send> {
        let dir = self.folder.dir.clone();
        Box::new(move || Scan::of_folder(&dir, Vec::new()))
    }

    /// Packages may have become, or stopped being, main packages, when a Go file,
    /// `go.mod` or a folder changed. The files read before go with the work, which
    /// reads again only those that changed.
    fn refresh(&mut self, changed: &[PathBuf]) -> Option<Refresh> {
        if !changed.iter().any(|path| concerns_packages(path)) {
            return None;
        }
        let dir = self.folder.dir.clone();
        let mut packages = self.packages.take_files();
        Some(Box::new(move || {
            packages.refresh(&dir);
            Box::new(Refreshed { packages, module: module_path(&dir) })
        }))
    }

    fn take_refresh(&mut self, found: Box<dyn Any + Send>) {
        if let Ok(found) = found.downcast::<Refreshed>() {
            self.packages = found.packages;
            self.module = found.module;
        }
    }

    fn restore(&mut self, saved: &Settings) {
        self.run.restore(saved);
    }

    fn save(&self, settings: &mut Settings) {
        self.run.save(settings);
    }

    fn run_menu(&self) -> Option<RunMenu> {
        let selected = self.startup();
        let packages = self
            .packages
            .list
            .iter()
            .map(|package| RunChoice { id: package.rel.clone(), label: self.label(package), checked: Some(package) == selected })
            .collect();
        Some(RunMenu {
            label: selected.map_or_else(|| "No main package".to_string(), |package| self.label(package)),
            detail: self.run.configuration.name().to_string(),
            sections: vec![RunSection::single(STARTUP_TITLE, packages), self.run.configuration.section()],
        })
    }

    fn select(&mut self, choices: &[(String, String)]) -> anyhow::Result<()> {
        self.run = self.run.choosing(choices, |choice| self.package_named(choice))?;
        Ok(())
    }

    /// Build the main package into the system's temporary files, then run what was built.
    fn start_plan(&self) -> anyhow::Result<StartPlan> {
        let package = self.startup().ok_or_else(|| anyhow::anyhow!("{} has no main package to start", self.folder.name))?;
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
                let dir = explorer::path_of(row).ok_or_else(|| anyhow::anyhow!("{row} is no folder of {}", self.folder.name))?;
                rest.push(packages_under(&slash_rel(&dir, &self.folder.dir).unwrap_or_default()));
            }
            (BuildScope::All | BuildScope::Startup, _) => {
                rest.push("./...".into());
            }
        }
        Ok(self.go_build(&go, &rest))
    }

    fn test_commands(&self) -> Vec<String> {
        vec![test_output::TEST_ALL.to_string()]
    }

    fn test_reader(&self, command: &str) -> Option<Box<dyn TestReader>> {
        command.contains(" -json").then(|| Box::new(GoTestReader::new(self.module.clone())) as Box<dyn TestReader>)
    }

    fn command_for_tests(&self, command: &str, tests: &[TestName]) -> Option<String> {
        test_output::command_for(command, tests)
    }

    fn test_search(&self) -> Option<TestSearch> {
        let by = TestSearchBy::Command { line: test_output::LIST_ALL.to_string(), reader: Box::new(GoListReader::new(self.module.clone())) };
        Some(TestSearch { needs: TestSearchNeeds::Build, by })
    }

    fn command_for_group(&self, command: &str, group: &TestGroup) -> Option<String> {
        test_output::command_for_group(command, &group.name, self.module.as_deref())
    }

    fn tool_dirs(&self) -> Vec<PathBuf> {
        toolchain::find_go().and_then(|go| go.parent().map(Path::to_path_buf)).into_iter().collect()
    }

    fn parse_diagnostic(&self, line: &str) -> Option<Diagnostic> {
        parse_diagnostic(line, &self.folder.dir)
    }

    /// The folder of the startup package.
    fn emphasized_rows(&self) -> Vec<String> {
        self.startup().map(|package| dir_id(&package.dir)).into_iter().collect()
    }

    /// The module's folder builds it all; a main package's folder can become what F5 starts.
    fn row_actions(&self, row: &str) -> Vec<RowAction> {
        let mut actions = Vec::new();
        if let Some(package) = self.package_of_row(row) {
            actions.push(RowAction::new("Set as Startup Package", RowCommand::Select { section: STARTUP_TITLE.into(), choice: package.rel.clone() }));
        }
        if row == dir_id(&self.folder.dir) {
            actions.push(RowAction::new("Build Module", RowCommand::Build(BuildScope::All)));
        } else if explorer::kind_of(row) == explorer::NodeKind::Folder {
            actions.push(RowAction::new("Build", RowCommand::Build(BuildScope::Row(row.to_string()))));
        }
        actions
    }

    fn language_server(&self) -> Option<LanguageServerSpec> {
        Some(LanguageServerSpec {
            name: "Go",
            language_id: gopls::language_id,
            find: gopls::find_gopls,
            install: gopls::ensure_gopls,
            args: &[],
            root: self.folder.dir.clone(),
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
            "configuration": self.run.configuration.name(),
            "go": toolchain::find_go(),
        })
    }
}

/// What reading a module's packages again found.
struct Refreshed {
    packages: MainPackages,
    module: Option<String>,
}

/// Whether a change of `path` can change which packages are main packages: a Go
/// file, `go.mod`, or a folder (a name without an extension, as one that is gone has).
fn concerns_packages(path: &Path) -> bool {
    path.file_name().is_some_and(|name| name == "go.mod") || path.extension().is_none_or(|extension| extension == "go")
}

/// The module path `go.mod` in `dir` declares.
fn module_path(dir: &Path) -> Option<String> {
    let text = std::fs::read_to_string(dir.join("go.mod")).ok()?;
    text.lines().find_map(|line| line.trim().strip_prefix("module ")).map(|path| path.trim().trim_matches('"').to_string())
}
