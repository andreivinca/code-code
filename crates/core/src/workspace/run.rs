//! Build and run: what F5 starts, the build that comes first, the apps that
//! follow it, and stopping them.

use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::time::Duration;

use super::Workspace;
use crate::dotnet::{self, Diagnostic, RunProfile, RunTarget, Solution};
use crate::events::Event;
use crate::project::Project;
use crate::runtime;
use crate::terminal::{Exit, Terminal, TerminalKind};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RunState {
    Idle,
    Building,
    Running,
}

impl RunState {
    pub fn as_str(self) -> &'static str {
        match self {
            RunState::Idle => "idle",
            RunState::Building => "building",
            RunState::Running => "running",
        }
    }
}

/// What F5 is doing in a workspace, and how its last build went.
pub(super) struct RunSession {
    pub(super) state: RunState,
    /// The apps to start once the build under way succeeds.
    pub(super) pending: Option<Vec<RunTarget>>,
    /// Whether the apps start under the debugger (F5) or without it (Ctrl+F5).
    pub(super) debug: bool,
    pub(super) errors: usize,
    pub(super) warnings: usize,
}

impl Default for RunSession {
    fn default() -> Self {
        Self { state: RunState::Idle, pending: None, debug: false, errors: 0, warnings: 0 }
    }
}

/// What F5 starts: a `.slnLaunch` profile or a single project.
#[derive(Clone, Debug, PartialEq)]
pub enum Startup {
    Profile(String),
    Project(usize),
}

impl Startup {
    /// Marks a saved startup that is a project's path rather than a profile's name.
    const PROJECT_PREFIX: &'static str = "project:";

    /// The startup as the state file keeps it.
    pub(super) fn to_saved(&self, solution: &Solution) -> String {
        match self {
            Startup::Profile(name) => name.clone(),
            Startup::Project(ix) => format!("{}{}", Self::PROJECT_PREFIX, solution.projects[*ix].path.display()),
        }
    }

    /// The startup a state file names, if the solution still has it.
    fn from_saved(saved: String, solution: &Solution) -> Option<Self> {
        match saved.strip_prefix(Self::PROJECT_PREFIX) {
            Some(p) => solution.project_by_path(Path::new(p)).map(Startup::Project),
            None => solution.launch_profiles.iter().any(|l| l.name == saved).then_some(Startup::Profile(saved)),
        }
    }

    /// The startup to begin with: the saved one, else the first launch profile,
    /// else the first project that can start.
    pub(super) fn restore(saved: Option<String>, solution: &Solution) -> Option<Self> {
        saved
            .and_then(|s| Self::from_saved(s, solution))
            .or_else(|| solution.launch_profiles.first().map(|l| Startup::Profile(l.name.clone())))
            .or_else(|| solution.startable_projects().next().map(|(i, _)| Startup::Project(i)))
    }
}

/// What a build covers.
#[derive(Clone, Copy)]
pub enum BuildScope {
    Solution,
    /// The projects F5 would start (the whole solution when there are none).
    StartupProjects,
    /// One project, by its index in the solution.
    Project(usize),
}

/// How the last build went.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BuildState {
    /// There has been no build, or its tab was closed.
    None,
    InProgress,
    Succeeded,
    Failed,
    Stopped,
}

/// The outcome of the last build, and the apps that run.
pub struct BuildReport {
    pub build: BuildState,
    /// Errors first.
    pub diagnostics: Vec<Diagnostic>,
    /// The titles of the app terminals still running.
    pub running_apps: Vec<String>,
}

/// The errors and warnings in a build terminal's output, errors first. MSBuild
/// prints them again in its summary, so equal lines count once.
pub(super) fn build_diagnostics(build: &Terminal) -> Vec<Diagnostic> {
    let mut seen = HashSet::new();
    let mut found: Vec<Diagnostic> =
        build.text_lines().into_iter().filter(|l| seen.insert(l.clone())).filter_map(|l| dotnet::parse_diagnostic(&l)).collect();
    found.sort_by_key(|d| !d.is_error);
    found
}

impl Workspace {
    pub fn run_state(&self) -> RunState {
        self.run.state
    }

    pub fn configuration(&self) -> &str {
        &self.configuration
    }

    /// What F5 starts, when anything is chosen.
    pub fn startup(&self) -> Option<&Startup> {
        self.startup.as_ref()
    }

    /// Errors and warnings of the last build.
    pub fn last_build_counts(&self) -> (usize, usize) {
        (self.run.errors, self.run.warnings)
    }

    /// The solution to build, when nothing builds or runs yet.
    fn ensure_idle(&self) -> anyhow::Result<Rc<Solution>> {
        let solution = self.solution().cloned().ok_or_else(|| anyhow::anyhow!("Build, run and debug need a .NET solution, and none is open"))?;
        anyhow::ensure!(self.run.state == RunState::Idle, "The project is already {}; stop it first", self.run.state.as_str());
        Ok(solution)
    }

    fn ensure_started(&self) -> anyhow::Result<()> {
        anyhow::ensure!(self.run.state == RunState::Building, "{}", self.status);
        Ok(())
    }

    /// Validate both choices before changing the current selection.
    pub fn configure_startup(&mut self, startup: Option<&str>, configuration: Option<&str>) -> anyhow::Result<()> {
        if startup.is_none() && configuration.is_none() {
            return Ok(());
        }
        let solution = self.solution().cloned().ok_or_else(|| anyhow::anyhow!("Build, run and debug need a .NET solution, and none is open"))?;
        let startup = startup.map(|name| {
            if let Some(profile) = solution.launch_profiles.iter().find(|profile| profile.name.eq_ignore_ascii_case(name)) {
                Ok(Startup::Profile(profile.name.clone()))
            } else {
                solution.startable_project_named(name).map(Startup::Project)
            }
        }).transpose()?;
        let configuration = configuration.map(|name| {
            solution.configurations.iter().find(|configuration| configuration.eq_ignore_ascii_case(name)).cloned()
                .ok_or_else(|| anyhow::anyhow!("Unknown configuration '{name}' (have: {})", solution.configurations.join(", ")))
        }).transpose()?;
        if let Some(startup) = startup {
            self.startup = Some(startup);
        }
        if let Some(configuration) = configuration {
            self.configuration = configuration;
        }
        self.persist();
        self.changed();
        Ok(())
    }

    /// Create a persisted startup profile and optionally select it in the toolbar.
    pub fn create_startup_configuration(&mut self, name: &str, projects: &[String], select: bool) -> anyhow::Result<PathBuf> {
        let Some(Project::DotNet(solution)) = &mut self.project else {
            anyhow::bail!("Startup configurations need a .NET solution");
        };
        let [shared, _] = dotnet::launch_files(&solution.path);
        anyhow::ensure!(
            !self.docs.iter().any(|doc| doc.is_dirty() && crate::paths::same_path(&doc.path, &shared)),
            "Save the open {} before adding a startup configuration", shared.display()
        );
        let file = Rc::make_mut(solution).create_startup_configuration(name, projects)?;
        if select {
            self.set_startup(Startup::Profile(name.trim().to_string()));
        }
        self.changed();
        Ok(file)
    }

    pub fn set_configuration(&mut self, configuration: String) {
        self.configuration = configuration;
        self.persist();
        self.changed();
    }

    pub fn set_startup(&mut self, startup: Startup) {
        self.startup = Some(startup);
        self.persist();
        self.changed();
    }

    /// Choose the launchSettings profile of the solution's project `ix`.
    pub fn set_run_profile(&mut self, ix: usize, profile: String) {
        let Some(solution) = self.solution() else { return };
        {
            let mut state = self.state.borrow_mut();
            state.solution_mut(&solution.path).set_run_profile(&solution.projects[ix].path, profile);
            state.save();
        }
        self.changed();
    }

    /// The solution's projects F5 starts.
    pub fn startup_projects(&self) -> Vec<usize> {
        let Some(solution) = self.solution() else { return Vec::new() };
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

    pub fn startup_label(&self) -> String {
        let Some(solution) = self.solution() else { return "Startup".into() };
        match &self.startup {
            Some(Startup::Profile(name)) => name.clone(),
            Some(Startup::Project(ix)) => solution.projects[*ix].name.clone(),
            None => "<No startup project>".into(),
        }
    }

    /// The launchSettings profile the solution's project `ix` starts with.
    pub fn run_profile_for(&self, ix: usize) -> Option<String> {
        let solution = self.solution()?;
        let project = &solution.projects[ix];
        let chosen = self.state.borrow().solution(&solution.path).and_then(|s| s.run_profile(&project.path).cloned());
        chosen
            .or_else(|| project.active_profile.clone())
            .filter(|p| project.profiles.iter().any(|r| &r.name == p))
            .or_else(|| project.profiles.first().map(|p| p.name.clone()))
    }

    /// F5 (under the debugger) or Ctrl+F5: build the startup projects, then start them.
    pub fn start(&mut self, debug: bool) -> anyhow::Result<()> {
        let solution = self.ensure_idle()?;
        let projects = self.startup_projects();
        if projects.is_empty() {
            self.set_status("Select a startup project first.");
            return self.ensure_started();
        }
        self.save_all();
        let targets: Vec<RunTarget> = projects.iter().map(|&ix| RunTarget::new(&solution.projects[ix], self.run_profile_for(ix))).collect();
        self.run.pending = Some(targets);
        self.run.debug = debug;
        let paths: Vec<PathBuf> = projects.iter().map(|&ix| solution.projects[ix].path.clone()).collect();
        self.begin_build(&solution, &paths, false);
        self.ensure_started()
    }

    pub fn build(&mut self, scope: BuildScope, rebuild: bool) -> anyhow::Result<()> {
        let solution = self.ensure_idle()?;
        self.save_all();
        self.run.pending = None;
        let paths: Vec<PathBuf> = match scope {
            BuildScope::Solution => Vec::new(),
            BuildScope::StartupProjects => self.startup_projects().iter().map(|&ix| solution.projects[ix].path.clone()).collect(),
            BuildScope::Project(ix) => vec![solution.projects[ix].path.clone()],
        };
        self.begin_build(&solution, &paths, rebuild);
        self.ensure_started()
    }

    fn begin_build(&mut self, solution: &Solution, paths: &[PathBuf], rebuild: bool) {
        let command = match dotnet::build_command(solution, paths, &self.configuration, rebuild) {
            Ok(c) => c,
            Err(e) => {
                self.set_status(format!("Could not prepare build: {e:#}"));
                return;
            }
        };
        self.remove_managed_terminals();
        self.run.state = RunState::Building;
        self.run.errors = 0;
        self.run.warnings = 0;
        self.status = "Build started...".into();
        self.show_terminal = true;
        let title = if rebuild { "Rebuild" } else { "Build" };
        if self.add_terminal(TerminalKind::Build, title, Some(command), solution.dir.clone()).is_none() {
            self.run.state = RunState::Idle;
        }
        self.changed();
    }

    pub fn stop(&mut self) {
        self.run.pending = None;
        self.end_debugging();
        for terminal in self.terminals.iter_mut() {
            if terminal.kind != TerminalKind::Shell {
                terminal.kill();
            }
        }
        self.run.state = RunState::Idle;
        self.status = "Stopped".into();
        self.changed();
    }

    pub fn restart(&mut self) {
        self.stop();
        let _ = self.start(self.run.debug);
    }

    /// The outcome of the last build.
    pub fn build_report(&self) -> BuildReport {
        let build = self.build_terminal();
        let diagnostics = build.map(build_diagnostics).unwrap_or_default();
        let state = match build.map(Terminal::exit) {
            None => BuildState::None,
            Some(None) => BuildState::InProgress,
            Some(Some(Exit::Code(0))) => BuildState::Succeeded,
            Some(Some(Exit::Code(_))) => BuildState::Failed,
            Some(Some(Exit::Killed)) => BuildState::Stopped,
        };
        let running_apps = self
            .terminals
            .iter()
            .filter(|t| matches!(t.kind, TerminalKind::Run(_)) && t.is_running())
            .map(|t| t.title.clone())
            .collect();
        BuildReport { build: state, diagnostics, running_apps }
    }

    /// The build ended with `diagnostics` in its output: count them, then start the
    /// apps that waited for it.
    pub(super) fn on_build_exited(&mut self, diagnostics: Vec<Diagnostic>, exit: Exit) {
        self.run.errors = diagnostics.iter().filter(|d| d.is_error).count();
        self.run.warnings = diagnostics.len() - self.run.errors;
        if self.run.state != RunState::Building {
            return;
        }
        match (exit.succeeded(), self.run.pending.take()) {
            (true, Some(targets)) => {
                self.run.state = RunState::Running;
                self.status = "Running".into();
                for target in &targets {
                    if self.run.debug {
                        self.start_debugging(target);
                    } else {
                        let command = dotnet::run_command(target, &self.configuration);
                        if self.add_terminal(TerminalKind::Run(target.name.clone()), &target.name, Some(command), target.dir.clone()).is_none() {
                            continue;
                        }
                    }
                    self.open_browser_when_ready(target);
                }
                // Show the first app, like Visual Studio brings up its console.
                if let Some(ix) = self.terminals.position(|t| matches!(t.kind, TerminalKind::Run(_))) {
                    self.terminals.activate(ix);
                }
            }
            (true, None) => {
                self.run.state = RunState::Idle;
                self.status = "Build succeeded".into();
            }
            (false, _) => {
                self.run.state = RunState::Idle;
                self.status = format!("Build failed: {} error(s), {} warning(s)", self.run.errors, self.run.warnings);
            }
        }
        self.changed();
    }

    /// One of the started apps ended; the run is over when the last one has.
    pub(super) fn on_app_exited(&mut self, name: &str, exit: Exit) {
        if let Some(code) = exit.code().filter(|code| *code != 0) {
            if self.run.state == RunState::Running {
                self.status = format!("{name} exited with code {code}");
            }
        }
        let any_running = self.terminals.iter().any(|t| matches!(t.kind, TerminalKind::Run(_)) && t.is_running());
        if self.run.state == RunState::Running && !any_running {
            self.run.state = RunState::Idle;
            if exit.succeeded() {
                self.status = "Ready".into();
            }
        }
        self.changed();
    }

    /// Ask for the browser once the app accepts connections, if its launch profile asks for it.
    fn open_browser_when_ready(&self, target: &RunTarget) {
        let Some(url) = self.browser_url(target) else { return };
        let Some(address) = host_port(&url) else { return };
        let (this, events) = (self.this.clone(), self.events.clone());
        runtime::spawn(async move {
            for _ in 0..240 {
                let address = address.clone();
                let ready = runtime::background(move || {
                    use std::net::ToSocketAddrs as _;
                    address
                        .to_socket_addrs()
                        .ok()
                        .into_iter()
                        .flatten()
                        .any(|a| std::net::TcpStream::connect_timeout(&a, Duration::from_millis(300)).is_ok())
                })
                .await;
                if ready {
                    events.emit(Event::OpenUrl(url));
                    return;
                }
                runtime::sleep(Duration::from_millis(500)).await;
                let running = this.read_with(|this| this.run.state == RunState::Running).unwrap_or(false);
                if !running {
                    return;
                }
            }
        })
        .detach();
    }

    /// The `launchSettings.json` profile `target` starts with.
    pub(super) fn launch_settings(&self, target: &RunTarget) -> Option<&RunProfile> {
        let solution = self.solution()?;
        let ix = solution.project_by_path(&target.project)?;
        let name = target.profile.as_ref()?;
        solution.projects[ix].profiles.iter().find(|p| &p.name == name)
    }

    /// The URL to open when a web project starts, if its launch profile asks for a browser.
    fn browser_url(&self, target: &RunTarget) -> Option<String> {
        let profile = self.launch_settings(target)?;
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
}

/// `host:port` of a URL, for checking when an app accepts connections.
fn host_port(url: &str) -> Option<String> {
    let (scheme, rest) = url.split_once("://")?;
    let authority = rest.split(['/', '?', '#']).next()?;
    if authority.contains(':') && !authority.ends_with(']') {
        Some(authority.to_string())
    } else {
        Some(format!("{authority}:{}", if scheme == "https" { 443 } else { 80 }))
    }
}
