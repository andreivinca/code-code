//! An open Cargo package or workspace: its binaries and examples are what F5
//! builds and starts, `cargo build` builds it, CodeLLDB debugs it and
//! rust-analyzer reads its code.

use std::any::Any;
use std::path::{Path, PathBuf};

use code_code_core::explorer::{dir_id, file_id};
use code_code_core::language_server::LanguageServerSpec;
use code_code_core::plugin::{
    App, BuildPlan, BuildScope, CommandLine, Configuration, DebugSetup, Diagnostic, ProgramChoice, ProjectFolder, ProjectModel, RowAction, RowCommand,
    RunChoice, RunMenu, Refresh, RunSection, STARTUP_TITLE, Scan, Settings, StartPlan, TestGroup, TestName, TestReader, TestSearch, TestSearchBy, TestSearchNeeds,
};
use code_code_core::{explorer, paths};
use serde_json::{Value, json};

use crate::cargo::{Fingerprint, Package, Program, ProgramKind, Workspace};
use crate::diagnostics::parse_diagnostic;
use crate::test_output::{self, CargoListReader, CargoTestReader};
use crate::{codelldb, rust_analyzer, toolchain};

/// Cargo's `release` profile (`--release`).
const RELEASE: Configuration = Configuration::Release;

/// Where Cargo builds to, which the explorer and the watcher leave out.
const TARGET: &str = "target";

/// The file that makes a folder a package or a workspace.
const MANIFEST: &str = "Cargo.toml";

/// Run menu choice ids of examples start with it; those of binaries are `package/binary`.
const EXAMPLE_CHOICE: &str = "example:";

pub struct RustProject {
    folder: ProjectFolder,
    workspace: Workspace,
    /// What [`Workspace::fingerprint`] was when the workspace was read.
    fingerprint: Fingerprint,
    /// The program chosen for F5, by its choice id, and its configuration.
    run: ProgramChoice,
}

/// The programs F5 can start, each with the package it belongs to.
struct Programs<'a> {
    binaries: Vec<(&'a Package, &'a Program)>,
    examples: Vec<(&'a Package, &'a Program)>,
}

impl<'a> Programs<'a> {
    /// All of them, binaries first.
    fn all(&self) -> impl Iterator<Item = (&'a Package, &'a Program)> + '_ {
        self.binaries.iter().chain(&self.examples).copied()
    }
}

impl RustProject {
    /// The package or workspace in the folder `path`.
    pub fn open(path: &Path) -> anyhow::Result<Self> {
        let folder = ProjectFolder::open(path)?;
        let workspace = Workspace::read(&folder.dir)?;
        let fingerprint = workspace.fingerprint();
        Ok(Self { folder, workspace, fingerprint, run: ProgramChoice::default() })
    }

    /// The programs F5 can start, with the package each belongs to, binaries first.
    fn programs(&self) -> Programs<'_> {
        let all = self.workspace.packages.iter().flat_map(|package| package.programs.iter().map(move |program| (package, program)));
        let (binaries, examples) = all.partition(|(_, program)| program.kind == ProgramKind::Binary);
        Programs { binaries, examples }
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
        let chosen = self.run.startup.as_deref().and_then(|id| programs.all().find(|(package, program)| Self::choice_id(package, program) == id));
        let here = || programs.binaries.iter().copied().find(|(package, _)| paths::same_path(package.dir(), &self.folder.dir));
        let first = || programs.binaries.first().copied();
        chosen.or_else(here).or_else(first)
    }

    /// The choice id of the program `choice` names, as the run menu or Cargo does.
    fn program_named(&self, choice: &str) -> anyhow::Result<String> {
        let named = |package: &Package, program: &Program| Self::choice_id(package, program) == choice || self.label(package, program).eq_ignore_ascii_case(choice) || program.name == choice;
        let found = self.programs().all().find(|(package, program)| named(package, program)).map(|(package, program)| Self::choice_id(package, program));
        found.ok_or_else(|| anyhow::anyhow!("{} has no binary or example '{choice}'", self.folder.name))
    }

    /// The program an explorer row stands for: its `main` file.
    fn program_of_row(&self, row: &str) -> Option<(&Package, &Program)> {
        self.workspace.program_at(&explorer::path_of(row)?)
    }

    /// Where Cargo builds `program` to with the configuration's profile.
    fn program_path(&self, program: &Program) -> PathBuf {
        let profile = if self.run.configuration == RELEASE {
            "release"
        } else {
            "debug"
        };
        let mut dir = self.workspace.target_dir.join(profile);
        if program.kind == ProgramKind::Example {
            dir = dir.join("examples");
        }
        dir.join(paths::program_name(&program.name))
    }

    /// `cargo build` with the configuration's profile and errors Cargo prints one per line, and `rest`.
    fn cargo_build(&self, rest: &[String]) -> anyhow::Result<BuildPlan> {
        let cargo = toolchain::require_cargo()?;
        let mut args = vec!["build".to_string(), "--message-format=short".to_string()];
        if self.run.configuration == RELEASE {
            args.push("--release".into());
        }
        args.extend_from_slice(rest);
        Ok(BuildPlan { command: CommandLine::new(cargo, args), dir: self.folder.dir.clone() })
    }

    /// What picks `program` of `package` for `cargo build`.
    fn select_program(package: &Package, program: &Program) -> Vec<String> {
        vec!["--package".into(), package.name.clone(), program.kind.option().into(), program.name.clone()]
    }

    fn app(&self, package: &Package, program: &Program) -> App {
        let (path, dir, name) = (self.program_path(program), self.folder.dir.clone(), self.label(package, program));
        let (debugged, debug_name) = (path.clone(), name.clone());
        let debug = DebugSetup::new(codelldb::find_codelldb, "Downloading the Rust debugger (CodeLLDB), only this once...", move || codelldb::launch(&debugged, &dir, &debug_name));
        App::of_program(name, self.folder.dir.clone(), &path, debug)
    }
}

impl ProjectModel for RustProject {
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
        let (dir, target) = (self.folder.dir.clone(), self.workspace.target_dir.clone());
        Box::new(move || Scan::of_folder(&dir, vec![target]))
    }

    fn ignored_dir_names(&self) -> &'static [&'static str] {
        &[TARGET]
    }

    /// The workspace is read again (with `cargo metadata`) when a manifest, also one of a
    /// package it does not know yet, or a place Cargo finds programs in, changed.
    fn refresh(&mut self, changed: &[PathBuf]) -> Option<Refresh> {
        let manifest_changed = changed.iter().any(|path| path.file_name().is_some_and(|name| name == MANIFEST));
        if !manifest_changed && self.workspace.fingerprint() == self.fingerprint {
            return None;
        }
        let dir = self.folder.dir.clone();
        Some(Box::new(move || Box::new(Workspace::read(&dir))))
    }

    /// While a `Cargo.toml` is half edited, the old workspace stays.
    fn take_refresh(&mut self, found: Box<dyn Any + Send>) {
        if let Ok(read) = found.downcast::<anyhow::Result<Workspace>>()
            && let Ok(workspace) = *read
        {
            self.workspace = workspace;
        }
        self.fingerprint = self.workspace.fingerprint();
    }

    fn restore(&mut self, saved: &Settings) {
        self.run.restore(saved);
    }

    fn save(&self, settings: &mut Settings) {
        self.run.save(settings);
    }

    fn run_menu(&self) -> Option<RunMenu> {
        let startup = self.startup();
        let selected = startup.map(|(package, program)| Self::choice_id(package, program));
        let choice = |(package, program): &(&Package, &Program)| {
            let id = Self::choice_id(package, program);
            RunChoice { checked: Some(&id) == selected.as_ref(), id, label: self.label(package, program) }
        };
        let programs = self.programs();
        let binaries: Vec<RunChoice> = programs.binaries.iter().map(choice).collect();
        let examples: Vec<RunChoice> = programs.examples.iter().map(choice).collect();
        Some(RunMenu {
            label: startup.map_or_else(|| "No binaries".to_string(), |(package, program)| self.label(package, program)),
            detail: self.run.configuration.name().to_string(),
            sections: vec![RunSection::grouped(STARTUP_TITLE, [binaries, examples]), self.run.configuration.section()],
        })
    }

    fn select(&mut self, choices: &[(String, String)]) -> anyhow::Result<()> {
        self.run = self.run.choosing(choices, |choice| self.program_named(choice))?;
        Ok(())
    }

    /// Build the program, then run what Cargo built.
    fn start_plan(&self) -> anyhow::Result<StartPlan> {
        let (package, program) = self.startup().ok_or_else(|| anyhow::anyhow!("{} has no binary to start", self.folder.name))?;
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
                let dir = explorer::path_of(row).ok_or_else(|| anyhow::anyhow!("{row} is no folder of {}", self.folder.name))?;
                let package = self.workspace.package_in(&dir).ok_or_else(|| anyhow::anyhow!("{} is no package of {}", dir.display(), self.folder.name))?;
                vec!["--package".to_string(), package.name.clone()]
            }
        };
        self.cargo_build(&rest)
    }

    fn test_commands(&self) -> Vec<String> {
        vec![test_output::TEST_ALL.to_string()]
    }

    fn test_reader(&self, _command: &str) -> Option<Box<dyn TestReader>> {
        Some(Box::new(CargoTestReader::default()))
    }

    fn command_for_tests(&self, command: &str, tests: &[TestName]) -> Option<String> {
        test_output::command_for(command, tests)
    }

    fn test_search(&self) -> Option<TestSearch> {
        let by = TestSearchBy::Command { line: test_output::LIST_ALL.to_string(), reader: Box::new(CargoListReader::default()) };
        Some(TestSearch { needs: TestSearchNeeds::Build, by })
    }

    /// A package's library by the package, which builds only that; another test program by its
    /// tests.
    fn command_for_group(&self, command: &str, group: &TestGroup) -> Option<String> {
        let packages = self.workspace.packages.iter().map(|package| {
            let is_program = package.programs.iter().any(|program| program.name.replace('-', "_") == package.name.replace('-', "_"));
            (package.name.clone(), is_program)
        });
        let tests = || group.tests.iter().map(|test| TestName { group: group.name.clone(), name: test.clone() }).collect::<Vec<_>>();
        test_output::command_for_group(command, &group.name, packages).or_else(|| test_output::command_for(command, &tests()))
    }

    fn tool_dirs(&self) -> Vec<PathBuf> {
        toolchain::find_cargo().and_then(|cargo| cargo.parent().map(Path::to_path_buf)).into_iter().collect()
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
        if let Some((package, program)) = self.program_of_row(row) {
            return vec![RowAction::new("Set as Startup Program", RowCommand::Select { section: STARTUP_TITLE.into(), choice: Self::choice_id(package, program) })];
        }
        let Some(dir) = explorer::folder_of(row) else {
            return Vec::new();
        };
        let mut actions = Vec::new();
        if row == dir_id(&self.workspace.root) && self.workspace.packages.len() > 1 {
            actions.push(RowAction::new("Build Workspace", RowCommand::Build(BuildScope::All)));
        }
        if self.workspace.package_in(&dir).is_some() {
            actions.push(RowAction::new("Build", RowCommand::Build(BuildScope::Row(row.to_string()))));
        }
        actions
    }

    fn file_of_row(&self, row: &str) -> Option<PathBuf> {
        let dir = explorer::folder_of(row)?;
        self.workspace.package_in(&dir).map(|package| package.manifest.clone())
    }

    fn language_server(&self) -> Option<LanguageServerSpec> {
        Some(LanguageServerSpec {
            name: "Rust",
            language_id: rust_analyzer::language_id,
            find: rust_analyzer::find_rust_analyzer,
            install: rust_analyzer::ensure_rust_analyzer,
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
                    .map(|program| json!({ "name": program.name, "kind": program.kind.name(), "source": program.source, "choice": Self::choice_id(package, program) }))
                    .collect();
                json!({ "name": package.name, "manifest": package.manifest, "programs": programs })
            })
            .collect();
        json!({
            "workspace_root": self.workspace.root,
            "target_dir": self.workspace.target_dir,
            "packages": packages,
            "startup": self.startup().map(|(package, program)| Self::choice_id(package, program)),
            "configuration": self.run.configuration.name(),
            "cargo": toolchain::find_cargo(),
        })
    }
}

#[cfg(test)]
mod tests {
    use code_code_core::plugin::ProjectModel as _;
    use code_code_core::testing::Scratch;

    use super::RustProject;

    #[test]
    fn a_package_added_to_the_workspace_is_seen_at_once() {
        let scratch = Scratch::new("cargo-members");
        let add_package = |name: &str| {
            let dir = scratch.0.join("crates").join(name);
            std::fs::create_dir_all(dir.join("src")).unwrap();
            std::fs::write(dir.join("Cargo.toml"), format!("[package]\nname = \"{name}\"\nversion = \"0.1.0\"\nedition = \"2021\"\n")).unwrap();
            std::fs::write(dir.join("src").join("main.rs"), "fn main() {}\n").unwrap();
            dir.join("Cargo.toml")
        };
        std::fs::write(scratch.0.join("Cargo.toml"), "[workspace]\nresolver = \"2\"\nmembers = [\"crates/*\"]\n").unwrap();
        add_package("first");
        let mut project = RustProject::open(&scratch.0).unwrap();
        assert!(project.refresh(&[scratch.0.join("notes.txt")]).is_none());

        let manifest = add_package("second");
        let read_again = project.refresh(&[manifest]).unwrap();
        project.take_refresh(read_again());
        let names: Vec<&str> = project.workspace.packages.iter().map(|package| package.name.as_str()).collect();
        assert_eq!(names, ["first", "second"]);
    }
}
