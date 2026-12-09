//! Build and run: what F5 starts, the build that comes first, the apps that
//! follow it, and stopping them.

use std::collections::HashSet;
use std::time::Duration;

use super::Workspace;
use crate::events::Event;
use crate::plugin::{App, BuildPlan, BuildScope, Diagnostic, ProjectModel, RunMenu};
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
    pub(super) pending: Option<Vec<App>>,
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

impl Workspace {
    pub fn run_state(&self) -> RunState {
        self.run.state
    }

    /// What F5 starts and how; `None` when the project cannot be built or run.
    pub fn run_menu(&self) -> Option<RunMenu> {
        self.project.as_ref()?.model().run_menu()
    }

    /// Errors and warnings of the last build.
    pub fn last_build_counts(&self) -> (usize, usize) {
        (self.run.errors, self.run.warnings)
    }

    /// The error or warning a build printed on `line`, as the project's build tool prints them.
    pub fn diagnostic_in(&self, line: &str) -> Option<Diagnostic> {
        self.project.as_ref()?.model().parse_diagnostic(line)
    }

    /// The errors and warnings in a build terminal's output, as the project's build tool
    /// prints them, errors first. Builds may print them again in a summary, so equal
    /// lines count once.
    pub(super) fn build_diagnostics(&self, build: &Terminal) -> Vec<Diagnostic> {
        let Some(project) = &self.project else { return Vec::new() };
        let mut seen = HashSet::new();
        let mut found: Vec<Diagnostic> =
            build.text_lines().into_iter().filter(|l| seen.insert(l.clone())).filter_map(|l| project.model().parse_diagnostic(&l)).collect();
        found.sort_by_key(|d| !d.is_error);
        found
    }

    /// The project's model, when nothing builds or runs yet and it can be built.
    fn ensure_idle(&self) -> anyhow::Result<&dyn ProjectModel> {
        let model = self
            .project
            .as_ref()
            .map(|p| p.model())
            .filter(|m| m.run_menu().is_some())
            .ok_or_else(|| anyhow::anyhow!("Build, run and debug need a project code-code can build and run (a .NET solution, a Node.js package), and none is open"))?;
        anyhow::ensure!(self.run.state == RunState::Idle, "The project is already {}; stop it first", self.run.state.as_str());
        Ok(model)
    }

    fn ensure_started(&self) -> anyhow::Result<()> {
        anyhow::ensure!(self.run.state == RunState::Building, "{}", self.status);
        Ok(())
    }

    /// Choose, for each run menu section named, the choice given (its id or label):
    /// all of them, or none when one is wrong.
    pub fn select_run_options(&mut self, options: &[(String, String)]) -> anyhow::Result<()> {
        if options.is_empty() {
            return Ok(());
        }
        let project = self.project.as_mut().ok_or_else(|| anyhow::anyhow!("No project is open"))?;
        project.model_mut().select(options)?;
        self.persist();
        self.changed();
        Ok(())
    }

    /// Choose `choice` (its id) in the run menu's `section`, as the toolbar does.
    pub fn select_run_option(&mut self, section: &str, choice: &str) {
        if let Err(error) = self.select_run_options(&[(section.to_string(), choice.to_string())]) {
            self.set_status(format!("{error:#}"));
        }
    }

    /// F5 (under the debugger) or Ctrl+F5: build what starts, then start it.
    pub fn start(&mut self, debug: bool) -> anyhow::Result<()> {
        let plan = self.ensure_idle()?.start_plan();
        let plan = match plan {
            Ok(plan) => plan,
            Err(error) => {
                self.set_status(format!("{error:#}"));
                return self.ensure_started();
            }
        };
        self.save_all();
        self.run.debug = debug;
        match plan.build {
            Some(build) => {
                self.run.pending = Some(plan.apps);
                self.begin_build(Ok(build), false);
                self.ensure_started()
            }
            None => {
                self.remove_managed_terminals();
                self.start_apps(plan.apps);
                Ok(())
            }
        }
    }

    pub fn build(&mut self, scope: BuildScope, rebuild: bool) -> anyhow::Result<()> {
        let plan = self.ensure_idle()?.build_plan(&scope, rebuild);
        self.save_all();
        self.run.pending = None;
        self.begin_build(plan, rebuild);
        self.ensure_started()
    }

    fn begin_build(&mut self, plan: anyhow::Result<BuildPlan>, rebuild: bool) {
        let plan = match plan {
            Ok(plan) => plan,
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
        if self.add_terminal(TerminalKind::Build, title, Some(plan.command), plan.dir).is_none() {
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
        let diagnostics = build.map(|build| self.build_diagnostics(build)).unwrap_or_default();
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
            (true, Some(apps)) => self.start_apps(apps),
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

    /// Start `apps`, under the debugger when F5 asked for it, each in a tab of its own.
    fn start_apps(&mut self, apps: Vec<App>) {
        self.run.state = RunState::Running;
        self.status = "Running".into();
        self.show_terminal = true;
        for app in apps {
            if self.run.debug {
                self.start_debugging(&app.name, app.debug);
            } else if self.add_terminal(TerminalKind::Run(app.name.clone()), &app.name, Some(app.run), app.dir).is_none() {
                continue;
            }
            if let Some(url) = app.browser_url {
                self.open_browser_when_ready(url);
            }
        }
        // Show the first app, like Visual Studio brings up its console.
        if let Some(ix) = self.terminals.position(|t| matches!(t.kind, TerminalKind::Run(_))) {
            self.terminals.activate(ix);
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
            // A debugger may not say how the app ended (js-debug does not); only a failure stays in the status bar.
            if exit.code().is_none_or(|code| code == 0) {
                self.status = "Ready".into();
            }
        }
        self.changed();
    }

    /// Ask for the browser at `url` once the app accepts connections there.
    fn open_browser_when_ready(&self, url: String) {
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
