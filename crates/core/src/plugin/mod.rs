//! Project plugins: what code-code knows about one kind of project, such as a
//! .NET solution. The app registers its plugins when it starts; a project opens
//! with the one plugin that claims it, or else as a plain folder.
//!
//! A plugin opens its project as a [`ProjectModel`], which answers everything
//! the IDE needs to know about it: the explorer's tree, what F5 builds, starts
//! and debugs, the language server, and the choices remembered with it. The
//! engine does the rest (terminals, the debugger, documents) the same way for
//! every kind.
//!
//! Remote plugins ([`remote`]) give projects that run somewhere else.

pub mod diagnostics;
mod folder;
pub mod remote;
mod run;

use std::any::Any;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use serde_json::Value;

pub use folder::{FolderProject, ProjectFolder};
pub use run::{
    App, BuildPlan, BuildScope, CommandLine, Configuration, DebugAdapter, DebugLaunch, DebugSetup, Diagnostic, RunChoice, RunMenu, RunSection, STARTUP_TITLE,
    StartPlan, save_text, saved_text, unknown_section,
};

use crate::explorer::Node;
use crate::language_server::LanguageServerSpec;
use remote::{Opening, RemotePlugin, RemotePlugins};
use crate::project::Project;

/// The kind of a project no plugin claims: a folder with nothing but its files.
pub const FOLDER_KIND: &str = "folder";

/// What a project keeps in the state file between sessions, besides its files and breakpoints.
pub type Settings = serde_json::Map<String, Value>;

/// One kind of project, registered when the app starts.
pub trait ProjectPlugin {
    /// The kind of project, as the state file saves it and agents see it (`dotnet`).
    fn kind(&self) -> &'static str;

    /// The menu entry that picks one of its project files (`Open Solution...`), if opening
    /// a folder is not how its projects open.
    fn open_label(&self) -> Option<&'static str>;

    /// Whether `path`, a file or a folder, is one of its projects.
    fn claims(&self, path: &Path) -> bool;

    fn open(&self, path: &Path) -> anyhow::Result<Box<dyn ProjectModel>>;

    /// The icon of its projects: an SVG with a 24×24 view box.
    fn icon(&self) -> &'static str;

    /// The tools its projects need that are missing, to install in the background the
    /// first time one of its projects is listed; `None` when nothing is missing.
    fn missing_tools(&self) -> Option<ToolInstall>;

    /// The tools agents can call on its projects, as MCP's `tools/list` describes them;
    /// [`ProjectModel::call_agent_tool`] runs them.
    fn agent_tools(&self) -> Vec<Value> {
        Vec::new()
    }
}

/// Tools to install off the UI thread.
pub struct ToolInstall {
    /// What the status bar says while they install.
    pub status: String,
    /// What it says once they are installed.
    pub done: String,
    /// Installs them, and returns what failed.
    pub install: Box<dyn FnOnce() -> Vec<String> + Send>,
}

/// One of a plugin's tools, for [`ToolInstall::of`].
pub struct InstallStep {
    /// Whether the tool is not there yet.
    pub missing: bool,
    /// The tool, installed first when it is not there.
    pub ensure: fn() -> anyhow::Result<PathBuf>,
}

impl ToolInstall {
    /// The install of the `steps` that are missing, for the plugin of `name` (`Go`)
    /// projects; `tools` names them all in the status bar (`debugger, language
    /// server`). `None` when nothing is missing.
    pub fn of(name: &str, tools: &str, steps: Vec<InstallStep>) -> Option<Self> {
        if !steps.iter().any(|step| step.missing) {
            return None;
        }
        let install = move || {
            let mut errors = Vec::new();
            for step in steps.iter().filter(|step| step.missing) {
                if let Err(error) = (step.ensure)() {
                    errors.push(format!("{error:#}"));
                }
            }
            errors
        };
        Some(Self {
            status: format!("Installing the {name} tools ({tools}), only this once..."),
            done: format!("The {name} tools are installed"),
            install: Box::new(install),
        })
    }
}

/// The scan of a project's files the explorer shows.
pub struct Scan {
    pub root: Node,
    /// Folders the file watcher ignores, as git does.
    pub ignored: Vec<PathBuf>,
}

/// The work that brings a [`ProjectModel`] up to date after files of its project
/// changed, off the engine's thread: what it finds goes to [`ProjectModel::take_refresh`].
pub type Refresh = Box<dyn FnOnce() -> Box<dyn Any + Send> + Send>;

/// An entry of an explorer row's context menu.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct RowAction {
    pub label: String,
    pub command: RowCommand,
}

impl RowAction {
    /// The entry `label`, which runs `command`.
    pub fn new(label: &str, command: RowCommand) -> Self {
        Self { label: label.into(), command }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum RowCommand {
    /// Choose `choice` in the run menu's `section` ("Set as Startup Project").
    Select { section: String, choice: String },
    Build(BuildScope),
    OpenFile(PathBuf),
}

/// An open project, as its plugin understands it.
pub trait ProjectModel {
    /// What was opened: a project file, or a folder.
    fn path(&self) -> &Path;

    /// The folder holding the project's files.
    fn dir(&self) -> &Path;

    fn name(&self) -> &str;

    /// What the menus call the project: `Build Solution`, `Close Solution`.
    fn noun(&self) -> &'static str;

    fn explorer_title(&self) -> &'static str;

    /// A scan of the project's files for the explorer; it runs off the UI thread.
    fn scanner(&self) -> Box<dyn FnOnce() -> Scan + Send>;

    /// Folders outside [`Self::dir`] whose changes matter too.
    fn watch_roots(&self) -> Vec<PathBuf> {
        Vec::new()
    }

    /// Names of folders (build output) whose changes are not the user's edits.
    fn ignored_dir_names(&self) -> &'static [&'static str] {
        &[]
    }

    /// Files of the project changed on disk (`changed`, files and folders): the work
    /// that reads again what the model keeps of them, which runs off the engine's
    /// thread; the model takes what it found with [`Self::take_refresh`]. `None` when
    /// the change concerns nothing the model keeps.
    fn refresh(&mut self, _changed: &[PathBuf]) -> Option<Refresh> {
        None
    }

    /// Take what the work of the last [`Self::refresh`] found.
    fn take_refresh(&mut self, _found: Box<dyn Any + Send>) {}

    /// The choices saved with the project last time.
    fn restore(&mut self, _saved: &Settings) {}

    /// Save the choices to remember with the project.
    fn save(&self, _settings: &mut Settings) {}

    /// What F5 starts and how, as the toolbar's run menu shows it; `None` when the
    /// project cannot be built or run.
    fn run_menu(&self) -> Option<RunMenu> {
        None
    }

    /// Choose, for each run menu section named, the choice given (its id or label).
    /// All of them or, when one is wrong, none.
    fn select(&mut self, choices: &[(String, String)]) -> anyhow::Result<()> {
        let _ = choices;
        anyhow::bail!("{} has no run options", self.name())
    }

    /// What F5 builds and then starts. The error says why nothing can start.
    fn start_plan(&self) -> anyhow::Result<StartPlan> {
        anyhow::bail!("{} cannot be started", self.name())
    }

    /// The command that builds `scope`.
    fn build_plan(&self, scope: &BuildScope, rebuild: bool) -> anyhow::Result<BuildPlan> {
        let _ = (scope, rebuild);
        anyhow::bail!("{} cannot be built", self.name())
    }

    /// An error or warning the build printed on `line`.
    fn parse_diagnostic(&self, _line: &str) -> Option<Diagnostic> {
        None
    }

    /// Environment variables of every terminal of the project.
    fn terminal_env(&self) -> &'static [(&'static str, &'static str)] {
        &[]
    }

    /// The explorer rows drawn in bold: what F5 starts.
    fn emphasized_rows(&self) -> Vec<String> {
        Vec::new()
    }

    /// The plugin's entries of the context menu of explorer row `row`.
    fn row_actions(&self, _row: &str) -> Vec<RowAction> {
        Vec::new()
    }

    /// The file a plugin's explorer row stands for (a project's project file), which
    /// double-clicking it opens.
    fn file_of_row(&self, _row: &str) -> Option<PathBuf> {
        None
    }

    /// The folder a plugin's explorer row stands for, where new files go.
    fn folder_of_row(&self, _row: &str) -> Option<PathBuf> {
        None
    }

    /// The language server of the project's documents, if it has one.
    fn language_server(&self) -> Option<LanguageServerSpec> {
        None
    }

    /// What agents see of the run choices beyond the run menu (project paths, profiles).
    fn agent_status(&self) -> Value {
        Value::Null
    }

    /// Run the plugin's agent tool `name`. `unsaved` are the files with unsaved changes.
    fn call_agent_tool(&mut self, name: &str, _args: &Value, _unsaved: &[PathBuf]) -> anyhow::Result<Value> {
        anyhow::bail!("{} has no tool {name}", self.name())
    }
}

/// The plugins the app registered when it started.
pub struct Plugins {
    projects: Vec<Box<dyn ProjectPlugin>>,
    remotes: RemotePlugins,
}

impl Plugins {
    pub fn new(projects: Vec<Box<dyn ProjectPlugin>>, remotes: Vec<Box<dyn RemotePlugin>>) -> Self {
        Self { projects, remotes: RemotePlugins::new(remotes) }
    }

    /// The project plugins.
    pub fn iter(&self) -> impl Iterator<Item = &dyn ProjectPlugin> {
        self.projects.iter().map(|p| p.as_ref())
    }

    pub fn remotes(&self) -> &RemotePlugins {
        &self.remotes
    }

    /// What the plugins' menu entries that open a project file (`Open Solution...`) open.
    pub fn project_file_openings(&self) -> Vec<Opening> {
        self.iter().filter_map(|plugin| plugin.open_label().map(|label| Opening::ProjectFile { kind: plugin.kind().to_string(), label: label.to_string() })).collect()
    }

    /// The kind of project `path` opens as: the kind of the plugin that claims it, else a folder.
    pub fn kind_of(&self, path: &Path) -> &'static str {
        self.iter().find(|p| p.claims(path)).map_or(FOLDER_KIND, |p| p.kind())
    }

    pub fn by_kind(&self, kind: &str) -> Option<&dyn ProjectPlugin> {
        self.iter().find(|p| p.kind() == kind)
    }

    /// Open `path` as a project of `kind`.
    pub fn open(&self, path: &Path, kind: &str) -> anyhow::Result<Project> {
        if kind == FOLDER_KIND {
            return Ok(Project::new(FOLDER_KIND, Box::new(FolderProject::open(path)?)));
        }
        let plugin = self.by_kind(kind).ok_or_else(|| anyhow::anyhow!("code-code has no plugin for {kind} projects ({})", path.display()))?;
        Ok(Project::new(plugin.kind(), plugin.open(path)?))
    }

    /// The agent tools of every plugin, with the kind of project each one is for.
    pub fn agent_tools(&self) -> Vec<(&'static str, Value)> {
        self.iter().flat_map(|p| p.agent_tools().into_iter().map(move |tool| (p.kind(), tool))).collect()
    }
}
