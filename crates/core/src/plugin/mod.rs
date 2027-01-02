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

mod data;
pub mod diagnostics;
pub(crate) mod discovery;
pub mod export;
#[cfg(any(test, feature = "fixture"))]
pub mod fixture;
mod folder;
pub mod icons;
pub mod make;
mod callers;
mod machine_load;
mod maker;
mod registry;
pub mod remote;
mod run;
mod test_machine;
mod test_output;
mod test_search;
pub mod thread_workspace;
pub mod view;

use std::any::Any;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use serde_json::Value;

pub use data::DataModel;
pub use discovery::{DiscoveredProject, Marker};
pub use folder::{FolderProject, ProjectFolder};
pub use maker::ProjectMaker;
pub use registry::Plugins;
pub use run::{
    App, BuildPlan, BuildScope, CommandLine, Configuration, DebugAdapter, DebugLaunch, DebugSetup, Diagnostic, ProgramChoice, RunChoice, RunMenu, RunSection,
    STARTUP_TITLE, StartPlan, save_text, saved_text, unknown_section,
};
pub use test_output::{TestName, TestOutcome, TestPlace, TestReader, TestReading, is_one_program, without_option};
pub use test_search::{TestGroup, TestGroups, TestListReader, TestSearch, TestSearchBy, TestSearchNeeds};
pub use thread_workspace::{ConfiguredThread, PreparedThread, Provisioning, Requester, ThreadChoice, ThreadChoices, ThreadContext, ThreadSettings};

use crate::explorer::Node;
use crate::language_server::LanguageServerSpec;
use view::{FormValues, PluginFuture};

/// The kind of a project no plugin claims: a folder with nothing but its files.
pub const FOLDER_KIND: &str = "folder";

/// What a project keeps in the state file between sessions, besides its files and breakpoints.
pub type Settings = serde_json::Map<String, Value>;

/// One kind of project, registered when the app starts.
pub trait ProjectPlugin {
    /// The kind of project, as the state file saves it and agents see it (`dotnet`).
    fn kind(&self) -> &'static str;

    /// The menu entry that picks one of its project files (`Open .net Solution...`), if opening
    /// a folder is not how its projects open.
    fn open_label(&self) -> Option<&'static str>;

    /// Whether `path`, a file or a folder, is one of its projects.
    fn claims(&self, path: &Path) -> bool;

    /// Manifest names to recognize inside a folder, without opening it.
    fn markers(&self) -> &'static [Marker] {
        &[]
    }

    fn open(&self, path: &Path) -> anyhow::Result<Box<dyn ProjectModel>>;

    /// The icon of its projects: an SVG with a 24×24 view box.
    fn icon(&self) -> &'static str;

    /// The color its projects' icons are drawn in, as `0xRRGGBB` (its language's);
    /// `None` for the program's accent.
    fn color(&self) -> Option<u32> {
        None
    }

    /// The tools its projects need that are missing, to install in the background the
    /// first time one of its projects is listed; `None` when nothing is missing.
    fn missing_tools(&self) -> Option<ToolInstall>;

    /// What its projects can show besides their files.
    fn capabilities(&self) -> Capabilities {
        Capabilities::default()
    }

    /// The tools agents can call on its projects, as MCP's `tools/list` describes them;
    /// [`ProjectModel::call_agent_tool`] runs them.
    fn agent_tools(&self) -> Vec<Value> {
        Vec::new()
    }

    /// How its projects are made and changed, when that is a form rather than files or
    /// folders the user picks (a SQL server).
    fn maker(&self) -> Option<&dyn ProjectMaker> {
        None
    }

    /// What a new chat thread of the project at `path` can work in: for a project of files,
    /// its original checkout or a new worktree ([`thread_workspace::checkout_choices`]);
    /// for another, the original project, which every thread shares.
    fn thread_choices(&self, path: &Path) -> PluginFuture<ThreadChoices> {
        match self.capabilities().files {
            true => thread_workspace::checkout_choices(path),
            false => Box::pin(std::future::ready(Ok(ThreadChoices::original_only()))),
        }
    }

    /// Check `values`, typed in the form of `choice`, on this machine, and say what
    /// the thread keeps of them: no secret, which stays in the plugin's own storage.
    /// The registry has checked that the choice is offered and its required fields
    /// filled.
    fn configure_thread(&self, path: &Path, choice: &ThreadChoice, values: &FormValues) -> PluginFuture<ConfiguredThread> {
        let _ = (path, choice, values);
        thread_workspace::no_settings()
    }

    /// The model of the project at `path` for a thread whose choice makes it one of its
    /// own ([`Provisioning::NewInstance`]); the engine asks once for each live thread,
    /// and again after a restart. It owns what it opens, which ends with it.
    fn open_thread(&self, path: &Path, context: &ThreadContext) -> anyhow::Result<Box<dyn ProjectModel>> {
        let _ = context;
        self.open(path)
    }
}

/// What the projects of a plugin have, said before any is open: whether they work in
/// their folder's files, so Git and the Changes panel look there, and what they show
/// besides, so agents are offered only the tools some kind of project takes.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Capabilities {
    /// The project is its folder's files (`true` unless the plugin says otherwise); a
    /// folder of settings (a SQL server's) is not, even inside a Git repository.
    pub files: bool,
    /// A tree in place of the files ([`DataModel::tree_title`]).
    pub tree: bool,
    /// Documents whose text runs ([`DataModel::text_runner`]).
    pub runs_text: bool,
}

impl Default for Capabilities {
    /// A project of files, and nothing more.
    fn default() -> Self {
        Self { files: true, tree: false, runs_text: false }
    }
}

impl Capabilities {
    /// What either `self` or `other` has.
    pub fn union(self, other: Capabilities) -> Capabilities {
        Capabilities { files: self.files || other.files, tree: self.tree || other.tree, runs_text: self.runs_text || other.runs_text }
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
    /// Files visible in Explorer but excluded from discovery by Git.
    pub ignored_files: std::collections::HashSet<PathBuf>,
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

    /// The command lines that run its tests, in its folder, the usual one first.
    fn test_commands(&self) -> Vec<String> {
        Vec::new()
    }

    /// Reads the tests from the output of `command`, one of its test commands or one typed
    /// by hand; `None` when it does not print them in a way it knows.
    fn test_reader(&self, _command: &str) -> Option<Box<dyn TestReader>> {
        None
    }

    /// What its test commands find in their environment.
    fn test_env(&self) -> &'static [(&'static str, &'static str)] {
        &[]
    }

    /// The command line that runs only `tests` of those `command` ran; `None` when it does
    /// not know how to, for that command.
    fn command_for_tests(&self, _command: &str, _tests: &[TestName]) -> Option<String> {
        None
    }

    /// What finds its tests before they run; `None` when nothing does.
    fn test_search(&self) -> Option<TestSearch> {
        None
    }

    /// The command line that runs only the tests of `group`, one a search found, of those
    /// `command` runs; `None` when it does not know how to, for that command.
    fn command_for_group(&self, command: &str, group: &TestGroup) -> Option<String> {
        let tests: Vec<TestName> = group.tests.iter().map(|test| TestName { group: group.name.clone(), name: test.clone() }).collect();
        (!tests.is_empty()).then(|| self.command_for_tests(command, &tests))?
    }

    /// `command`, one of its test commands, as it runs in a copy of the project that a test
    /// machine has: what a copy lacks (installed dependencies) comes first.
    fn test_command_on_a_copy(&self, command: &str) -> String {
        command.to_string()
    }

    /// The folders of its tools that may be missing from the `PATH`, where test commands
    /// look for them too.
    fn tool_dirs(&self) -> Vec<PathBuf> {
        Vec::new()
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

    /// What an agent of the project's chat is told of the project when it connects,
    /// besides its name, kind and folder (a server's engine and address); `None` when
    /// there is nothing more to say.
    fn agent_brief(&self) -> Option<String> {
        None
    }

    /// Files the tool reads or writes directly, including paths derived from the project.
    /// MCP checks these against the caller's workspace before running the tool.
    fn agent_tool_paths(&self, _name: &str, _args: &Value) -> anyhow::Result<Vec<PathBuf>> {
        Ok(Vec::new())
    }

    /// Run the plugin's agent tool `name`. `unsaved` are the files with unsaved changes.
    fn call_agent_tool(&mut self, name: &str, _args: &Value, _unsaved: &[PathBuf]) -> anyhow::Result<Value> {
        anyhow::bail!("{} has no tool {name}", self.name())
    }

    /// Whether the project has terminals and the bottom panel that shows them; a SQL
    /// server, which has no folder to work in, has none.
    fn has_terminals(&self) -> bool {
        true
    }

    /// The data it holds in place of files, for a project that is a server.
    fn data(&self) -> Option<&dyn DataModel> {
        None
    }
}
