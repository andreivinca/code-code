//! Build and run: what F5 starts, the build that comes first, the apps that
//! follow it, and stopping them.

use std::collections::HashSet;
use std::time::Duration;

use serde::{Deserialize, Serialize};

use super::Workspace;
use crate::events::Event;
use crate::plugin::{App, BuildPlan, BuildScope, Diagnostic, make};
use crate::runtime;
use crate::terminal::{Exit, Terminal, TerminalKind};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum RunState {
    #[default]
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
    stop_task: Option<BuildPlan>,
    restart_after_stop: Option<bool>,
    pub(super) errors: usize,
    pub(super) warnings: usize,
}

impl Default for RunSession {
    fn default() -> Self {
        Self { state: RunState::Idle, pending: None, stop_task: None, restart_after_stop: None, debug: false, errors: 0, warnings: 0 }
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
    /// The error or warning a build printed on `line`, as the project's build tool prints them.
    pub fn diagnostic_in(&self, line: &str) -> Option<Diagnostic> {
        self.project.as_ref()?.model().parse_diagnostic(line)
    }

    /// The errors and warnings in a build terminal's output, as the project's build tool
    /// prints them, errors first. Builds may print them again in a summary, so equal
    /// lines count once.
    pub(super) fn build_diagnostics(&self, build: &Terminal) -> Vec<Diagnostic> {
        let Some(project) = &self.project else {
            return Vec::new();
        };
        let mut seen = HashSet::new();
        let mut found: Vec<Diagnostic> =
            build.text_lines().into_iter().filter(|l| seen.insert(l.clone())).filter_map(|l| project.model().parse_diagnostic(&l)).collect();
        found.sort_by_key(|d| !d.is_error);
        found
    }

    /// The project's model, when nothing builds or runs yet and it can be built.
    fn ensure_idle(&self) -> anyhow::Result<&crate::project::Project> {
        let project = self
            .project
            .as_ref()
            .filter(|p| !p.make.targets.is_empty() || p.model().run_menu().is_some())
            .ok_or_else(|| anyhow::anyhow!("Build, run and debug need a project code-code can build and run (a .NET solution, a Node.js package), and none is open"))?;
        anyhow::ensure!(self.run.state == RunState::Idle, "The project is already {}; stop it first", self.run.state.as_str());
        Ok(project)
    }

    /// Choose, for each run menu section named, the choice given (its id or label):
    /// all of them, or none when one is wrong.
    pub fn select_run_options(&mut self, options: &[(String, String)]) -> anyhow::Result<()> {
        if options.is_empty() {
            return Ok(());
        }
        let project = self.project.as_mut().ok_or_else(|| anyhow::anyhow!("No project is open"))?;
        if options.iter().any(|(section, _)| matches!(section.as_str(), make::TASK | make::STOP)) {
            project.make.select(project.model().run_menu().is_some(), options)?;
        } else {
            project.model_mut().select(options)?;
            project.make.native_selected();
            self.rows_revision += 1;
        }
        self.persist();
        self.changed();
        Ok(())
    }

    /// Choose `choice` (its id) in the run menu's `section`, as the toolbar does.
    pub fn select_run_option(&mut self, section: &str, choice: &str) {
        if let Err(error) = self.select_run_options(&[(section.to_string(), choice.to_string())]) {
            self.report_error(format!("{error:#}"));
        }
    }

    /// F5 (under the debugger) or Ctrl+F5: build what starts, then start it.
    pub fn start(&mut self, debug: bool) -> anyhow::Result<()> {
        self.ensure_idle()?;
        self.save_before_running()?;
        let project = self.ensure_idle()?;
        match project.make.plan(project.dir(), project.model().run_menu().is_some(), false) {
            Ok(Some((task, stop))) => {
                self.run.debug = false;
                self.start_make(task)?;
                self.run.stop_task = stop;
                return Ok(());
            }
            Err(error) => return Err(self.reported(error.to_string())),
            Ok(None) => {}
        }
        let plan = project.model().start_plan();
        let plan = match plan {
            Ok(plan) => plan,
            Err(error) => {
                return Err(self.reported(format!("{error:#}")));
            }
        };
        self.run.debug = debug;
        match plan.build {
            Some(build) => {
                self.run.pending = Some(plan.apps);
                self.begin_build(build, false)
            }
            None => {
                self.remove_managed_terminals();
                self.start_apps(plan.apps);
                Ok(())
            }
        }
    }

    pub fn build(&mut self, scope: BuildScope, rebuild: bool) -> anyhow::Result<()> {
        self.ensure_idle()?;
        self.save_before_running()?;
        let project = self.ensure_idle()?;
        let plan = match project.make.plan(project.dir(), project.model().run_menu().is_some(), true) {
            Ok(Some((task, _))) => Ok(task),
            Ok(None) => project.model().build_plan(&scope, rebuild),
            Err(error) => Err(error),
        };
        self.run.pending = None;
        let plan = match plan {
            Ok(plan) => plan,
            Err(e) => {
                return Err(self.reported(format!("Could not prepare build: {e:#}")));
            }
        };
        self.begin_build(plan, rebuild)
    }

    /// Save the documents with unsaved changes, so what builds or starts is what the
    /// editors show. When one is not saved, nothing starts and the user is told why.
    fn save_before_running(&mut self) -> anyhow::Result<()> {
        self.save_all().map_err(|failures| self.reported(format!("Nothing was started: {}", super::documents::describe_failures(&failures))))
    }

    /// Start the build of `plan` in a tab of its own; the user is told when it cannot start.
    fn begin_build(&mut self, plan: BuildPlan, rebuild: bool) -> anyhow::Result<()> {
        self.remove_managed_terminals();
        self.run.state = RunState::Building;
        self.run.errors = 0;
        self.run.warnings = 0;
        self.status = "Build started...".into();
        self.bottom_panel_visible = true;
        let title = if rebuild {
            "Rebuild"
        } else {
            "Build"
        };
        let started = self.add_terminal(TerminalKind::Build, title, Some(plan.command), plan.dir);
        match started {
            Ok(build) => self.reveal_terminal(build),
            Err(_) => {
                self.run.state = RunState::Idle;
            }
        }
        self.changed();
        started.map(|_| ())
    }

    fn start_make(&mut self, task: BuildPlan) -> anyhow::Result<()> {
        self.remove_managed_terminals();
        let title = format!("make {}", task.command.args.last().unwrap());
        let id = self.add_terminal(TerminalKind::Run(title.clone()), &title, Some(task.command), task.dir)?;
        self.reveal_terminal(id);
        self.run.state = RunState::Running;
        self.status = title;
        self.bottom_panel_visible = true;
        self.changed();
        Ok(())
    }

    pub fn stop(&mut self) {
        let _ = self.stop_run();
    }

    fn stop_run(&mut self) -> anyhow::Result<()> {
        let stop = self.run.stop_task.take();
        self.run.restart_after_stop = None;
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
        if let Some(task) = stop {
            self.start_make(task)?;
        }
        Ok(())
    }

    pub fn restart(&mut self) {
        let _ = self.restart_with(self.run.debug);
    }

    pub fn restart_with(&mut self, debug: bool) -> anyhow::Result<()> {
        self.stop_run()?;
        if self.run.state == RunState::Running {
            self.run.restart_after_stop = Some(debug);
            return Ok(());
        }
        self.start(debug)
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
        let running_apps = self.running_apps().map(|t| t.title.clone()).collect();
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
        self.bottom_panel_visible = true;
        for app in apps {
            if self.run.debug {
                self.start_debugging(&app.name, app.debug);
            } else {
                let Ok(terminal) = self.add_terminal(TerminalKind::Run(app.name.clone()), &app.name, Some(app.run), app.dir) else {
                    continue;
                };
                self.reveal_terminal(terminal);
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
        if let Some(code) = exit.code().filter(|code| *code != 0) && self.run.state == RunState::Running {
            self.status = format!("{name} exited with code {code}");
        }
        let any_running = self.running_apps().next().is_some();
        if self.run.state == RunState::Running && !any_running {
            self.run.state = RunState::Idle;
            self.run.stop_task = None;
            if let Some(debug) = self.run.restart_after_stop.take() && exit.succeeded() {
                let _ = self.start(debug);
                return;
            }
            // A debugger may not say how the app ended (js-debug does not); only a failure stays in the status bar.
            if exit.code().is_none_or(|code| code == 0) {
                self.status = "Ready".into();
            }
        }
        self.changed();
    }

    /// Ask for the browser at `url` once the app accepts connections there.
    fn open_browser_when_ready(&self, url: String) {
        let Some(address) = host_port(&url) else {
            return;
        };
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
    } else if scheme == "https" {
        Some(format!("{authority}:443"))
    } else {
        Some(format!("{authority}:80"))
    }
}

#[cfg(test)]
mod tests {
    use std::fs;

    use super::RunState;
    use crate::events::FrontendId;
    use crate::plugin::BuildScope;
    use crate::project::Project;
    use crate::workspace::WorkspaceState as _;
    use crate::workspace::test_support::{SampleProject, scratch_dir, workspace};

    #[cfg(unix)]
    #[test]
    fn make_discovery_run_stop_and_refresh() {
        use crate::plugin::{FOLDER_KIND, Plugins, make};
        use crate::runtime;
        use std::time::{Duration, Instant};
        if std::process::Command::new("make").arg("--version").output().is_err() {
            return;
        }
        let dir = scratch_dir("make-run").canonicalize().unwrap();
        let file = dir.join("Makefile");
        fs::write(&file, "X := $(shell touch evaluated)\ndev:\n\t@echo start >> events; sleep 20\ndown:\n\t@echo stop >> events\n").unwrap();
        let ws = workspace();
        let project = Plugins::new(vec![], vec![]).open(&dir, FOLDER_KIND).unwrap();
        ws.update(|w| w.load_project(project));
        let wait = |ready: &dyn Fn() -> bool| {
            runtime::block_on(async {
                let start = Instant::now();
                while !ready() {
                    assert!(start.elapsed() < Duration::from_secs(5), "{}", ws.read().status);
                    runtime::sleep(Duration::from_millis(10)).await;
                }
            })
        };
        wait(&|| ws.read().run_menu().is_some());
        assert!(!dir.join("evaluated").exists());
        ws.update(|w| {
            assert_eq!(w.run_menu().unwrap().label, "make dev");
            w.select_run_options(&[(make::STOP.into(), "down".into())]).unwrap();
            w.start(false).unwrap();
        });
        let events = || fs::read_to_string(dir.join("events")).unwrap_or_default();
        wait(&|| events() == "start\n");
        ws.update(|w| w.restart());
        wait(&|| events() == "start\nstop\nstart\n");
        ws.update(|w| w.stop());
        wait(&|| ws.read().run_state() == RunState::Idle);
        assert_eq!(events(), "start\nstop\nstart\nstop\n");
        fs::write(&file, "up:\n").unwrap();
        wait(&|| ws.read().run_menu().is_some_and(|m| m.label == "make up"));
        fs::remove_file(file).unwrap();
        wait(&|| ws.read().run_menu().is_none());
        drop(ws);
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn nothing_builds_when_a_file_could_not_be_saved() {
        let dir = scratch_dir("build-after-failed-save");
        let file = dir.join("folder").join("unsaved.txt");
        fs::create_dir_all(file.parent().unwrap()).unwrap();
        fs::write(&file, "original\n").unwrap();
        workspace().update(|w| {
            w.write_file(&file, "local".into(), false, FrontendId::next()).unwrap();
            fs::rename(file.parent().unwrap(), dir.join("renamed")).unwrap();
            w.project = Some(Project::new("sample", Box::new(SampleProject::new(&dir, None))));
            let built = w.build(BuildScope::All, false);
            assert!(built.is_err());
            assert_eq!(w.run_state(), RunState::Idle);
            assert!(w.build_terminal().is_none(), "a build started");
            assert_eq!(w.dirty_count(), 1);
        });
    }
}
