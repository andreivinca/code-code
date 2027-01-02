//! Settings remembered between sessions: what is listed, how the window shows it, and what
//! each project and each chat keeps.

mod chats;
mod panel;
mod sessions;
mod test_commands;
mod window;

use std::cell::RefCell;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::rc::Rc;

use anyhow::Context as _;
use serde::{Deserialize, Serialize};
use serde_json::Value;

pub use chats::{ActiveChatThread, AwaitedTests, ChatAgentChoice, ChatThread, ChatThreadElsewhere, FollowedThread, ThreadSelection};
pub use panel::{Panel, Side};
pub use sessions::{ProjectState, legacy_path_key, path_key};
pub use test_commands::{AddedTestCommands, TestCommandChange};
pub use window::{ChangesLayout, RightPanelTab, WindowState};

use crate::events::{Event, Events};
use crate::kept_chats::KeptChats;
use crate::paths;
use crate::plugin::remote::{Blocked, TestsOf};

/// The port the MCP server listens on when the state names none.
pub const DEFAULT_MCP_PORT: u16 = 47811;

/// What the state file holds.
#[derive(Debug, Default, Clone, Serialize, Deserialize)]
pub struct AppState {
    /// The file the state is saved to; `None` for a state kept in memory only.
    #[serde(skip)]
    file: Option<PathBuf>,
    #[serde(default)]
    pub recent: Vec<PathBuf>,
    /// Solutions listed in the Projects panel, in display order.
    #[serde(default)]
    pub projects: Vec<SavedProject>,
    pub active_project: Option<PathBuf>,
    /// The session of each project, by its path ([`path_key`]); called `solutions` in the
    /// file since .NET solutions were the only projects.
    #[serde(default, rename = "solutions")]
    pub sessions: HashMap<String, ProjectState>,
    /// The other machines added, in the order they were added.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub machines: Vec<SavedRemote>,
    /// The code-codes kept out, in the order they were blocked.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub blocked: Vec<Blocked>,
    /// Whether this machine runs the tests of the machines that reach it.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub test_machine: bool,
    /// How the window shows the engine.
    #[serde(flatten)]
    pub window: WindowState,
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
    /// The threads agents of this machine's threads sent work to, each to be told when
    /// its own is done or needs an answer.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub followed_threads: Vec<FollowedThread>,
    /// The test runs agents of this machine's threads asked for, each to be told of once it ends.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub awaited_tests: Vec<AwaitedTests>,
    /// The thread each project showed last with the workspace it works in; a project
    /// not here showed its original workspace.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub thread_selections: Vec<ThreadSelection>,
    /// Port of the MCP server (`http://127.0.0.1:<port>/mcp`).
    pub mcp_port: Option<u16>,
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
    /// Whose project it is a copy of, when a machine sent it to have its tests run.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tests_of: Option<TestsOf>,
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
        #[serde(default)]
        tests_of: Option<TestsOf>,
    },
    Solution(PathBuf),
}

impl From<SavedProjectForm> for SavedProject {
    fn from(form: SavedProjectForm) -> Self {
        match form {
            SavedProjectForm::Typed { path, kind, remote, tests_of } => SavedProject { path, kind, remote, tests_of },
            SavedProjectForm::Solution(path) => SavedProject { path, kind: "dotnet".into(), remote: None, tests_of: None },
        }
    }
}

/// One `AppState` shared by the shell and every project, so saves don't overwrite each other.
pub type SharedState = Rc<RefCell<AppState>>;

fn state_path() -> Option<PathBuf> {
    file_of("state")
}

/// The state file called `name`.
fn file_of(name: &str) -> Option<PathBuf> {
    paths::config_dir().map(|dir| dir.join(name).with_extension("json"))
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
    /// The port the MCP server listens on when it is free
    /// ([`Ide::mcp_port`](crate::Ide::mcp_port) says where it does).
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

    /// The state the UI called `ui` saved last in its own file, its layout and what it had
    /// open; the first time, what the engine's own state has of them. The port of the MCP
    /// server is always the engine's.
    pub fn load_of(ui: &str) -> Result<Self, Unreadable> {
        Self::of_ui(Self::load(), file_of(ui))
    }

    /// What [`Self::load_of`] makes of the engine's state as it was read and the UI's `file`.
    fn of_ui(engine: Result<Self, Unreadable>, file: Option<PathBuf>) -> Result<Self, Unreadable> {
        let mcp_port = engine.as_ref().map_or(None, |engine| engine.mcp_port);
        let state = match file.clone().filter(|path| !matches!(path.try_exists(), Ok(false))) {
            Some(path) => Self::read(path)?,
            None => engine.unwrap_or_else(|_| Self::first()),
        };
        Ok(Self { file, mcp_port, ..state })
    }

    /// The state of a first start, saved to code-code's state file from now on.
    pub fn first_start() -> Self {
        Self { file: state_path(), ..Self::first() }
    }

    /// The same state, kept in memory only from now on: saving it writes no file.
    pub fn in_memory(self) -> Self {
        Self { file: None, ..self }
    }

    /// The state the file at `path` holds.
    fn read(path: PathBuf) -> Result<Self, Unreadable> {
        let text = match std::fs::read_to_string(&path) {
            Ok(text) => text,
            Err(error) => return Err(Unreadable { path, error: error.to_string() }),
        };
        serde_json::from_str(&text).map_err(|error| Unreadable { path, error: error.to_string() })
    }

    /// The state of a first start: nothing listed, in a window laid out as
    /// [`WindowState::first`] says. It is kept in memory only: saving it writes no file.
    pub fn first() -> Self {
        Self { window: WindowState::first(), ..Self::default() }
    }

    /// The folder of the file the state is saved to; `None` for a state kept in memory only.
    pub fn folder(&self) -> Option<&Path> {
        self.file.as_deref()?.parent()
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
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use serde_json::json;

    use super::{AppState, SavedProject};
    use crate::testing::Scratch;

    #[test]
    fn a_saved_state_reads_back_and_leaves_nothing_beside_it() {
        let folder = Scratch::new("state-saved");
        let path = folder.0.join("state.json");
        let state = AppState { recent: vec![PathBuf::from("/src/Api.slnx")], ..AppState::first() };
        state.write(&path).unwrap();
        state.write(&path).unwrap();
        assert_eq!(AppState::read(path).unwrap().recent, state.recent);
        assert_eq!(std::fs::read_dir(&folder.0).unwrap().count(), 1);
    }

    #[test]
    fn a_ui_starts_from_the_engines_state_then_keeps_its_own() {
        let folder = Scratch::new("state-of-a-ui");
        let file = Some(folder.0.join("tui.json"));
        let engine = |recent: &str, port| Ok(AppState { recent: vec![PathBuf::from(recent)], mcp_port: Some(port), ..AppState::first() });
        let first = AppState::of_ui(engine("/src/a", 1), file.clone()).unwrap();
        assert_eq!((first.recent.clone(), first.mcp_port), (vec![PathBuf::from("/src/a")], Some(1)));
        first.save().unwrap();
        let next = AppState::of_ui(engine("/src/b", 2), file).unwrap();
        assert_eq!((next.recent, next.mcp_port), (vec![PathBuf::from("/src/a")], Some(2)));
    }

    #[test]
    fn the_state_file_keeps_its_format() {
        let file = json!({
            "recent": ["/src/Api.slnx"],
            "solutions": {
                "/src/api": {
                    "open_files": ["/src/api/a.cs"],
                    "active_file": "/src/api/a.cs",
                    "breakpoints": { "/src/api/a.cs": [3, 8] },
                    "watches": ["count"],
                    "bottom_panel_hidden": true,
                    "configuration": "Release",
                },
            },
            "projects": [{ "path": "/src/api", "kind": "folder" }, { "path": "/srv", "kind": "folder", "remote": { "plugin": "code-code", "data": { "host": "workpc" } } }],
            "active_project": "/src/api",
            "projects_width": 220.5,
            "projects_hidden": true,
            "lead_width": 420.0,
            "lead_hidden": true,
            "lead_machine": "workpc",
            "chat_width": 460.0,
            "chat_shown": true,
            "chats": [{ "machine": null, "dir": "/src/api", "owner": { "project": "/src/api" }, "shown": "t1", "active": [{ "thread": "t1", "unread": true, "touched_at_ms": 5 }] }],
            "chat_threads": [{ "dir": "/src", "thread": "old" }],
            "active_chat_threads": [{ "machine": "workpc", "dir": "/src", "thread": "a", "unread": false, "touched_at_ms": 7 }],
            "chat_agent_choices": [{ "dir": "/src/api", "agent": "claude", "model": "opus", "effort": "high", "permission_mode": "auto" }],
            "chat_threads_elsewhere": [{ "dir": "/home/me", "thread": "mockups" }],
            "followed_threads": [{ "by": "lead", "machine": "workpc", "thread": "t2", "started": true, "after_turn": "turn-1", "told": ["r1"] }],
            "awaited_tests": [{ "by": "lead", "run": "7" }],
            "thread_selections": [{ "project": "/src/api", "thread": "t1" }],
            "bottom_panel_height": 240.0,
            "results_height": 180.0,
            "right_panel_width": 340.0,
            "right_panel_tab": "changes",
            "right_panel_hidden": true,
            "editor_area_hidden": true,
            "editor_area_shown_for_tabs": true,
            "changes_layout": "list",
            "mcp_port": 47812,
            "machines": [{ "plugin": "code-code", "data": { "host": "workpc" } }],
        });
        let state: AppState = serde_json::from_value(file.clone()).unwrap();
        assert_eq!(serde_json::to_value(&state).unwrap(), file);
    }

    #[test]
    fn a_first_starts_state_keeps_its_format() {
        let file = json!({
            "recent": [],
            "solutions": {},
            "projects": [],
            "active_project": null,
            "projects_width": null,
            "projects_hidden": false,
            "lead_width": null,
            "lead_hidden": true,
            "chat_width": null,
            "chat_shown": true,
            "bottom_panel_height": null,
            "results_height": null,
            "right_panel_width": null,
            "right_panel_tab": null,
            "right_panel_hidden": false,
            "editor_area_hidden": true,
            "editor_area_shown_for_tabs": false,
            "changes_layout": "tree",
            "mcp_port": null,
        });
        assert_eq!(serde_json::to_value(AppState::first()).unwrap(), file);
    }

    #[test]
    fn a_state_that_cannot_be_read_is_set_aside_as_it_is() {
        let folder = Scratch::new("state-unreadable");
        let path = folder.0.join("state.json");
        std::fs::write(&path, "{ \"recent\": [").unwrap();
        let unreadable = AppState::read(path.clone()).unwrap_err();
        let kept = unreadable.set_aside().unwrap();
        assert!(!path.exists());
        std::fs::write(&path, "broken again").unwrap();
        let second = AppState::read(path.clone()).unwrap_err().set_aside().unwrap();
        assert_ne!(kept, second);
        assert_eq!(std::fs::read_to_string(second).unwrap(), "broken again");
        assert_eq!(std::fs::read_to_string(kept).unwrap(), "{ \"recent\": [");
    }

    #[test]
    fn projects_load_with_their_kind_or_as_solutions() {
        let json = r#"{ "projects": ["/src/App.slnx", { "path": "/src/docs", "kind": "folder" }] }"#;
        let state: AppState = serde_json::from_str(json).unwrap();
        assert_eq!(state.projects, vec![
            SavedProject { path: PathBuf::from("/src/App.slnx"), kind: "dotnet".into(), remote: None, tests_of: None },
            SavedProject { path: PathBuf::from("/src/docs"), kind: "folder".into(), remote: None, tests_of: None },
        ]);
        let saved: AppState = serde_json::from_str(&serde_json::to_string(&state).unwrap()).unwrap();
        assert_eq!(saved.projects, state.projects);
    }
}
