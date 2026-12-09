//! An open Node.js package: its scripts are what F5 runs, its package manager
//! installs and runs them, js-debug debugs them and TypeScript reads its code.

use std::collections::HashSet;
use std::path::{Path, PathBuf};

use code_code_core::explorer::{dir_id, scan_folder};
use code_code_core::language_server::LanguageServerSpec;
use code_code_core::plugin::{
    App, BuildPlan, BuildScope, DebugSetup, Diagnostic, ProjectModel, RowAction, RowCommand, RunChoice, RunMenu, RunSection, Scan, Settings,
    StartPlan,
};
use code_code_core::{git, paths};
use serde_json::{Value, json};

use crate::diagnostics::parse_diagnostic;
use crate::js_debug;
use crate::package::Package;
use crate::typescript;

const SCRIPT: &str = "Script";

/// The script `Build` runs.
const BUILD_SCRIPT: &str = "build";

/// The scripts F5 runs when none was chosen, best first: what starts the app for development.
const PREFERRED_SCRIPTS: [&str; 4] = ["dev", "start", "serve", "watch"];

/// The folder of installed packages, which the explorer and the watcher leave out.
const NODE_MODULES: &str = "node_modules";

pub struct NodeProject {
    dir: PathBuf,
    name: String,
    package: Package,
    /// The script the user chose for F5; it may since have left `package.json`.
    script: Option<String>,
}

impl NodeProject {
    /// The package in the folder `path`.
    pub fn open(path: &Path) -> anyhow::Result<Self> {
        anyhow::ensure!(path.is_dir(), "No such folder: {}", path.display());
        let dir = paths::canonical(path).unwrap_or_else(|| path.to_path_buf());
        let package = Package::read(&dir)?;
        Ok(Self { name: paths::file_name(&dir), dir, package, script: None })
    }

    /// The script F5 runs: the chosen one while `package.json` still has it, else the preferred one.
    fn script(&self) -> Option<&str> {
        let chosen = self.script.as_deref().filter(|script| self.package.script(script).is_some());
        let preferred = || PREFERRED_SCRIPTS.into_iter().find(|script| self.package.script(script).is_some());
        let first = || self.package.scripts.first().map(|(name, _)| name.as_str());
        chosen.or_else(preferred).or_else(first)
    }

    /// The command that runs `script`.
    fn run_command(&self, script: &str) -> (String, Vec<String>) {
        (self.package.manager.program(), vec!["run".into(), script.into()])
    }

    /// Whether the package lists dependencies that are not installed.
    fn needs_install(&self) -> bool {
        self.package.has_dependencies && !self.dir.join(NODE_MODULES).is_dir()
    }

    fn app(&self, script: &str) -> App {
        let (dir, manager, name) = (self.dir.clone(), self.package.manager, script.to_string());
        let notice = js_debug::find_js_debug().is_none().then(|| "Downloading the JavaScript debugger, only this once...".to_string());
        App {
            name: script.to_string(),
            dir: self.dir.clone(),
            run: self.run_command(script),
            browser_url: None,
            debug: DebugSetup { notice, prepare: Box::new(move || js_debug::launch(&dir, manager, &name)) },
        }
    }
}

impl ProjectModel for NodeProject {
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
        "Package"
    }

    fn explorer_title(&self) -> &'static str {
        "Explorer"
    }

    /// Everything but `.git`, `node_modules` and what git ignores.
    fn scanner(&self) -> Box<dyn FnOnce() -> Scan + Send> {
        let dir = self.dir.clone();
        Box::new(move || {
            let mut ignored = git::ignored_dirs(&dir);
            let node_modules = dir.join(NODE_MODULES);
            if !ignored.contains(&node_modules) {
                ignored.push(node_modules);
            }
            let skip: HashSet<PathBuf> = ignored.iter().cloned().collect();
            Scan { root: scan_folder(&dir, &skip), ignored }
        })
    }

    fn ignored_dir_names(&self) -> &'static [&'static str] {
        &[NODE_MODULES]
    }

    /// `package.json` may have new scripts; while it is half edited, the old ones stay.
    fn files_changed(&mut self) {
        if let Ok(package) = Package::read(&self.dir) {
            self.package = package;
        }
    }

    fn restore(&mut self, saved: &Settings) {
        self.script = saved.get("script").and_then(Value::as_str).map(str::to_string);
    }

    fn save(&self, settings: &mut Settings) {
        match &self.script {
            Some(script) => settings.insert("script".into(), Value::String(script.clone())),
            None => settings.remove("script"),
        };
    }

    fn run_menu(&self) -> Option<RunMenu> {
        let selected = self.script();
        let choices = self
            .package
            .scripts
            .iter()
            .map(|(name, _)| RunChoice { id: name.clone(), label: name.clone(), checked: Some(name.as_str()) == selected })
            .collect();
        Some(RunMenu {
            label: selected.unwrap_or("No scripts").to_string(),
            detail: self.package.manager.name().to_string(),
            sections: vec![RunSection { title: SCRIPT.into(), groups: vec![choices] }],
        })
    }

    fn select(&mut self, choices: &[(String, String)]) -> anyhow::Result<()> {
        let mut script = None;
        for (section, choice) in choices {
            anyhow::ensure!(section.eq_ignore_ascii_case(SCRIPT), "Unknown run option '{section}' (have: {SCRIPT})");
            anyhow::ensure!(self.package.script(choice).is_some(), "package.json has no script '{choice}'");
            script = Some(choice.clone());
        }
        if script.is_some() {
            self.script = script;
        }
        Ok(())
    }

    /// The script, after installing the dependencies when they are missing.
    fn start_plan(&self) -> anyhow::Result<StartPlan> {
        let script = self.script().ok_or_else(|| anyhow::anyhow!("package.json has no scripts to run"))?;
        let build = self.needs_install().then(|| BuildPlan { command: (self.package.manager.program(), vec!["install".into()]), dir: self.dir.clone() });
        Ok(StartPlan { build, apps: vec![self.app(script)] })
    }

    /// The `build` script; the whole package is the only scope.
    fn build_plan(&self, _scope: &BuildScope, _rebuild: bool) -> anyhow::Result<BuildPlan> {
        anyhow::ensure!(self.package.script(BUILD_SCRIPT).is_some(), "package.json has no '{BUILD_SCRIPT}' script");
        Ok(BuildPlan { command: self.run_command(BUILD_SCRIPT), dir: self.dir.clone() })
    }

    fn parse_diagnostic(&self, line: &str) -> Option<Diagnostic> {
        parse_diagnostic(line, &self.dir)
    }

    /// The package's folder: Build, when there is a `build` script.
    fn row_actions(&self, row: &str) -> Vec<RowAction> {
        if row != dir_id(&self.dir) || self.package.script(BUILD_SCRIPT).is_none() {
            return Vec::new();
        }
        vec![RowAction { label: "Build".into(), command: RowCommand::Build(BuildScope::All) }]
    }

    fn language_server(&self) -> Option<LanguageServerSpec> {
        Some(LanguageServerSpec {
            name: "TypeScript",
            language_id: typescript::language_id,
            find: typescript::find_typescript,
            install: typescript::ensure_typescript,
            args: &["--lsp", "--stdio"],
            root: self.dir.clone(),
            open: Vec::new(),
            loaded: None,
        })
    }

    fn agent_status(&self) -> Value {
        let scripts: serde_json::Map<String, Value> = self.package.scripts.iter().map(|(name, command)| (name.clone(), Value::String(command.clone()))).collect();
        json!({
            "package": self.package.name,
            "package_manager": self.package.manager.name(),
            "script": self.script(),
            "scripts": scripts,
            "dependencies_installed": !self.needs_install(),
        })
    }
}
