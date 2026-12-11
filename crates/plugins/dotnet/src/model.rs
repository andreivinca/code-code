//! An open .NET solution as the IDE sees it: its tree, what F5 starts (the
//! startup, each project's launch profile and the configuration), and how it
//! builds, runs and debugs.

use std::collections::HashMap;
use std::path::{Path, PathBuf};

use code_code_core::explorer;
use code_code_core::language_server::LanguageServerSpec;
use code_code_core::paths::{extension, same_path};
use code_code_core::plugin::{
    App, BuildPlan, BuildScope, DebugAdapter, DebugLaunch as AdapterLaunch, DebugSetup, Diagnostic, ProjectModel, RowAction, RowCommand, RunChoice, RunMenu,
    RunSection, Scan, Settings, StartPlan,
};
use code_code_core::state::path_key;
use serde_json::{Value, json};

use crate::explorer::{project_of, scan};
use crate::solution::{self, DebugLaunch, RunProfile, RunTarget, Solution};
use crate::startup::Startup;
use crate::{CREATE_STARTUP_CONFIGURATION, netcoredbg, roslyn};

const STARTUP: &str = "Startup";
const LAUNCH_PROFILE: &str = "Launch profile";
const CONFIGURATION: &str = "Configuration";

/// Run menu choice ids of the Startup section.
const PROFILE_CHOICE: &str = "profile:";
const PROJECT_CHOICE: &str = "project:";

pub struct DotNetProject {
    solution: Solution,
    configuration: String,
    startup: Option<Startup>,
    /// The launchSettings profile chosen per project, by the project's [`path_key`].
    run_profiles: HashMap<String, String>,
}

impl DotNetProject {
    pub fn open(path: &Path) -> anyhow::Result<Self> {
        let solution = Solution::open(path)?;
        let configuration = solution.configurations.first().cloned().unwrap_or_else(|| "Debug".into());
        let startup = Startup::restore(None, &solution);
        Ok(Self { solution, configuration, startup, run_profiles: HashMap::new() })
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

    /// The launchSettings profile the solution's project `ix` starts with: the one
    /// chosen here, else the one Visual Studio used last, else the first.
    fn run_profile_for(&self, ix: usize) -> Option<String> {
        let project = &self.solution.projects[ix];
        self.run_profiles
            .get(&path_key(&project.path))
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
        let by_id = match (choice.strip_prefix(PROFILE_CHOICE), choice.strip_prefix(PROJECT_CHOICE)) {
            (Some(name), _) if solution.launch_profiles.iter().any(|p| p.name == name) => Some(Startup::Profile(name.to_string())),
            (_, Some(ix)) => ix.parse().ok().filter(|ix| *ix < solution.projects.len()).map(Startup::Project),
            _ => None,
        };
        if let Some(startup) = by_id {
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
        let notice = netcoredbg::find_netcoredbg().is_none().then(|| "Downloading the debugger (netcoredbg), only this once...".to_string());
        App {
            name: target.name.clone(),
            dir: target.dir.clone(),
            run: solution::run_command(&target, &self.configuration),
            browser_url: profile.as_ref().and_then(browser_url),
            debug: DebugSetup {
                notice,
                prepare: Box::new(move || {
                    let adapter = netcoredbg::ensure_netcoredbg()?;
                    let launch = DebugLaunch::resolve(&target, profile.as_ref(), &configuration)?;
                    Ok(adapter_launch(adapter, launch))
                }),
            },
        }
    }

    fn create_startup_configuration(&mut self, args: &Value, unsaved: &[PathBuf]) -> anyhow::Result<Value> {
        let name = args.get("name").and_then(Value::as_str).filter(|name| !name.trim().is_empty())
            .ok_or_else(|| anyhow::anyhow!("Give the new startup profile a `name`"))?;
        let projects = args.get("startup_projects").and_then(Value::as_array)
            .ok_or_else(|| anyhow::anyhow!("`startup_projects` must be an array of runnable project names or paths"))?;
        let projects: Vec<String> = projects.iter().map(|value| {
            value.as_str().filter(|name| !name.trim().is_empty()).map(str::to_string)
                .ok_or_else(|| anyhow::anyhow!("Every startup project must be a non-empty name or path"))
        }).collect::<anyhow::Result<_>>()?;
        let [shared, _] = solution::launch_files(&self.solution.path);
        anyhow::ensure!(!unsaved.iter().any(|path| same_path(path, &shared)), "Save the open {} before adding a startup configuration", shared.display());
        let file = self.solution.create_startup_configuration(name, &projects)?;
        if args.get("select").and_then(Value::as_bool).unwrap_or(true) {
            self.startup = Some(Startup::Profile(name.trim().to_string()));
        }
        Ok(json!({ "created": name.trim(), "launch_file": file }))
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
        Box::new(move || Scan { root: scan(&snapshot), ignored: Vec::new() })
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
        let text = |key: &str| saved.get(key).and_then(Value::as_str);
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
        let profiles: Vec<RunChoice> = solution
            .launch_profiles
            .iter()
            .map(|profile| choice(format!("{PROFILE_CHOICE}{}", profile.name), &profile.name, self.startup == Some(Startup::Profile(profile.name.clone()))))
            .collect();
        let mut projects: Vec<_> = solution.startable_projects().collect();
        projects.sort_by_key(|(_, p)| p.name.to_lowercase());
        let projects: Vec<RunChoice> =
            projects.into_iter().map(|(ix, project)| choice(format!("{PROJECT_CHOICE}{ix}"), &project.name, self.startup == Some(Startup::Project(ix)))).collect();
        let mut sections = vec![RunSection { title: STARTUP.into(), groups: [profiles, projects].into_iter().filter(|g| !g.is_empty()).collect() }];
        let launch = self.profiled_startup().map(|ix| (ix, self.run_profile_for(ix).unwrap_or_default()));
        if let Some((ix, current)) = &launch {
            let profiles = solution.projects[*ix].profiles.iter().map(|p| choice(p.name.clone(), &p.name, &p.name == current)).collect();
            sections.push(RunSection { title: LAUNCH_PROFILE.into(), groups: vec![profiles] });
        }
        let configurations = solution.configurations.iter().map(|c| choice(c.clone(), c, *c == self.configuration)).collect();
        sections.push(RunSection { title: CONFIGURATION.into(), groups: vec![configurations] });
        let detail = match launch {
            Some((_, profile)) => format!("{profile} · {}", self.configuration),
            None => self.configuration.clone(),
        };
        Some(RunMenu { label: self.startup_label(), detail, sections })
    }

    /// The startup first, as its launch profile depends on it.
    fn select(&mut self, choices: &[(String, String)]) -> anyhow::Result<()> {
        let chosen = |title: &str| choices.iter().find(|(section, _)| section.eq_ignore_ascii_case(title)).map(|(_, choice)| choice.as_str());
        if let Some((section, _)) = choices.iter().find(|(section, _)| ![STARTUP, LAUNCH_PROFILE, CONFIGURATION].iter().any(|t| section.eq_ignore_ascii_case(t))) {
            anyhow::bail!("Unknown run option '{section}' (have: {STARTUP}, {LAUNCH_PROFILE}, {CONFIGURATION})");
        }
        let startup = chosen(STARTUP).map(|choice| self.startup_named(choice)).transpose()?;
        let launch_profile =
            chosen(LAUNCH_PROFILE).map(|choice| self.launch_profile_named(startup.as_ref().or(self.startup.as_ref()), choice)).transpose()?;
        let configuration = chosen(CONFIGURATION).map(|choice| self.configuration_named(choice)).transpose()?;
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

    fn parse_diagnostic(&self, line: &str) -> Option<Diagnostic> {
        solution::parse_diagnostic(line)
    }

    fn terminal_env(&self) -> &'static [(&'static str, &'static str)] {
        &[("DOTNET_CLI_TELEMETRY_OPTOUT", "1")]
    }

    fn emphasized_rows(&self) -> Vec<String> {
        self.startup_projects().iter().map(|ix| explorer::project_id(&ix.to_string())).collect()
    }

    fn row_actions(&self, row: &str) -> Vec<RowAction> {
        let action = |label: &str, command: RowCommand| RowAction { label: label.into(), command };
        match explorer::kind_of(row) {
            explorer::NodeKind::Project => {
                let Some(ix) = project_of(row).filter(|ix| *ix < self.solution.projects.len()) else { return Vec::new() };
                vec![
                    action("Set as Startup Project", RowCommand::Select { section: STARTUP.into(), choice: format!("{PROJECT_CHOICE}{ix}") }),
                    action("Build", RowCommand::Build(BuildScope::Row(row.to_string()))),
                    action("Edit Project File", RowCommand::OpenFile(self.solution.projects[ix].path.clone())),
                ]
            }
            explorer::NodeKind::Root => vec![action("Build Solution", RowCommand::Build(BuildScope::All))],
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
        let open = match extension(path).as_str() {
            "sln" | "slnx" => ("solution/open", json!({ "solution": uri.as_str() })),
            _ => ("project/open", json!({ "projects": [uri.as_str()] })),
        };
        Some(LanguageServerSpec {
            name: "C#",
            language_id: csharp_id,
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

    fn call_agent_tool(&mut self, name: &str, args: &Value, unsaved: &[PathBuf]) -> anyhow::Result<Value> {
        match name {
            CREATE_STARTUP_CONFIGURATION => self.create_startup_configuration(args, unsaved),
            _ => anyhow::bail!("{} has no tool {name}", self.solution.name),
        }
    }
}

/// The `languageId` of a C# file.
fn csharp_id(path: &Path) -> Option<&'static str> {
    (code_code_core::document::language_for(path) == "csharp").then_some("csharp")
}

/// How netcoredbg launches what MSBuild said: a `coreclr` launch that stops, like
/// Visual Studio, where the app's own code leaves an exception unhandled.
fn adapter_launch(adapter: PathBuf, launch: DebugLaunch) -> AdapterLaunch {
    AdapterLaunch {
        adapter: DebugAdapter::Stdio { program: adapter, args: vec!["--interpreter=vscode".into()] },
        adapter_id: "coreclr".into(),
        launch: json!({
            "program": launch.program,
            "args": launch.args,
            "cwd": launch.cwd,
            "env": launch.env,
            "stopAtEntry": false,
            "justMyCode": true,
        }),
        exception_filters: vec!["user-unhandled".into()],
        skipped_scopes: Vec::new(),
    }
}

/// The URL to open when a web project starts, if its launch profile asks for a browser.
fn browser_url(profile: &RunProfile) -> Option<String> {
    if !profile.launch_browser {
        return None;
    }
    let base = profile
        .application_url
        .as_deref()
        .and_then(|u| u.split(';').next())?
        .trim_end_matches('/')
        .replace("0.0.0.0", "localhost")
        .replace("[::]", "localhost")
        .replace("//*", "//localhost")
        .replace("//+", "//localhost");
    Some(match profile.launch_url.as_deref().filter(|u| !u.is_empty()) {
        Some(path) if path.starts_with("http") => path.to_string(),
        Some(path) => format!("{base}/{}", path.trim_start_matches('/')),
        None => base,
    })
}
