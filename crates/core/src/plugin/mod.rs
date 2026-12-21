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
pub(crate) mod discovery;
pub use discovery::{DiscoveredProject, Marker};
pub mod export;
#[cfg(any(test, feature = "fixture"))]
pub mod fixture;
mod folder;
pub mod make;
pub mod icons;
pub mod remote;
mod run;
pub mod thread_workspace;
pub mod view;

use std::any::Any;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use serde_json::Value;

pub use folder::{FolderProject, ProjectFolder};
pub use thread_workspace::{ConfiguredThread, PreparedThread, Provisioning, Requester, ThreadChoice, ThreadChoices, ThreadContext, ThreadSettings};
pub use run::{
    App, BuildPlan, BuildScope, CommandLine, Configuration, DebugAdapter, DebugLaunch, DebugSetup, Diagnostic, RunChoice, RunMenu, RunSection, STARTUP_TITLE,
    StartPlan, save_text, saved_text, unknown_section,
};

use crate::explorer::Node;
use view::{Completion, Effect, Form, FormValues, Grid, ItemAction, PluginFuture, TextRunner, TreeItem};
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

    /// The fields of its "Add" dialog, for projects that are not files or folders the user
    /// picks (a SQL server); [`Self::create`] makes the project of what was typed.
    fn creation_form(&self) -> Option<Form> {
        None
    }

    /// Try what was typed in the creation form; the answer says what was found.
    fn test_form(&self, values: &FormValues) -> PluginFuture<String> {
        let _ = values;
        Box::pin(async { anyhow::bail!("This kind of project cannot be tried first") })
    }

    /// Make the project the creation form describes, and say where it is, to open it.
    fn create(&self, values: &FormValues) -> anyhow::Result<PathBuf> {
        let _ = values;
        anyhow::bail!("This kind of project is opened, not created")
    }

    /// The form that changes the project at `path`, filled in with what it was made from;
    /// [`Self::edit`] takes its values. A plugin with a creation form edits its projects.
    fn edit_form(&self, path: &Path) -> anyhow::Result<Form> {
        let _ = path;
        anyhow::bail!("This kind of project is not edited")
    }

    /// Change the project at `path` to what its edit form describes.
    fn edit(&self, path: &Path, values: &FormValues) -> anyhow::Result<()> {
        let _ = (path, values);
        anyhow::bail!("This kind of project is not edited")
    }

    /// What a new chat thread of the project at `path` can work in. Unless the plugin
    /// says otherwise, every thread shares the original project; a plugin of files
    /// offers [`thread_workspace::checkout_choices`].
    fn thread_choices(&self, path: &Path) -> PluginFuture<ThreadChoices> {
        let _ = path;
        Box::pin(std::future::ready(Ok(ThreadChoices::original_only())))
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
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Capabilities {
    /// The project is its folder's files (`true` unless the plugin says otherwise); a
    /// folder of settings (a SQL server's) is not, even inside a Git repository.
    pub files: bool,
    /// A tree in place of the files ([`ProjectModel::tree_title`]).
    pub tree: bool,
    /// Documents whose text runs ([`ProjectModel::text_runner`]).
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

    /// The tree the right panel shows in place of the files (a server's databases), with
    /// its title; `None` for a project of files.
    fn tree_title(&self) -> Option<&str> {
        None
    }

    /// The children of tree item `parent`, or the top items for `None`.
    fn tree_children(&self, parent: Option<&str>) -> PluginFuture<Vec<TreeItem>> {
        let _ = parent;
        Box::pin(async { Ok(Vec::new()) })
    }

    /// The entries of tree item `item`'s context menu.
    fn item_actions(&self, item: &TreeItem) -> Vec<ItemAction> {
        let _ = item;
        Vec::new()
    }

    /// Do action `action` of tree item `item`.
    fn run_item_action(&self, item: &TreeItem, action: &str) -> PluginFuture<Vec<Effect>> {
        let _ = (item, action);
        Box::pin(async { anyhow::bail!("This project's tree has no actions") })
    }

    /// How the project runs the text of its documents; `None` when it does not.
    fn text_runner(&self) -> Option<TextRunner> {
        None
    }

    /// The contexts a document's text can run in (the server's databases).
    fn contexts(&self) -> PluginFuture<Vec<String>> {
        Box::pin(async { Ok(Vec::new()) })
    }

    /// The context a new document runs in, until the user picks another.
    fn default_context(&self) -> Option<String> {
        None
    }

    /// Run `text` in `context`; `source` names where it came from (a document's title).
    fn run_text(&self, text: &str, context: Option<&str>, source: &str) -> PluginFuture<Vec<Effect>> {
        let _ = (text, context, source);
        Box::pin(async { anyhow::bail!("This project does not run text") })
    }

    /// Stop the text that runs.
    fn cancel_run(&self) -> PluginFuture<()> {
        Box::pin(async { Ok(()) })
    }

    /// What may be typed at byte `offset` of `text`, a document running in `context`.
    fn completions(&self, text: &str, offset: usize, context: Option<&str>) -> PluginFuture<Vec<Completion>> {
        let _ = (text, offset, context);
        Box::pin(async { Ok(Vec::new()) })
    }

    /// What applying the changes of `grid`, the grid of view `key`, would do, as the user
    /// reads it before applying (the statements that will run).
    fn describe_changes(&self, key: &str, grid: &Grid) -> anyhow::Result<String> {
        let _ = (key, grid);
        anyhow::bail!("These rows cannot be changed")
    }

    /// Apply the changes of `grid`, the grid of view `key`; the effects show it again.
    fn apply_changes(&self, key: &str, grid: &Grid) -> PluginFuture<Vec<Effect>> {
        let _ = (key, grid);
        Box::pin(async { anyhow::bail!("These rows cannot be changed") })
    }

    /// Read view `key` again.
    fn refresh_view(&self, key: &str) -> PluginFuture<Vec<Effect>> {
        let _ = key;
        Box::pin(async { anyhow::bail!("This view cannot be read again") })
    }
}

/// A future that fails because no plugin opens projects of `kind`.
fn no_plugin_for<T: 'static>(kind: &str, path: &Path) -> PluginFuture<T> {
    let error = anyhow::anyhow!("code-code has no plugin for {kind} projects ({})", path.display());
    Box::pin(std::future::ready(Err(error)))
}

/// The plugins the app registered when it started.
pub struct Plugins {
    projects: Vec<Box<dyn ProjectPlugin>>,
    markers: std::sync::Arc<discovery::Markers>,
    remotes: RemotePlugins,
}

impl Plugins {
    pub fn new(projects: Vec<Box<dyn ProjectPlugin>>, remotes: Vec<Box<dyn RemotePlugin>>) -> Self {
        let mut markers = discovery::Markers::default();
        markers.register(make::KIND, &make::MARKERS);
        for plugin in &projects {
            markers.register(plugin.kind(), plugin.markers());
        }
        Self { projects, markers: markers.into(), remotes: RemotePlugins::new(remotes) }
    }

    /// The project plugins.
    pub fn iter(&self) -> impl Iterator<Item = &dyn ProjectPlugin> {
        self.projects.iter().map(|p| p.as_ref())
    }

    /// What the projects of some plugin, or a plain folder, have.
    pub fn capabilities(&self) -> Capabilities {
        self.iter().fold(Capabilities::default(), |all, plugin| all.union(plugin.capabilities()))
    }

    /// Whether projects of `kind` work in their folder's files: a plain folder's do, a
    /// plugin's unless it says otherwise, and those of a kind no plugin opens are not
    /// looked into.
    pub fn works_in_files(&self, kind: &str) -> bool {
        match kind {
            FOLDER_KIND => true,
            kind => self.by_kind(kind).is_some_and(|plugin| plugin.capabilities().files),
        }
    }

    /// How the projects of each plugin are drawn.
    pub fn looks(&self) -> Vec<icons::KindLook> {
        self.iter().map(icons::KindLook::of).collect()
    }

    pub fn remotes(&self) -> &RemotePlugins {
        &self.remotes
    }

    /// What the plugins' menu entries that open a project file (`Open .net Solution...`) open.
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
        let mut project = if kind == FOLDER_KIND {
            Project::new(FOLDER_KIND, Box::new(FolderProject::open(path)?))
        } else {
            let plugin = self.by_kind(kind).ok_or_else(|| anyhow::anyhow!("code-code has no plugin for {kind} projects ({})", path.display()))?;
            Project::new(plugin.kind(), plugin.open(path)?)
        };
        project.markers = self.markers.clone();
        Ok(project)
    }

    /// The plugins whose projects are made from a form, with their forms.
    pub fn creation_forms(&self) -> Vec<(&'static str, Form)> {
        self.iter().filter_map(|plugin| plugin.creation_form().map(|form| (plugin.kind(), form))).collect()
    }

    /// What a new chat thread of the project at `path`, of `kind`, can work in: a plain
    /// folder's checkout choices, else its plugin's, checked.
    pub fn thread_choices(&self, path: &Path, kind: &str) -> PluginFuture<ThreadChoices> {
        let choices = match kind {
            FOLDER_KIND => thread_workspace::checkout_choices(path),
            _ => match self.by_kind(kind) {
                Some(plugin) => plugin.thread_choices(path),
                None => return no_plugin_for(kind, path),
            },
        };
        Box::pin(async move {
            let choices = choices.await?;
            choices.validate()?;
            Ok(choices)
        })
    }

    /// Check `values` typed for choice `choice` of a new thread of the project at
    /// `path`, of `kind`, and say what the thread keeps of them. `choices` are what the
    /// project offers now, just listed: a plugin may have changed since the user chose.
    pub fn configure_thread(&self, path: &Path, kind: &str, choices: &ThreadChoices, choice: &str, values: &FormValues) -> PluginFuture<ConfiguredThread> {
        let Some(offered) = choices.get(choice) else {
            let error = anyhow::anyhow!("This project's threads can no longer work in \"{choice}\"");
            return Box::pin(std::future::ready(Err(error)));
        };
        if let Err(error) = thread_workspace::ensure_choosable(offered, values) {
            return Box::pin(std::future::ready(Err(error)));
        }
        match self.by_kind(kind) {
            Some(plugin) => plugin.configure_thread(path, offered, values),
            None => thread_workspace::no_settings(),
        }
    }

    /// The model of the project at `path`, of `kind`, for a thread that has one of its
    /// own ([`Provisioning::NewInstance`]).
    pub fn open_thread(&self, path: &Path, kind: &str, context: &ThreadContext) -> anyhow::Result<Project> {
        let plugin = self.by_kind(kind).ok_or_else(|| anyhow::anyhow!("code-code has no plugin for {kind} projects ({})", path.display()))?;
        Ok(Project::new(plugin.kind(), plugin.open_thread(path, context)?))
    }

    /// The agent tools of every plugin, with the kind of project each one is for.
    pub fn agent_tools(&self) -> Vec<(&'static str, Value)> {
        self.iter().flat_map(|p| p.agent_tools().into_iter().map(move |tool| (p.kind(), tool))).collect()
    }
}
