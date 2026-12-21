//! Settings remembered between sessions (last project, per-project choices).

use std::cell::RefCell;
use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};
use std::rc::Rc;

use anyhow::Context as _;
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::events::{Event, Events};
use crate::ide::ProjectEntry;
use crate::kept_chats::{ChatOwner, KeptActiveThread, KeptChat, KeptChats};
use crate::paths;
use crate::plugin::Settings;
use crate::plugin::remote::{is_within, reached_through};

/// The port the MCP server listens on when the state names none.
pub const DEFAULT_MCP_PORT: u16 = 47811;

#[derive(Debug, Default, Clone, Serialize, Deserialize)]
pub struct AppState {
    /// The file the state is saved to; `None` for a state kept in memory only.
    #[serde(skip)]
    file: Option<PathBuf>,
    #[serde(default)]
    pub recent: Vec<PathBuf>,
    /// The session of each project, by its path ([`path_key`]); called `solutions` in the
    /// file since .NET solutions were the only projects.
    #[serde(default, rename = "solutions")]
    pub sessions: HashMap<String, ProjectState>,
    /// Solutions listed in the Projects panel, in display order.
    #[serde(default)]
    pub projects: Vec<SavedProject>,
    pub active_project: Option<PathBuf>,
    /// Width of the Projects panel, in pixels.
    pub projects_width: Option<f32>,
    /// Whether the Projects panel is hidden.
    #[serde(default)]
    pub projects_hidden: bool,
    /// How the Projects panel shows the list; not kept between sessions.
    #[serde(skip)]
    pub projects_view: ProjectsView,
    /// Width of the Lead panel, left of the Projects panel, in pixels.
    pub lead_width: Option<f32>,
    /// Whether the Lead panel is hidden.
    #[serde(default)]
    pub lead_hidden: bool,
    /// The machine added whose Lead the Lead panel shows; this machine's when `None`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub lead_machine: Option<String>,
    /// Width of the Chat panel, right of the Projects panel, in pixels.
    pub chat_width: Option<f32>,
    /// Whether the Chat panel shows, with the chat of the project shown.
    #[serde(default)]
    pub chat_shown: bool,
    /// What each chat of a folder's owner (a Lead, a project) keeps: the thread it
    /// showed last and its active threads.
    #[serde(default, skip_serializing_if = "KeptChats::is_empty")]
    pub chats: KeptChats<Option<String>>,
    /// The thread each folder's chat showed last, kept before chats were told apart by
    /// owner: what each chat of the folder starts from.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub chat_threads: Vec<ChatThread>,
    /// The active threads of each folder's chat, kept before chats were told apart by
    /// owner: what each chat of the folder starts from.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub active_chat_threads: Vec<ActiveChatThread>,
    /// What the user last picked in each chat for its threads, which its new threads start with.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub chat_agent_choices: Vec<ChatAgentChoice>,
    /// The threads the chats started in other folders than their own, which they list
    /// with their own.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub chat_threads_elsewhere: Vec<ChatThreadElsewhere>,
    /// The thread each project showed last with the workspace it works in; a project
    /// not here showed its original workspace.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub thread_selections: Vec<ThreadSelection>,
    /// Height of the bottom panel (a project's terminals), in pixels.
    pub bottom_panel_height: Option<f32>,
    /// Height of the results under a query that ran, in pixels.
    pub results_height: Option<f32>,
    /// Width of the right panel (Explorer, Search, Changes), in pixels.
    pub right_panel_width: Option<f32>,
    /// The right panel's tab shown; the Explorer when `None`.
    pub right_panel_tab: Option<RightPanelTab>,
    /// Whether the right panel (Explorer, Search, Changes) is hidden.
    #[serde(default)]
    pub right_panel_hidden: bool,
    /// Whether the editor area (the open files and the terminal panel) is hidden.
    #[serde(default)]
    pub editor_area_hidden: bool,
    /// Whether the editor area shows only because a tab opened while it was hidden (a
    /// file, a diff, a subagent), not because the user showed it: it hides again once
    /// its last tab closes.
    #[serde(default)]
    pub editor_area_shown_for_tabs: bool,
    /// How the Changes panel lays out the changed files.
    #[serde(default)]
    pub changes_layout: ChangesLayout,
    /// Port of the MCP server (`http://127.0.0.1:<port>/mcp`).
    pub mcp_port: Option<u16>,
    /// The other machines added, in the order they were added.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub machines: Vec<SavedRemote>,
}

/// A project of the list, as the Chat panel keeps its chat.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct ChatProject {
    /// Its path; where it runs, for a remote project.
    pub path: PathBuf,
    /// The machine it runs on; `None` for this one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub machine: Option<String>,
}

/// The thread a folder's chat showed last, as kept before chats were told apart by owner.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ChatThread {
    /// The machine the chat's agents work on; `None` for this one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub machine: Option<String>,
    /// The folder they work in there.
    pub dir: String,
    /// The thread's id.
    pub thread: String,
}

/// The thread a project showed last, with the workspace that thread works in, and
/// whether the Projects panel lists its threads under its row.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ThreadSelection {
    /// The machine the project is on; `None` for this one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub machine: Option<String>,
    /// The project: what was opened, a project file or a folder.
    pub project: PathBuf,
    /// The thread's id; `None` when the project showed its original workspace.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub thread: Option<String>,
    /// Whether the rows of the project's threads at work are folded under its row.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub collapsed: bool,
}

/// A thread a chat started in another folder than its own, whose agent works there.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ChatThreadElsewhere {
    /// The machine the chat's agents work on; `None` for this one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub machine: Option<String>,
    /// The chat's own folder there.
    pub dir: String,
    /// The thread's id.
    pub thread: String,
}

/// A thread a folder's chat held active, as kept before chats were told apart by owner.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ActiveChatThread {
    /// The machine the chat's agents work on; `None` for this one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub machine: Option<String>,
    /// The chat's folder there.
    pub dir: String,
    /// The thread's id.
    pub thread: String,
    /// It finished working while another thread showed, and has not shown since.
    #[serde(default)]
    pub unread: bool,
    /// When it last showed or worked, in milliseconds since the Unix epoch.
    pub touched_at_ms: i64,
}

/// What the user last picked in a chat for a thread's agent, which the chat's new
/// threads start with.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ChatAgentChoice {
    /// The machine the chat's agents work on; `None` for this one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub machine: Option<String>,
    /// The chat's folder there.
    pub dir: String,
    /// The agent (`claude`, `codex`, ...).
    pub agent: String,
    /// Its model; the agent's default when `None`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub model: Option<String>,
    /// Its reasoning effort; the model's default when `None`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub effort: Option<String>,
    /// Its permission mode (`auto`, `full-access`, ...); the agent's default when `None`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub permission_mode: Option<String>,
}

/// How the Changes panel lays out the changed files.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ChangesLayout {
    /// In their folders, as a tree.
    #[default]
    Tree,
    /// One after the other, each with its folder beside its name.
    List,
}

/// The tabs of the window's right panel.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RightPanelTab {
    /// The Solution Explorer (a folder's Explorer).
    #[default]
    Explorer,
    Search,
    /// The working tree's changes, in a git repository.
    Changes,
}

/// How the Projects panel shows the list: a tree rooted at the machine whose Lead the Lead
/// panel shows, its projects, then each machine it added with its projects and the
/// machines that one added, as deep as they go.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ProjectsView {
    /// Text a shown project has in its name, path, branch or machine; empty for any.
    /// Searching shows what matches in every machine of the tree, expanded or not.
    pub search: String,
    /// The machines whose projects and machines show under them, by name.
    pub expanded: Vec<String>,
}

impl ProjectsView {
    /// Whether the panel shows the project `name` at `path`, on git branch `branch`
    /// (or its plugin's detail), that runs on `machine` (`None` for this one), in the
    /// tree rooted at `root`, the machine whose Lead shows (`None` for this one).
    pub fn shows(&self, name: &str, path: &Path, branch: &str, machine: Option<&str>, root: Option<&str>) -> bool {
        let query = self.search.trim().to_lowercase();
        if query.is_empty() {
            return self.reveals(machine, root);
        }
        let texts = [name.to_string(), path.to_string_lossy().into_owned(), branch.to_string(), machine.unwrap_or_default().to_string()];
        is_under(machine, root) && texts.iter().any(|text| text.to_lowercase().contains(&query))
    }

    /// Whether the panel shows `project` in the tree rooted at `root`, the machine whose
    /// Lead shows (`None` for this one).
    pub fn shows_project(&self, project: &ProjectEntry, root: Option<&str>) -> bool {
        let machine = project.remote().map(|remote| remote.location());
        self.shows(project.name(), project.path(), project.detail(), machine.as_deref(), root)
    }

    /// Whether the projects of `machine` (`None` for this one) show in the tree rooted at
    /// `root`: it is the root, or it is expanded and so is every machine it is reached
    /// through, up to the root.
    pub fn reveals(&self, machine: Option<&str>, root: Option<&str>) -> bool {
        if machine == root {
            return true;
        }
        match machine {
            None => false,
            Some(name) => self.is_expanded(name) && self.reveals(reached_through(name), root),
        }
    }

    /// Whether the projects and machines of the machine `name` show under it.
    pub fn is_expanded(&self, name: &str) -> bool {
        self.expanded.iter().any(|expanded| expanded == name)
    }

    /// Show the projects and machines of the machine `name` under it.
    pub fn expand(&mut self, name: &str) {
        if !self.is_expanded(name) {
            self.expanded.push(name.to_string());
        }
    }

    /// Stop showing the projects and machines of the machine `name` under it.
    pub fn collapse(&mut self, name: &str) {
        self.expanded.retain(|expanded| expanded != name);
    }

    /// Expand the machine `name`, or collapse it when it is expanded.
    pub fn toggle(&mut self, name: &str) {
        if self.is_expanded(name) {
            self.collapse(name);
        } else {
            self.expand(name);
        }
    }
}

/// Whether `machine` (`None` for this one) is `root` or reached through it.
pub fn is_under(machine: Option<&str>, root: Option<&str>) -> bool {
    root.is_none_or(|root| machine.is_some_and(|machine| is_within(machine, root)))
}

/// A project of the Projects panel.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(from = "SavedProjectForm")]
pub struct SavedProject {
    /// Its path; where it runs, for a remote project.
    pub path: PathBuf,
    /// The kind of project: a plugin's ([`crate::plugin::ProjectPlugin::kind`]), or `folder`.
    pub kind: String,
    /// What brings a remote project back.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub remote: Option<SavedRemote>,
}

/// A remote machine or project as its plugin saved it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SavedRemote {
    /// The remote plugin's kind ([`crate::plugin::remote::RemotePlugin::kind`]).
    pub plugin: String,
    /// What the plugin's `restore` (`restore_machine`, for a machine) takes.
    pub data: Value,
}

/// The ways a project has been saved: with its kind, or, before there were
/// other kinds, as the path of a .NET solution.
#[derive(Deserialize)]
#[serde(untagged)]
enum SavedProjectForm {
    Typed {
        path: PathBuf,
        kind: String,
        #[serde(default)]
        remote: Option<SavedRemote>,
    },
    Solution(PathBuf),
}

impl From<SavedProjectForm> for SavedProject {
    fn from(form: SavedProjectForm) -> Self {
        match form {
            SavedProjectForm::Typed { path, kind, remote } => SavedProject { path, kind, remote },
            SavedProjectForm::Solution(path) => SavedProject { path, kind: "dotnet".into(), remote: None },
        }
    }
}

/// One `AppState` shared by the shell and every project, so saves don't overwrite each other.
pub type SharedState = Rc<RefCell<AppState>>;

/// What is remembered of one project.
#[derive(Debug, Default, Clone, Serialize, Deserialize)]
pub struct ProjectState {
    #[serde(default)]
    pub open_files: Vec<PathBuf>,
    pub active_file: Option<PathBuf>,
    /// One-based lines with a breakpoint, per file.
    #[serde(default)]
    pub breakpoints: BTreeMap<PathBuf, Vec<usize>>,
    /// Expressions of the Debug tab's Watch section.
    #[serde(default)]
    pub watches: Vec<String>,
    /// Whether the bottom panel (the project's terminals) was hidden.
    #[serde(default)]
    pub bottom_panel_hidden: bool,
    /// The choices the project's plugin remembers (startup, configuration), beside the fields above.
    #[serde(flatten)]
    pub settings: Settings,
}

/// How a path is spelled as a key of the state's maps: as it is, but without case on
/// Windows, where paths that differ in case only name the same file.
pub fn path_key(path: &Path) -> String {
    match cfg!(windows) {
        true => path.to_string_lossy().to_lowercase(),
        false => path.to_string_lossy().into_owned(),
    }
}

/// The key of the session of chat thread `thread`'s own instance of the project at
/// `path`: beside the path's own, which the original project keeps.
fn thread_session_key(path: &Path, thread: &str) -> String {
    format!("{}#thread={thread}", path_key(path))
}

/// How code-code spelled `path` as a key before keys kept their case on every
/// platform: in lowercase.
pub fn legacy_path_key(path: &Path) -> String {
    path.to_string_lossy().to_lowercase()
}

fn state_path() -> Option<PathBuf> {
    paths::config_dir().map(|d| d.join("state.json"))
}

/// A state file that is there but cannot be used.
#[derive(Debug)]
pub struct Unreadable {
    pub path: PathBuf,
    /// Why not: reading it failed, or it is not a state code-code saved.
    pub error: String,
}

impl Unreadable {
    /// Move the file out of the way of the next save, so what it holds is kept;
    /// returns where it is now.
    pub fn set_aside(&self) -> std::io::Result<PathBuf> {
        let mut kept = self.path.with_extension("json.unreadable");
        for number in 2.. {
            match std::fs::File::create_new(&kept) {
                Ok(_) => break,
                Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => {
                    kept = self.path.with_extension(format!("json.unreadable.{number}"));
                }
                Err(error) => return Err(error),
            }
        }
        if let Err(error) = std::fs::rename(&self.path, &kept) {
            let _ = std::fs::remove_file(&kept);
            return Err(error);
        }
        Ok(kept)
    }
}

impl AppState {
    pub fn mcp_port(&self) -> u16 {
        self.mcp_port.unwrap_or(DEFAULT_MCP_PORT)
    }

    /// The state saved last, or a first start's when none was saved yet. A file that
    /// is there but cannot be read is an error, not a first start: saving a new state
    /// would replace what it holds.
    pub fn load() -> Result<Self, Unreadable> {
        // Settings from before the rename to code-code (`%APPDATA%\vsmini`).
        let legacy = || dirs::config_dir().map(|d| d.join("vsmini").join("state.json"));
        let present = |path: &PathBuf| !matches!(path.try_exists(), Ok(false));
        let saved = state_path().filter(present).or_else(|| legacy().filter(present));
        let state = match saved {
            Some(path) => Self::read(path)?,
            None => Self::first(),
        };
        Ok(Self { file: state_path(), ..state })
    }

    /// The state of a first start, saved to code-code's state file from now on.
    pub fn first_start() -> Self {
        Self { file: state_path(), ..Self::first() }
    }

    /// The state the file at `path` holds.
    fn read(path: PathBuf) -> Result<Self, Unreadable> {
        let text = match std::fs::read_to_string(&path) {
            Ok(text) => text,
            Err(error) => return Err(Unreadable { path, error: error.to_string() }),
        };
        serde_json::from_str(&text).map_err(|error| Unreadable { path, error: error.to_string() })
    }

    /// The state of a first start: what the fields' serde defaults make of nothing. It
    /// is kept in memory only: saving it writes no file.
    pub fn first() -> Self {
        serde_json::from_str("{}").unwrap_or_default()
    }

    /// Write the state file.
    pub fn save(&self) -> anyhow::Result<()> {
        match &self.file {
            Some(path) => self.write(path).with_context(|| format!("Could not write {}", path.display())),
            None => Ok(()),
        }
    }

    /// Write the state to the file at `path`. It is written beside its place and moved
    /// there once complete, so the file is the last state or this one, never half of one.
    fn write(&self, path: &Path) -> std::io::Result<()> {
        code_code_storage::save_json(path, self)
    }

    /// Write the state file, and tell the user through `events` when that fails.
    pub fn save_or_report(&self, events: &Events) {
        if let Err(error) = self.save() {
            events.emit(Event::Error { workspace: None, title: "Could not save code-code's state".to_string(), message: format!("{error:#}") });
        }
    }

    pub fn add_recent(&mut self, path: PathBuf) {
        self.recent.retain(|p| p != &path);
        self.recent.insert(0, path);
        self.recent.truncate(10);
    }

    pub fn project_mut(&mut self, path: &Path) -> &mut ProjectState {
        let key = path_key(path);
        if !self.sessions.contains_key(&key) && let Some(legacy) = self.legacy_session_key(path) && let Some(session) = self.sessions.remove(&legacy) {
            self.sessions.insert(key.clone(), session);
        }
        self.sessions.entry(key).or_default()
    }

    pub fn project(&self, path: &Path) -> Option<&ProjectState> {
        self.sessions.get(&path_key(path)).or_else(|| self.sessions.get(&self.legacy_session_key(path)?))
    }

    /// The session of chat thread `thread`'s own instance of the project at `path`.
    pub fn thread_project_mut(&mut self, path: &Path, thread: &str) -> &mut ProjectState {
        self.sessions.entry(thread_session_key(path, thread)).or_default()
    }

    /// The session of chat thread `thread`'s own instance of the project at `path`, if
    /// it has one.
    pub fn thread_project(&self, path: &Path, thread: &str) -> Option<&ProjectState> {
        self.sessions.get(&thread_session_key(path, thread))
    }

    /// The key of `path`'s session as an older code-code saved it, lowercased, when
    /// it can only be that project's: no other file is spelled that way.
    fn legacy_session_key(&self, path: &Path) -> Option<String> {
        let legacy = legacy_path_key(path);
        let theirs = legacy != path_key(path) && self.sessions.contains_key(&legacy) && !Path::new(&legacy).exists();
        theirs.then_some(legacy)
    }
}

/// What is remembered of how the window shows the engine. Each change says whether it
/// changed anything; saving it and telling the frontends is the caller's.
impl AppState {
    /// Whether the window shows its Projects panel.
    pub fn projects_panel_visible(&self) -> bool {
        !self.projects_hidden
    }

    /// Show the window's Projects panel, or hide it.
    pub fn set_projects_panel_visible(&mut self, visible: bool) -> bool {
        replace(&mut self.projects_hidden, !visible)
    }

    /// Show the window's Projects panel when it is hidden, else hide it.
    pub fn toggle_projects_panel(&mut self) {
        self.projects_hidden = !self.projects_hidden;
    }

    /// Whether the window shows its Lead panel.
    pub fn lead_panel_visible(&self) -> bool {
        !self.lead_hidden
    }

    /// Show the window's Lead panel, or hide it.
    pub fn set_lead_panel_visible(&mut self, visible: bool) -> bool {
        replace(&mut self.lead_hidden, !visible)
    }

    /// Show the window's Lead panel when it is hidden, else hide it.
    pub fn toggle_lead_panel(&mut self) {
        self.lead_hidden = !self.lead_hidden;
    }

    /// The thread the chat of `owner` of folder `dir` on `machine` (this one for `None`)
    /// showed last; `None` when it showed its list of threads.
    pub fn chat_thread(&self, machine: Option<&str>, dir: &str, owner: &ChatOwner) -> Option<String> {
        self.kept_chat(machine, dir, owner).shown
    }

    /// Remember that the chat of `owner` of folder `dir` on `machine` shows `thread`, or
    /// its list of threads for `None`.
    pub fn set_chat_thread(&mut self, machine: Option<&str>, dir: &str, owner: &ChatOwner, thread: Option<String>) {
        self.change_chat(machine, dir, owner, |chat| chat.shown = thread);
    }

    /// The thread the project at `project` on `machine` (this one for `None`) showed
    /// last with its workspace.
    pub fn thread_selection(&self, machine: Option<&str>, project: &Path) -> Option<String> {
        self.selection_of(machine, project).and_then(|selection| selection.thread.clone())
    }

    /// Remember that the project at `project` on `machine` shows `thread` with its
    /// workspace, or its original workspace for `None`.
    pub fn set_thread_selection(&mut self, machine: Option<&str>, project: &Path, thread: Option<String>) -> bool {
        self.change_selection(machine, project, |selection| selection.thread = thread)
    }

    /// Whether the rows of the threads at work of the project at `project` on `machine`
    /// are folded under its row.
    pub fn thread_rows_collapsed(&self, machine: Option<&str>, project: &Path) -> bool {
        self.selection_of(machine, project).is_some_and(|selection| selection.collapsed)
    }

    /// Fold the rows of the threads at work of the project at `project` on `machine`
    /// under its row, or unfold them.
    pub fn toggle_thread_rows(&mut self, machine: Option<&str>, project: &Path) {
        self.change_selection(machine, project, |selection| selection.collapsed = !selection.collapsed);
    }

    /// What is kept of the project at `project` on `machine`.
    fn selection_of(&self, machine: Option<&str>, project: &Path) -> Option<&ThreadSelection> {
        self.thread_selections.iter().find(|selection| selection.machine.as_deref() == machine && paths::same_path(&selection.project, project))
    }

    /// Change what is kept of the project at `project` on `machine` as `change` does,
    /// and say whether it changed; nothing is kept of a project left as it starts.
    fn change_selection(&mut self, machine: Option<&str>, project: &Path, change: impl FnOnce(&mut ThreadSelection)) -> bool {
        let before = self.selection_of(machine, project).cloned();
        let mut selection = before.clone().unwrap_or_else(|| ThreadSelection { machine: machine.map(str::to_string), project: project.to_path_buf(), thread: None, collapsed: false });
        change(&mut selection);
        let kept = (selection.thread.is_some() || selection.collapsed).then_some(selection);
        if kept == before {
            return false;
        }
        self.thread_selections.retain(|selection| selection.machine.as_deref() != machine || !paths::same_path(&selection.project, project));
        self.thread_selections.extend(kept);
        true
    }

    /// The threads the chat of folder `dir` on `machine` (this one for `None`) started
    /// in other folders.
    pub fn chat_threads_elsewhere(&self, machine: Option<&str>, dir: &str) -> Vec<String> {
        self.chat_threads_elsewhere
            .iter()
            .filter(|elsewhere| elsewhere.machine.as_deref() == machine && elsewhere.dir == dir)
            .map(|elsewhere| elsewhere.thread.clone())
            .collect()
    }

    /// The folder of the chat on `machine` (this one for `None`) that started `thread` in
    /// another folder, if one did.
    pub fn chat_of_thread_elsewhere(&self, machine: Option<&str>, thread: &str) -> Option<&str> {
        self.chat_threads_elsewhere
            .iter()
            .find(|elsewhere| elsewhere.machine.as_deref() == machine && elsewhere.thread == thread)
            .map(|elsewhere| elsewhere.dir.as_str())
    }

    /// Remember that the chat of folder `dir` on `machine` started `thread` in another folder.
    pub fn add_chat_thread_elsewhere(&mut self, machine: Option<&str>, dir: &str, thread: String) {
        let elsewhere = ChatThreadElsewhere { machine: machine.map(str::to_string), dir: dir.to_string(), thread };
        if !self.chat_threads_elsewhere.contains(&elsewhere) {
            self.chat_threads_elsewhere.push(elsewhere);
        }
    }

    /// The active threads of the chat of `owner` of folder `dir` on `machine` (this one
    /// for `None`), in the order they became active.
    pub fn active_chat_threads(&self, machine: Option<&str>, dir: &str, owner: &ChatOwner) -> Vec<KeptActiveThread> {
        self.kept_chat(machine, dir, owner).active
    }

    /// Make `threads` the active threads of the chat of `owner` of folder `dir` on
    /// `machine`, in their order; the other chats' stay as they are.
    pub fn set_active_chat_threads(&mut self, machine: Option<&str>, dir: &str, owner: &ChatOwner, threads: Vec<KeptActiveThread>) {
        self.change_chat(machine, dir, owner, |chat| chat.active = threads);
    }

    /// What the chat of `owner` of folder `dir` on `machine` keeps.
    fn kept_chat(&self, machine: Option<&str>, dir: &str, owner: &ChatOwner) -> KeptChat {
        self.chats.get(&machine.map(str::to_string), dir, owner, || self.folder_chat(machine, dir))
    }

    /// Change what the chat of `owner` of folder `dir` on `machine` keeps as `change` says.
    fn change_chat(&mut self, machine: Option<&str>, dir: &str, owner: &ChatOwner, change: impl FnOnce(&mut KeptChat)) {
        let folder_chat = self.folder_chat(machine, dir);
        self.chats.change(&machine.map(str::to_string), dir, owner, || folder_chat, change);
    }

    /// What the chat of folder `dir` on `machine` kept before chats were told apart by
    /// owner.
    fn folder_chat(&self, machine: Option<&str>, dir: &str) -> KeptChat {
        let of_folder = |kept_machine: &Option<String>, kept_dir: &str| kept_machine.as_deref() == machine && kept_dir == dir;
        KeptChat {
            shown: self.chat_threads.iter().find(|shown| of_folder(&shown.machine, &shown.dir)).map(|shown| shown.thread.clone()),
            active: self
                .active_chat_threads
                .iter()
                .filter(|active| of_folder(&active.machine, &active.dir))
                .map(|active| KeptActiveThread { thread: active.thread.clone(), unread: active.unread, touched_at_ms: active.touched_at_ms })
                .collect(),
        }
    }

    /// What the user last picked in the chat of folder `dir` on `machine` (this one for
    /// `None`), if they picked anything there.
    pub fn chat_agent_choice(&self, machine: Option<&str>, dir: &str) -> Option<ChatAgentChoice> {
        self.chat_agent_choices.iter().find(|choice| choice.machine.as_deref() == machine && choice.dir == dir).cloned()
    }

    /// Remember `choice` for its chat, in place of what was picked there before.
    pub fn set_chat_agent_choice(&mut self, choice: ChatAgentChoice) {
        self.chat_agent_choices.retain(|had| had.machine != choice.machine || had.dir != choice.dir);
        self.chat_agent_choices.push(choice);
    }

    /// Show the window's Chat panel, or hide it.
    pub fn show_chat(&mut self, shown: bool) -> bool {
        replace(&mut self.chat_shown, shown)
    }

    /// Whether the window shows its right panel (Explorer, Search, Changes).
    pub fn right_panel_visible(&self) -> bool {
        !self.right_panel_hidden
    }

    /// Show the window's right panel, or hide it.
    pub fn set_right_panel_visible(&mut self, visible: bool) -> bool {
        replace(&mut self.right_panel_hidden, !visible)
    }

    /// Show the window's right panel when it is hidden, else hide it.
    pub fn toggle_right_panel(&mut self) {
        self.right_panel_hidden = !self.right_panel_hidden;
    }

    /// Whether the window shows its editor area (the open files and the terminal panel).
    pub fn editor_area_visible(&self) -> bool {
        !self.editor_area_hidden
    }

    /// Show the window's editor area, or hide it, as the user asks: it stays as it is
    /// when its tabs close. Whether it was hidden.
    pub fn set_editor_area_visible(&mut self, visible: bool) -> bool {
        self.editor_area_shown_for_tabs = false;
        replace(&mut self.editor_area_hidden, !visible)
    }

    /// Show the window's editor area when it is hidden, else hide it, as the user asks.
    pub fn toggle_editor_area(&mut self) {
        self.editor_area_shown_for_tabs = false;
        self.editor_area_hidden = !self.editor_area_hidden;
    }

    /// Show the window's editor area for a tab opening in it, to hide it again once its
    /// last tab closes when it was hidden. Whether it was hidden.
    pub fn show_editor_area_for_tabs(&mut self) -> bool {
        if !self.editor_area_hidden {
            return false;
        }
        self.editor_area_hidden = false;
        self.editor_area_shown_for_tabs = true;
        true
    }

    /// Hide the window's editor area, its last tab closed, when it shows only for its
    /// tabs. Whether it hid.
    pub fn hide_editor_area_left_empty(&mut self) -> bool {
        if !replace(&mut self.editor_area_shown_for_tabs, false) {
            return false;
        }
        self.editor_area_hidden = true;
        true
    }

    /// The tab the window's right panel shows.
    pub fn right_panel_tab(&self) -> RightPanelTab {
        self.right_panel_tab.unwrap_or_default()
    }

    /// Show `tab` in the window's right panel, showing the panel too.
    pub fn show_right_panel_tab(&mut self, tab: RightPanelTab) -> bool {
        let chosen = replace(&mut self.right_panel_tab, Some(tab));
        let shown = replace(&mut self.right_panel_hidden, false);
        chosen || shown
    }

    /// Lay out the changed files in the window's Changes panel as `layout` says.
    pub fn set_changes_layout(&mut self, layout: ChangesLayout) -> bool {
        replace(&mut self.changes_layout, layout)
    }
}

/// Put `value` in `slot`, and say whether that changed it.
fn replace<T: PartialEq>(slot: &mut T, value: T) -> bool {
    if *slot == value {
        return false;
    }
    *slot = value;
    true
}

#[cfg(test)]
mod tests {
    use std::path::{Path, PathBuf};

    use serde_json::json;

    use super::{ActiveChatThread, AppState, ChatAgentChoice, ChatThread, ProjectsView, SavedProject};
    use crate::kept_chats::{ChatOwner, KeptActiveThread};

    /// An empty folder for the state file of the test `name`.
    fn folder(name: &str) -> PathBuf {
        let folder = std::env::temp_dir().join(format!("code-code-state-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&folder);
        std::fs::create_dir_all(&folder).unwrap();
        folder
    }

    #[test]
    fn a_saved_state_reads_back_and_leaves_nothing_beside_it() {
        let folder = folder("saved");
        let path = folder.join("state.json");
        let state = AppState { recent: vec![PathBuf::from("/src/Api.slnx")], ..AppState::first() };
        state.write(&path).unwrap();
        state.write(&path).unwrap();
        assert_eq!(AppState::read(path).unwrap().recent, state.recent);
        assert_eq!(std::fs::read_dir(&folder).unwrap().count(), 1);
        std::fs::remove_dir_all(folder).unwrap();
    }

    #[test]
    fn each_chat_keeps_its_own_active_threads() {
        let active = |thread: &str| KeptActiveThread { thread: thread.into(), unread: false, touched_at_ms: 1000 };
        let api = ChatOwner::Project("/src/api/Api.slnx".into());
        let mut state = AppState::first();
        state.set_active_chat_threads(None, "/src/api", &api, vec![active("first"), active("second")]);
        state.set_active_chat_threads(Some("workpc"), "/src/api", &api, vec![active("remote")]);
        state.set_active_chat_threads(None, "/src/api", &api, vec![active("second")]);
        assert_eq!(state.active_chat_threads(None, "/src/api", &api), vec![active("second")]);
        assert_eq!(state.active_chat_threads(Some("workpc"), "/src/api", &api), vec![active("remote")]);
        assert_eq!(state.active_chat_threads(None, "/src/api", &ChatOwner::Lead), vec![]);
        assert_eq!(state.active_chat_threads(None, "/elsewhere", &api), vec![]);
    }

    /// What a folder's chat kept before chats were told apart by owner is where each
    /// chat of the folder starts, and stays for the others.
    #[test]
    fn the_chats_of_two_solutions_of_a_folder_start_from_its_old_chat() {
        let mut state = AppState::first();
        state.chat_threads.push(ChatThread { machine: None, dir: "/src".into(), thread: "old".into() });
        state.active_chat_threads.push(ActiveChatThread { machine: None, dir: "/src".into(), thread: "a".into(), unread: true, touched_at_ms: 5 });
        let (api, web) = (ChatOwner::Project("/src/Api.slnx".into()), ChatOwner::Project("/src/Web.slnx".into()));
        state.set_chat_thread(None, "/src", &api, None);
        state.set_active_chat_threads(None, "/src", &api, Vec::new());
        assert_eq!(state.chat_thread(None, "/src", &api), None);
        assert_eq!(state.active_chat_threads(None, "/src", &api), vec![]);
        assert_eq!(state.chat_thread(None, "/src", &web).as_deref(), Some("old"));
        assert_eq!(state.active_chat_threads(None, "/src", &web), vec![KeptActiveThread { thread: "a".into(), unread: true, touched_at_ms: 5 }]);
    }

    #[test]
    fn each_chat_remembers_only_its_last_agent_choice() {
        let choice = |machine: Option<&str>, model: &str| ChatAgentChoice {
            machine: machine.map(str::to_string),
            dir: "/src/api".into(),
            agent: "claude".into(),
            model: Some(model.into()),
            effort: None,
            permission_mode: Some("auto".into()),
        };
        let mut state = AppState::first();
        state.set_chat_agent_choice(choice(None, "opus"));
        state.set_chat_agent_choice(choice(Some("workpc"), "sonnet"));
        state.set_chat_agent_choice(choice(None, "haiku"));
        assert_eq!(state.chat_agent_choice(None, "/src/api"), Some(choice(None, "haiku")));
        assert_eq!(state.chat_agent_choice(Some("workpc"), "/src/api"), Some(choice(Some("workpc"), "sonnet")));
        assert_eq!(state.chat_agent_choice(None, "/elsewhere"), None);
        assert_eq!(state.chat_agent_choices.len(), 2);
    }

    #[test]
    fn each_chat_remembers_its_own_thread_until_its_list_shows() {
        let api = ChatOwner::Project("/src/api".into());
        let mut state = AppState::first();
        state.set_chat_thread(None, "/home/me", &ChatOwner::Lead, Some("lead".into()));
        state.set_chat_thread(Some("workpc"), "/home/me", &ChatOwner::Lead, Some("remote".into()));
        state.set_chat_thread(None, "/src/api", &api, Some("first".into()));
        state.set_chat_thread(None, "/src/api", &api, Some("second".into()));
        assert_eq!(state.chat_thread(None, "/home/me", &ChatOwner::Lead).as_deref(), Some("lead"));
        assert_eq!(state.chat_thread(Some("workpc"), "/home/me", &ChatOwner::Lead).as_deref(), Some("remote"));
        assert_eq!(state.chat_thread(None, "/src/api", &api).as_deref(), Some("second"));
        assert_eq!(state.chat_thread(None, "/src/api", &ChatOwner::Lead), None);
        state.set_chat_thread(None, "/src/api", &api, None);
        assert_eq!(state.chat_thread(None, "/src/api", &api), None);
    }

    #[test]
    fn each_chat_lists_the_threads_it_started_elsewhere() {
        let mut state = AppState::first();
        state.add_chat_thread_elsewhere(None, "/home/me", "mockups".into());
        state.add_chat_thread_elsewhere(None, "/home/me", "mockups".into());
        state.add_chat_thread_elsewhere(Some("workpc"), "/home/me", "remote".into());
        assert_eq!(state.chat_threads_elsewhere(None, "/home/me"), ["mockups"]);
        assert_eq!(state.chat_threads_elsewhere(Some("workpc"), "/home/me"), ["remote"]);
        assert!(state.chat_threads_elsewhere(None, "/src/api").is_empty());
        assert_eq!(state.chat_of_thread_elsewhere(None, "mockups"), Some("/home/me"));
        assert_eq!(state.chat_of_thread_elsewhere(None, "remote"), None);
    }

    #[test]
    fn the_editor_area_shows_unless_it_was_hidden() {
        let mut state: AppState = serde_json::from_str("{}").unwrap();
        assert!(state.editor_area_visible());
        state.toggle_editor_area();
        let saved: AppState = serde_json::from_str(&serde_json::to_string(&state).unwrap()).unwrap();
        assert!(!saved.editor_area_visible());
        assert!(state.set_editor_area_visible(true));
        assert!(state.editor_area_visible());
    }

    #[test]
    fn the_editor_area_shown_for_a_tab_hides_with_its_last_tab_unless_the_user_showed_it() {
        let mut state: AppState = serde_json::from_str("{}").unwrap();
        assert!(!state.show_editor_area_for_tabs());
        assert!(!state.hide_editor_area_left_empty());
        assert!(state.editor_area_visible());

        state.toggle_editor_area();
        assert!(state.show_editor_area_for_tabs());
        assert!(state.editor_area_visible());
        assert!(state.hide_editor_area_left_empty());
        assert!(!state.editor_area_visible());

        assert!(state.show_editor_area_for_tabs());
        state.toggle_editor_area();
        state.toggle_editor_area();
        assert!(!state.hide_editor_area_left_empty());
        assert!(state.editor_area_visible());
    }

    #[test]
    fn a_state_that_cannot_be_read_is_set_aside_as_it_is() {
        let folder = folder("unreadable");
        let path = folder.join("state.json");
        std::fs::write(&path, "{ \"recent\": [").unwrap();
        let unreadable = AppState::read(path.clone()).unwrap_err();
        let kept = unreadable.set_aside().unwrap();
        assert!(!path.exists());
        std::fs::write(&path, "broken again").unwrap();
        let second = AppState::read(path.clone()).unwrap_err().set_aside().unwrap();
        assert_ne!(kept, second);
        assert_eq!(std::fs::read_to_string(second).unwrap(), "broken again");
        assert_eq!(std::fs::read_to_string(kept).unwrap(), "{ \"recent\": [");
        std::fs::remove_dir_all(folder).unwrap();
    }

    #[test]
    fn a_project_keeps_the_thread_it_showed_and_its_folded_threads_apart() {
        let older: AppState = serde_json::from_value(json!({ "thread_selections": [{ "project": "/src/app.sln", "thread": "t1" }] })).unwrap();
        let mut state = older;
        let app = Path::new("/src/app.sln");
        assert_eq!(state.thread_selection(None, app).as_deref(), Some("t1"));
        assert!(!state.thread_rows_collapsed(None, app));

        state.toggle_thread_rows(None, app);
        assert!(state.set_thread_selection(None, app, None));
        assert!(state.thread_rows_collapsed(None, app), "showing the original leaves the rows folded");
        assert_eq!(state.thread_selection(None, app), None);
        assert!(!state.thread_rows_collapsed(Some("workpc"), app), "another machine's project is another");

        state.toggle_thread_rows(None, app);
        assert!(state.thread_selections.is_empty(), "nothing is kept of a project left as it starts");
    }

    #[test]
    fn the_projects_view_narrows_by_search_across_machines() {
        let path = PathBuf::from("/src/Api.slnx");
        let search = |text: &str| ProjectsView { search: text.into(), ..ProjectsView::default() };
        assert!(search(" API ").shows("Api", &path, "main", None, None));
        assert!(search("feature/x").shows("Web", &PathBuf::from("/w"), "feature/x", Some("workpc"), None));
        assert!(search("buildbox").shows("Web", &PathBuf::from("/w"), "", Some("workpc/buildbox"), None));
        assert!(!search("nope").shows("Api", &path, "main", Some("workpc"), None));
        assert!(!search("Api").shows("Api", &path, "main", None, Some("workpc")));
        assert!(search("Api").shows("Api", &path, "main", Some("workpc/buildbox"), Some("workpc")));
    }

    #[test]
    fn a_machines_projects_show_once_it_and_the_machines_up_to_the_root_are_expanded() {
        let path = PathBuf::from("/src/Api.slnx");
        let expanded = |names: &[&str]| ProjectsView { expanded: names.iter().map(|name| name.to_string()).collect(), ..ProjectsView::default() };
        assert!(expanded(&[]).shows("Api", &path, "main", None, None));
        assert!(!expanded(&[]).shows("Api", &path, "main", Some("workpc"), None));
        assert!(expanded(&["workpc"]).shows("Api", &path, "main", Some("workpc"), None));
        assert!(!expanded(&["workpc/buildbox"]).shows("Api", &path, "main", Some("workpc/buildbox"), None));
        assert!(expanded(&["workpc", "workpc/buildbox"]).shows("Api", &path, "main", Some("workpc/buildbox"), None));
        assert!(expanded(&[]).shows("Api", &path, "main", Some("workpc"), Some("workpc")));
        assert!(!expanded(&["workpc"]).shows("Api", &path, "main", None, Some("workpc")));
        assert!(expanded(&["workpc/buildbox"]).shows("Api", &path, "main", Some("workpc/buildbox"), Some("workpc")));
    }

    #[test]
    fn projects_load_with_their_kind_or_as_solutions() {
        let json = r#"{ "projects": ["/src/App.slnx", { "path": "/src/docs", "kind": "folder" }] }"#;
        let state: AppState = serde_json::from_str(json).unwrap();
        assert_eq!(state.projects, vec![
            SavedProject { path: PathBuf::from("/src/App.slnx"), kind: "dotnet".into(), remote: None },
            SavedProject { path: PathBuf::from("/src/docs"), kind: "folder".into(), remote: None },
        ]);
        let saved: AppState = serde_json::from_str(&serde_json::to_string(&state).unwrap()).unwrap();
        assert_eq!(saved.projects, state.projects);
    }

    #[test]
    fn plugin_choices_round_trip_beside_the_session() {
        let json = r#"{ "solutions": { "/src/app.slnx": { "configuration": "Release", "startup": "Api", "open_files": ["/src/a.cs"] } } }"#;
        let state: AppState = serde_json::from_str(json).unwrap();
        let session = state.project(std::path::Path::new("/src/App.slnx")).unwrap();
        assert_eq!(session.open_files, vec![PathBuf::from("/src/a.cs")]);
        assert_eq!(session.settings["configuration"], json!("Release"));
        let saved: serde_json::Value = serde_json::to_value(&state).unwrap();
        assert_eq!(saved["solutions"]["/src/app.slnx"]["startup"], json!("Api"));
    }

    #[test]
    fn projects_whose_paths_differ_in_case_only_keep_sessions_of_their_own_where_case_matters() {
        let (upper, lower) = (Path::new("/src/Api"), Path::new("/src/api"));
        let mut state = AppState::first();
        state.project_mut(upper).watches.push("upper".into());
        state.project_mut(lower).watches.push("lower".into());
        let expected: &[&str] = match cfg!(windows) {
            true => &["upper", "lower"],
            false => &["upper"],
        };
        assert_eq!(state.project(upper).unwrap().watches, expected);
    }

    #[cfg(not(windows))]
    #[test]
    fn a_session_saved_under_a_lowercased_key_is_found_again() {
        let path = Path::new("/code-code-test-missing/Api");
        let mut state = AppState::first();
        state.sessions.insert("/code-code-test-missing/api".into(), super::ProjectState { watches: vec!["kept".into()], ..Default::default() });
        assert_eq!(state.project(path).unwrap().watches, ["kept"]);
        state.project_mut(path).watches.push("added".into());
        assert_eq!(state.sessions.len(), 1);
        assert_eq!(state.sessions["/code-code-test-missing/Api"].watches, ["kept", "added"]);
    }
}
