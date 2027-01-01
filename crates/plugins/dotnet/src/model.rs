//! An open .NET solution as the IDE sees it: its tree, what F5 starts (the
//! startup, each project's launch profile and the configuration), and how it
//! builds, runs and debugs.

use std::collections::HashMap;
use std::path::{Path, PathBuf};

use code_code_core::explorer;
use code_code_core::language_server::LanguageServerSpec;
use code_code_core::paths::same_path;
use code_code_core::plugin::{
    App, BuildPlan, BuildScope, Configuration, DebugSetup, Diagnostic, ProjectModel, RowAction, RowCommand, RunChoice, RunMenu, RunSection, STARTUP_TITLE, Scan,
    Settings, StartPlan, TestName, TestReader, TestSearch, TestSearchBy, TestSearchNeeds, saved_text, unknown_section,
};
use code_code_core::state::{legacy_path_key, path_key};
use serde_json::{Value, json};

use crate::agent_tools::{CREATE_STARTUP_CONFIGURATION, StartupConfiguration};
use crate::diagnostics::parse_diagnostic;
use crate::explorer::{project_of, scan};
use crate::solution::{self, RunProfile, RunTarget, Solution, SolutionFile};
use crate::startup::Startup;
use crate::test_output::{self, DotNetListReader, DotNetTestReader, TestPlatform};
use crate::toolchain::{TELEMETRY_OPTOUT, TEST_ENV};
use crate::{netcoredbg, roslyn};

const LAUNCH_PROFILE: &str = "Launch profile";

pub struct DotNetProject {
    solution: Solution,
    configuration: String,
    startup: Option<Startup>,
    /// The launchSettings profile chosen per project, by the project's [`path_key`].
    run_profiles: HashMap<String, String>,
    test_platform: TestPlatform,
}

impl DotNetProject {
    pub fn open(path: &Path) -> anyhow::Result<Self> {
        let solution = Solution::open(path)?;
        let configuration = solution.configurations.first().cloned().unwrap_or_else(|| "Debug".into());
        let startup = Startup::restore(None, &solution);
        let test_platform = TestPlatform::of(&solution.dir);
        Ok(Self { solution, configuration, startup, run_profiles: HashMap::new(), test_platform })
    }

    /// The solution's projects F5 starts.
    fn startup_projects(&self) -> Vec<usize> {
        let solution = &self.solution;
        match &self.startup {
            Some(Startup::Project(ix)) => vec![*ix],
            Some(Startup::Profile(name)) => solution
                .launch_profiles
                .iter()
                .find(|l| &l.name == name)
                .map(|l| l.projects.iter().filter_map(|p| solution.project_by_path(p)).collect())
                .unwrap_or_default(),
            None => Vec::new(),
        }
    }

    fn startup_label(&self) -> String {
        match &self.startup {
            Some(Startup::Profile(name)) => name.clone(),
            Some(Startup::Project(ix)) => self.solution.projects[*ix].name.clone(),
            None => "<No startup project>".into(),
        }
    }

    /// The name of the solution's file, in the folder commands run in.
    fn file_name(&self) -> String {
        self.solution.path.file_name().unwrap_or_default().to_string_lossy().into_owned()
    }

    /// The launchSettings profile the solution's project `ix` starts with: the one
    /// chosen here, else the one Visual Studio used last, else the first.
    fn run_profile_for(&self, ix: usize) -> Option<String> {
        let project = &self.solution.projects[ix];
        self.run_profiles
            .get(&path_key(&project.path))
            .or_else(|| self.run_profiles.get(&legacy_path_key(&project.path)))
            .cloned()
            .or_else(|| project.active_profile.clone())
            .filter(|p| project.profiles.iter().any(|r| &r.name == p))
            .or_else(|| project.profiles.first().map(|p| p.name.clone()))
    }

    /// The single startup project with several launch profiles, whose profile the run menu chooses.
    fn profiled_startup(&self) -> Option<usize> {
        match self.startup {
            Some(Startup::Project(ix)) if self.solution.projects[ix].profiles.len() > 1 => Some(ix),
            _ => None,
        }
    }

    /// The `launchSettings.json` profile `target` starts with.
    fn launch_settings(&self, target: &RunTarget) -> Option<&RunProfile> {
        let ix = self.solution.project_by_path(&target.project)?;
        let name = target.profile.as_ref()?;
        self.solution.projects[ix].profiles.iter().find(|p| &p.name == name)
    }

    /// The startup `choice` names: a choice id, a launch profile's name, or a runnable
    /// project's name or path.
    fn startup_named(&self, choice: &str) -> anyhow::Result<Startup> {
        let solution = &self.solution;
        if let Some(startup) = Startup::from_choice_id(choice, solution) {
            return Ok(startup);
        }
        match solution.launch_profiles.iter().find(|profile| profile.name.eq_ignore_ascii_case(choice)) {
            Some(profile) => Ok(Startup::Profile(profile.name.clone())),
            None => Ok(Startup::Project(solution.startable_project_named(choice)?)),
        }
    }

    /// The launch profile `choice` names, of the single startup project of `startup`,
    /// with the key it is saved under.
    fn launch_profile_named(&self, startup: Option<&Startup>, choice: &str) -> anyhow::Result<(String, String)> {
        let Some(Startup::Project(ix)) = startup else {
            anyhow::bail!("Launch profiles belong to a single startup project, and none is selected");
        };
        let project = &self.solution.projects[*ix];
        let profile = project.profiles.iter().find(|p| p.name.eq_ignore_ascii_case(choice)).ok_or_else(|| {
            let names: Vec<&str> = project.profiles.iter().map(|p| p.name.as_str()).collect();
            anyhow::anyhow!("Unknown launch profile '{choice}' of {} (have: {})", project.name, names.join(", "))
        })?;
        Ok((path_key(&project.path), profile.name.clone()))
    }

    fn configuration_named(&self, choice: &str) -> anyhow::Result<String> {
        let configurations = &self.solution.configurations;
        configurations
            .iter()
            .find(|configuration| configuration.eq_ignore_ascii_case(choice))
            .cloned()
            .ok_or_else(|| anyhow::anyhow!("Unknown configuration '{choice}' (have: {})", configurations.join(", ")))
    }

    /// The app F5 starts for the solution's project `ix`.
    fn app(&self, ix: usize) -> App {
        let target = RunTarget::new(&self.solution.projects[ix], self.run_profile_for(ix));
        let profile = self.launch_settings(&target).cloned();
        let configuration = self.configuration.clone();
        App {
            name: target.name.clone(),
            dir: target.dir.clone(),
            run: solution::run_command(&target, &self.configuration),
            browser_url: profile.as_ref().and_then(RunProfile::browser_url),
            debug: DebugSetup::new(netcoredbg::find_netcoredbg, "Downloading the debugger (netcoredbg), only this once...", move || {
                netcoredbg::launch(&target, profile.as_ref(), &configuration)
            }),
        }
    }

    fn create_startup_configuration(&mut self, args: &Value, unsaved: &[PathBuf]) -> anyhow::Result<Value> {
        let request = StartupConfiguration::parse(args)?;
        let [shared, _] = solution::launch_files(&self.solution.path);
        anyhow::ensure!(!unsaved.iter().any(|path| same_path(path, &shared)), "Save the open {} before adding a startup configuration", shared.display());
        let file = self.solution.create_startup_configuration(&request.name, &request.projects)?;
        if request.select {
            self.startup = Some(Startup::Profile(request.name.clone()));
        }
        Ok(json!({ "created": request.name, "launch_file": file }))
    }
}

impl ProjectModel for DotNetProject {
    fn path(&self) -> &Path {
        &self.solution.path
    }

    fn dir(&self) -> &Path {
        &self.solution.dir
    }

    fn name(&self) -> &str {
        &self.solution.name
    }

    fn noun(&self) -> &'static str {
        "Solution"
    }

    fn explorer_title(&self) -> &'static str {
        "Solution Explorer"
    }

    fn scanner(&self) -> Box<dyn FnOnce() -> Scan + Send> {
        let snapshot = self.solution.clone();
        Box::new(move || Scan { root: scan(&snapshot), ignored: Vec::new(), ignored_files: Default::default() })
    }

    /// The projects' folders, which may be outside the solution's.
    fn watch_roots(&self) -> Vec<PathBuf> {
        self.solution.projects.iter().map(|p| p.dir.clone()).collect()
    }

    fn ignored_dir_names(&self) -> &'static [&'static str] {
        &["bin", "obj", ".vs", "node_modules"]
    }

    fn restore(&mut self, saved: &Settings) {
        let solution = &self.solution;
        let text = |key: &str| saved_text(saved, key);
        if let Some(configuration) = text("configuration").filter(|c| solution.configurations.iter().any(|known| known == c)) {
            self.configuration = configuration.to_string();
        }
        self.startup = Startup::restore(text("startup"), solution);
        if let Some(Value::Object(profiles)) = saved.get("run_profiles") {
            self.run_profiles = profiles.iter().filter_map(|(project, profile)| Some((project.clone(), profile.as_str()?.to_string()))).collect();
        }
    }

    fn save(&self, settings: &mut Settings) {
        settings.insert("configuration".into(), json!(self.configuration));
        settings.insert("startup".into(), json!(self.startup.as_ref().map(|s| s.to_saved(&self.solution))));
        settings.insert("run_profiles".into(), json!(self.run_profiles));
    }

    fn run_menu(&self) -> Option<RunMenu> {
        let solution = &self.solution;
        let choice = |id: String, label: &str, checked: bool| RunChoice { id, label: label.to_string(), checked };
        let startup_choice = |startup: Startup, label: &str| choice(startup.choice_id(), label, self.startup.as_ref() == Some(&startup));
        let profiles: Vec<RunChoice> = solution.launch_profiles.iter().map(|profile| startup_choice(Startup::Profile(profile.name.clone()), &profile.name)).collect();
        let mut projects: Vec<_> = solution.startable_projects().collect();
        projects.sort_by_key(|(_, p)| p.name.to_lowercase());
        let projects: Vec<RunChoice> = projects.into_iter().map(|(ix, project)| startup_choice(Startup::Project(ix), &project.name)).collect();
        let mut sections = vec![RunSection::grouped(STARTUP_TITLE, [profiles, projects])];
        let launch = self.profiled_startup().map(|ix| (ix, self.run_profile_for(ix).unwrap_or_default()));
        if let Some((ix, current)) = &launch {
            let profiles = solution.projects[*ix].profiles.iter().map(|p| choice(p.name.clone(), &p.name, &p.name == current)).collect();
            sections.push(RunSection::single(LAUNCH_PROFILE, profiles));
        }
        let configurations = solution.configurations.iter().map(|c| choice(c.clone(), c, *c == self.configuration)).collect();
        sections.push(RunSection::single(Configuration::TITLE, configurations));
        let detail = match launch {
            Some((_, profile)) => format!("{profile} · {}", self.configuration),
            None => self.configuration.clone(),
        };
        Some(RunMenu { label: self.startup_label(), detail, sections })
    }

    /// The startup first, as its launch profile depends on it.
    fn select(&mut self, choices: &[(String, String)]) -> anyhow::Result<()> {
        let chosen = |title: &str| choices.iter().find(|(section, _)| section.eq_ignore_ascii_case(title)).map(|(_, choice)| choice.as_str());
        let titles = [STARTUP_TITLE, LAUNCH_PROFILE, Configuration::TITLE];
        if let Some((section, _)) = choices.iter().find(|(section, _)| !titles.iter().any(|t| section.eq_ignore_ascii_case(t))) {
            return Err(unknown_section(section, &titles));
        }
        let startup = chosen(STARTUP_TITLE).map(|choice| self.startup_named(choice)).transpose()?;
        let launch_profile =
            chosen(LAUNCH_PROFILE).map(|choice| self.launch_profile_named(startup.as_ref().or(self.startup.as_ref()), choice)).transpose()?;
        let configuration = chosen(Configuration::TITLE).map(|choice| self.configuration_named(choice)).transpose()?;
        if let Some(startup) = startup {
            self.startup = Some(startup);
        }
        if let Some((project, profile)) = launch_profile {
            self.run_profiles.insert(project, profile);
        }
        if let Some(configuration) = configuration {
            self.configuration = configuration;
        }
        Ok(())
    }

    fn start_plan(&self) -> anyhow::Result<StartPlan> {
        let projects = self.startup_projects();
        anyhow::ensure!(!projects.is_empty(), "Select a startup project first.");
        let paths: Vec<PathBuf> = projects.iter().map(|&ix| self.solution.projects[ix].path.clone()).collect();
        let command = solution::build_command(&self.solution, &paths, &self.configuration, false)?;
        Ok(StartPlan { build: Some(BuildPlan { command, dir: self.solution.dir.clone() }), apps: projects.into_iter().map(|ix| self.app(ix)).collect() })
    }

    fn build_plan(&self, scope: &BuildScope, rebuild: bool) -> anyhow::Result<BuildPlan> {
        let paths: Vec<PathBuf> = match scope {
            BuildScope::All => Vec::new(),
            BuildScope::Startup => self.startup_projects().iter().map(|&ix| self.solution.projects[ix].path.clone()).collect(),
            BuildScope::Row(row) => {
                let ix = project_of(row).filter(|ix| *ix < self.solution.projects.len()).ok_or_else(|| anyhow::anyhow!("{row} is no project of the solution"))?;
                vec![self.solution.projects[ix].path.clone()]
            }
        };
        let command = solution::build_command(&self.solution, &paths, &self.configuration, rebuild)?;
        Ok(BuildPlan { command, dir: self.solution.dir.clone() })
    }

    /// All the tests of the solution, in the configuration F5 builds.
    fn test_commands(&self) -> Vec<String> {
        vec![self.test_platform.command(&self.file_name(), &self.configuration)]
    }

    fn test_reader(&self, command: &str) -> Option<Box<dyn TestReader>> {
        command.contains("dotnet test").then(|| Box::new(DotNetTestReader::default()) as Box<dyn TestReader>)
    }

    fn test_env(&self) -> &'static [(&'static str, &'static str)] {
        &TEST_ENV
    }

    fn command_for_tests(&self, command: &str, tests: &[TestName]) -> Option<String> {
        test_output::command_for(command, tests)
    }

    fn test_search(&self) -> Option<TestSearch> {
        let line = self.test_platform.list_command(&self.file_name(), &self.configuration);
        Some(TestSearch { needs: TestSearchNeeds::Build, by: TestSearchBy::Command { line, reader: Box::new(DotNetListReader::default()) } })
    }

    fn parse_diagnostic(&self, line: &str) -> Option<Diagnostic> {
        parse_diagnostic(line)
    }

    fn terminal_env(&self) -> &'static [(&'static str, &'static str)] {
        &[TELEMETRY_OPTOUT]
    }

    fn emphasized_rows(&self) -> Vec<String> {
        self.startup_projects().iter().map(|ix| explorer::project_id(&ix.to_string())).collect()
    }

    fn row_actions(&self, row: &str) -> Vec<RowAction> {
        match explorer::kind_of(row) {
            explorer::NodeKind::Project => {
                let Some(ix) = project_of(row).filter(|ix| *ix < self.solution.projects.len()) else {
                    return Vec::new();
                };
                vec![
                    RowAction::new("Set as Startup Project", RowCommand::Select { section: STARTUP_TITLE.into(), choice: Startup::Project(ix).choice_id() }),
                    RowAction::new("Build", RowCommand::Build(BuildScope::Row(row.to_string()))),
                    RowAction::new("Edit Project File", RowCommand::OpenFile(self.solution.projects[ix].path.clone())),
                ]
            }
            explorer::NodeKind::Root => vec![RowAction::new("Build Solution", RowCommand::Build(BuildScope::All))],
            _ => Vec::new(),
        }
    }

    fn file_of_row(&self, row: &str) -> Option<PathBuf> {
        match explorer::kind_of(row) {
            explorer::NodeKind::Project => project_of(row).and_then(|ix| self.solution.projects.get(ix)).map(|p| p.path.clone()),
            explorer::NodeKind::Root => Some(self.solution.path.clone()),
            _ => None,
        }
    }

    fn folder_of_row(&self, row: &str) -> Option<PathBuf> {
        project_of(row).and_then(|ix| self.solution.projects.get(ix)).map(|p| p.dir.clone())
    }

    /// Roslyn, opened on the solution (or the single project).
    fn language_server(&self) -> Option<LanguageServerSpec> {
        let path = &self.solution.path;
        let uri = code_code_core::language_server::uri_from_path(path).ok()?;
        let open = match self.solution.file {
            SolutionFile::Sln | SolutionFile::Slnx => ("solution/open", json!({ "solution": uri.as_str() })),
            SolutionFile::Project => ("project/open", json!({ "projects": [uri.as_str()] })),
        };
        Some(LanguageServerSpec {
            name: "C#",
            language_id: roslyn::language_id,
            find: roslyn::find_roslyn,
            install: roslyn::ensure_roslyn,
            args: &["--stdio", "--logLevel", "Warning", "--telemetryLevel", "off"],
            root: path.parent().unwrap_or(path).to_path_buf(),
            open: vec![open],
            loaded: Some(roslyn::PROJECTS_LOADED),
        })
    }

    fn agent_status(&self) -> Value {
        let solution = &self.solution;
        json!({
            "solution": solution.path,
            "startup_projects": self.startup_projects().iter().map(|&ix| solution.projects[ix].name.clone()).collect::<Vec<_>>(),
            "project_details": solution.startable_projects().map(|(_, project)| json!({ "name": project.name, "path": project.path })).collect::<Vec<_>>(),
            "launch_profile_details": solution.launch_profiles.iter().map(|profile| json!({ "name": profile.name, "projects": profile.projects })).collect::<Vec<_>>(),
        })
    }

    fn agent_tool_paths(&self, name: &str, _args: &Value) -> anyhow::Result<Vec<PathBuf>> {
        match name {
            CREATE_STARTUP_CONFIGURATION => Ok(solution::launch_files(&self.solution.path).into()),
            _ => Ok(Vec::new()),
        }
    }

    fn call_agent_tool(&mut self, name: &str, args: &Value, unsaved: &[PathBuf]) -> anyhow::Result<Value> {
        match name {
            CREATE_STARTUP_CONFIGURATION => self.create_startup_configuration(args, unsaved),
            _ => anyhow::bail!("{} has no tool {name}", self.solution.name),
        }
    }
}
