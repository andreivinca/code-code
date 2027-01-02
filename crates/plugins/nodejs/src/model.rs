//! An open Node.js package: its scripts are what F5 runs, its package manager
//! installs and runs them, js-debug debugs them and TypeScript reads its code.

use std::any::Any;
use std::path::{Path, PathBuf};

use code_code_core::explorer::dir_id;
use code_code_core::language_server::LanguageServerSpec;
use code_code_core::plugin::{
    App, BuildPlan, BuildScope, CommandLine, DebugSetup, Diagnostic, ProjectFolder, ProjectModel, Refresh, RowAction, RowCommand, RunChoice, RunMenu, RunSection,
    Scan, Settings, StartPlan, TestGroup, TestName, TestReader, TestSearch, TestSearchBy, TestSearchNeeds, is_one_program, save_text, saved_text, unknown_section,
};
use serde_json::{Value, json};

use crate::diagnostics::parse_diagnostic;
use crate::js_debug;
use crate::package::Package;
use crate::test_files;
use crate::test_runner::TestRunner;
use crate::typescript;

const SCRIPT: &str = "Script";

/// What the chosen script is saved under.
const SCRIPT_KEY: &str = "script";

/// The script `Build` runs.
const BUILD_SCRIPT: &str = "build";

/// The scripts F5 runs when none was chosen, best first: what starts the app for development.
const PREFERRED_SCRIPTS: [&str; 4] = ["dev", "start", "serve", "watch"];

/// The folder of installed packages, which the explorer and the watcher leave out.
const NODE_MODULES: &str = "node_modules";

pub struct NodeProject {
    folder: ProjectFolder,
    package: Package,
    /// The script the user chose for F5; it may since have left `package.json`.
    script: Option<String>,
}

impl NodeProject {
    /// The package in the folder `path`.
    pub fn open(path: &Path) -> anyhow::Result<Self> {
        let folder = ProjectFolder::open(path)?;
        let package = Package::read(&folder.dir)?;
        Ok(Self { folder, package, script: None })
    }

    /// The script F5 runs: the chosen one while `package.json` still has it, else the preferred one.
    fn script(&self) -> Option<&str> {
        let chosen = self.script.as_deref().filter(|script| self.package.script(script).is_some());
        let preferred = || PREFERRED_SCRIPTS.into_iter().find(|script| self.package.script(script).is_some());
        let first = || self.package.scripts.first().map(|(name, _)| name.as_str());
        chosen.or_else(preferred).or_else(first)
    }

    /// The command that runs `script`.
    fn run_command(&self, script: &str) -> CommandLine {
        CommandLine::new(self.package.manager.program(), vec!["run".into(), script.into()])
    }

    /// Whether the package lists dependencies that are not installed.
    fn needs_install(&self) -> bool {
        self.package.has_dependencies && !self.folder.dir.join(NODE_MODULES).is_dir()
    }

    /// What installs the dependencies before the tests, when they are missing.
    fn install_first(&self) -> String {
        format!("{} install && ", self.package.manager.name())
    }

    /// What `command` runs its tests with: a runner it names itself, or its `test` script does.
    fn test_runner(&self, command: &str) -> Option<TestRunner> {
        TestRunner::of(command).or_else(|| TestRunner::of(self.package.test_script()?))
    }

    /// `command` without installing first, and the runner it starts, when it is the `test`
    /// script alone, whose runner its arguments reach.
    fn plain_test_command<'a>(&self, command: &'a str) -> Option<(&'a str, TestRunner)> {
        let command = command.strip_prefix(&self.install_first()).unwrap_or(command);
        let script = self.package.test_script().filter(|script| is_one_program(script))?;
        let runner = TestRunner::of(script)?;
        let is_plain = command.starts_with(&self.package.manager.test_command("")) && is_one_program(command) && runner.takes_args_after(script);
        is_plain.then_some((command, runner))
    }

    /// A look for the files of Node.js's own runner, which lists no tests.
    fn file_search(&self) -> TestSearch {
        let (dir, installed) = (self.folder.dir.clone(), self.folder.dir.join(NODE_MODULES));
        TestSearch { needs: TestSearchNeeds::Nothing, by: TestSearchBy::Look(Box::new(move || test_files::find(&dir, installed))) }
    }

    /// What the tests in no suite are in, where the files are not named.
    fn tests_root(&self) -> &str {
        self.package.name.as_deref().unwrap_or(&self.folder.name)
    }

    fn app(&self, script: &str) -> App {
        let (dir, manager, name) = (self.folder.dir.clone(), self.package.manager, script.to_string());
        App {
            name: script.to_string(),
            dir: self.folder.dir.clone(),
            run: self.run_command(script),
            browser_url: None,
            debug: DebugSetup::new(js_debug::find_js_debug, "Downloading the JavaScript debugger, only this once...", move || js_debug::launch(&dir, manager, &name)),
        }
    }
}

impl ProjectModel for NodeProject {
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
        "Package"
    }

    fn explorer_title(&self) -> &'static str {
        "Explorer"
    }

    /// Everything but `.git`, `node_modules` and what git ignores.
    fn scanner(&self) -> Box<dyn FnOnce() -> Scan + Send> {
        let dir = self.folder.dir.clone();
        Box::new(move || Scan::of_folder(&dir, vec![dir.join(NODE_MODULES)]))
    }

    fn ignored_dir_names(&self) -> &'static [&'static str] {
        &[NODE_MODULES]
    }

    /// `package.json` may have new scripts.
    fn refresh(&mut self, _changed: &[PathBuf]) -> Option<Refresh> {
        let dir = self.folder.dir.clone();
        Some(Box::new(move || Box::new(Package::read(&dir))))
    }

    /// While `package.json` is half edited, the old scripts stay.
    fn take_refresh(&mut self, found: Box<dyn Any + Send>) {
        if let Ok(read) = found.downcast::<anyhow::Result<Package>>()
            && let Ok(package) = *read
        {
            self.package = package;
        }
    }

    fn restore(&mut self, saved: &Settings) {
        self.script = saved_text(saved, SCRIPT_KEY).map(str::to_string);
    }

    fn save(&self, settings: &mut Settings) {
        save_text(settings, SCRIPT_KEY, self.script.as_deref());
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
            sections: vec![RunSection::single(SCRIPT, choices)],
        })
    }

    fn select(&mut self, choices: &[(String, String)]) -> anyhow::Result<()> {
        let mut script = None;
        for (section, choice) in choices {
            if !section.eq_ignore_ascii_case(SCRIPT) {
                return Err(unknown_section(section, &[SCRIPT]));
            }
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
        let build = self.needs_install().then(|| BuildPlan { command: CommandLine::new(self.package.manager.program(), vec!["install".into()]), dir: self.folder.dir.clone() });
        Ok(StartPlan { build, apps: vec![self.app(script)] })
    }

    /// The `build` script; the whole package is the only scope.
    fn build_plan(&self, _scope: &BuildScope, _rebuild: bool) -> anyhow::Result<BuildPlan> {
        anyhow::ensure!(self.package.script(BUILD_SCRIPT).is_some(), "package.json has no '{BUILD_SCRIPT}' script");
        Ok(BuildPlan { command: self.run_command(BUILD_SCRIPT), dir: self.folder.dir.clone() })
    }

    /// The `test` script, told to name each test when what it ends with takes that, after
    /// installing the dependencies when they are missing.
    fn test_commands(&self) -> Vec<String> {
        let Some(script) = self.package.test_script() else {
            return Vec::new();
        };
        let runner = TestRunner::of(script).filter(|_| is_one_program(script));
        let command = self.package.manager.test_command(runner.map_or("", TestRunner::naming_args));
        vec![match self.needs_install() {
            true => format!("{}{command}", self.install_first()),
            false => command,
        }]
    }

    /// Without the install the sender's project needed, with the one the copy does.
    fn test_command_on_a_copy(&self, command: &str) -> String {
        let command = command.strip_prefix(&self.install_first()).unwrap_or(command);
        match self.needs_install() {
            true => format!("{}{command}", self.install_first()),
            false => command.to_string(),
        }
    }

    fn test_reader(&self, command: &str) -> Option<Box<dyn TestReader>> {
        Some(self.test_runner(command)?.reader(command, self.tests_root()))
    }

    fn command_for_tests(&self, command: &str, tests: &[TestName]) -> Option<String> {
        let (command, runner) = self.plain_test_command(command)?;
        let (command, chosen) = runner.choosing(command, tests, self.tests_root());
        Some(self.package.manager.with_args(&command, &chosen))
    }

    /// The runner of the `test` script lists its tests, when it can and is all the script starts.
    fn test_search(&self) -> Option<TestSearch> {
        let script = self.package.test_script().filter(|script| is_one_program(script))?;
        let runner = TestRunner::of(script)?;
        let Some(list) = runner.list_command(script) else {
            return test_files::are_all_run_by(script).then(|| self.file_search());
        };
        let (needs, first) = match self.needs_install() {
            true => (TestSearchNeeds::Install, self.install_first()),
            false => (TestSearchNeeds::Nothing, String::new()),
        };
        let line = format!("{first}{}", self.package.manager.program_command(&list));
        Some(TestSearch { needs, by: TestSearchBy::Command { line, reader: runner.list_reader(self.tests_root(), &self.folder.dir) } })
    }

    fn command_for_group(&self, command: &str, group: &TestGroup) -> Option<String> {
        let (plain, runner) = self.plain_test_command(command)?;
        if runner.groups_are_files() || group.tests.is_empty() {
            return Some(self.package.manager.with_args(plain, &runner.choosing_file(&group.name)));
        }
        let tests: Vec<TestName> = group.tests.iter().map(|test| TestName { group: group.name.clone(), name: test.clone() }).collect();
        self.command_for_tests(command, &tests)
    }

    fn parse_diagnostic(&self, line: &str) -> Option<Diagnostic> {
        parse_diagnostic(line, &self.folder.dir)
    }

    /// The package's folder: Build, when there is a `build` script.
    fn row_actions(&self, row: &str) -> Vec<RowAction> {
        if row != dir_id(&self.folder.dir) || self.package.script(BUILD_SCRIPT).is_none() {
            return Vec::new();
        }
        vec![RowAction::new("Build", RowCommand::Build(BuildScope::All))]
    }

    fn language_server(&self) -> Option<LanguageServerSpec> {
        Some(LanguageServerSpec {
            name: "TypeScript",
            language_id: typescript::language_id,
            find: typescript::find_typescript,
            install: typescript::ensure_typescript,
            args: &["--lsp", "--stdio"],
            root: self.folder.dir.clone(),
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

#[cfg(test)]
mod tests {
    use std::fs;

    use code_code_core::testing::Scratch;

    use super::*;

    #[test]
    fn a_copy_installs_what_it_lacks_whatever_the_project_had() {
        let scratch = Scratch::new("tests-on-a-copy");
        fs::write(scratch.0.join("package.json"), r#"{ "scripts": { "test": "jest" }, "devDependencies": { "jest": "^30" } }"#).unwrap();
        let copy = NodeProject::open(&scratch.0).unwrap();
        for sent in ["npm test", "npm install && npm test"] {
            assert_eq!(copy.test_command_on_a_copy(sent), "npm install && npm test");
        }
        fs::create_dir(scratch.0.join(NODE_MODULES)).unwrap();
        assert_eq!(copy.test_command_on_a_copy("npm install && npm test"), "npm test");
    }
}
