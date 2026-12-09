//! Settings remembered between sessions (last solution, per-solution choices).

use std::cell::RefCell;
use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};
use std::rc::Rc;

use serde::{Deserialize, Serialize};

use crate::project::ProjectKind;

/// The port the MCP server listens on when the state names none.
pub const DEFAULT_MCP_PORT: u16 = 47811;

#[derive(Debug, Default, Clone, Serialize, Deserialize)]
pub struct AppState {
    #[serde(default)]
    pub recent: Vec<PathBuf>,
    #[serde(default)]
    pub solutions: HashMap<String, SolutionState>,
    /// Solutions listed in the Projects panel, in display order.
    #[serde(default)]
    pub projects: Vec<SavedProject>,
    pub active_project: Option<PathBuf>,
    /// Width of the Projects panel, in pixels.
    pub projects_width: Option<f32>,
    /// Port of the MCP server (`http://127.0.0.1:<port>/mcp`).
    pub mcp_port: Option<u16>,
}

/// A project of the Projects panel.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(from = "SavedProjectForm")]
pub struct SavedProject {
    pub path: PathBuf,
    pub kind: ProjectKind,
}

/// The ways a project has been saved: with its kind, or, before there were
/// other kinds, as the path of a .NET solution.
#[derive(Deserialize)]
#[serde(untagged)]
enum SavedProjectForm {
    Typed { path: PathBuf, kind: ProjectKind },
    Solution(PathBuf),
}

impl From<SavedProjectForm> for SavedProject {
    fn from(form: SavedProjectForm) -> Self {
        match form {
            SavedProjectForm::Typed { path, kind } => SavedProject { path, kind },
            SavedProjectForm::Solution(path) => SavedProject { path, kind: ProjectKind::DotNet },
        }
    }
}

/// One `AppState` shared by the shell and every project, so saves don't overwrite each other.
pub type SharedState = Rc<RefCell<AppState>>;

#[derive(Debug, Default, Clone, Serialize, Deserialize)]
pub struct SolutionState {
    pub configuration: Option<String>,
    /// Name of a `.slnLaunch` profile, or `project:<path>` for one project.
    pub startup: Option<String>,
    #[serde(default)]
    pub open_files: Vec<PathBuf>,
    pub active_file: Option<PathBuf>,
    /// Chosen launchSettings profile per project path.
    #[serde(default)]
    pub run_profiles: HashMap<String, String>,
    /// One-based lines with a breakpoint, per file.
    #[serde(default)]
    pub breakpoints: BTreeMap<PathBuf, Vec<usize>>,
    /// Expressions of the Debug tab's Watch section.
    #[serde(default)]
    pub watches: Vec<String>,
}

impl SolutionState {
    /// The launchSettings profile chosen for a project, if one was.
    pub fn run_profile(&self, project: &Path) -> Option<&String> {
        self.run_profiles.get(&key(project))
    }

    pub fn set_run_profile(&mut self, project: &Path, profile: String) {
        self.run_profiles.insert(key(project), profile);
    }
}

/// How a path is spelled as a key of the state's maps (Windows paths differ in case only).
fn key(path: &Path) -> String {
    path.to_string_lossy().to_lowercase()
}

fn state_path() -> Option<PathBuf> {
    dirs::config_dir().map(|d| d.join("code-code").join("state.json"))
}

impl AppState {
    pub fn mcp_port(&self) -> u16 {
        self.mcp_port.unwrap_or(DEFAULT_MCP_PORT)
    }

    pub fn load() -> Self {
        // Settings from before the rename to code-code (`%APPDATA%\vsmini`).
        let legacy = || dirs::config_dir().map(|d| d.join("vsmini").join("state.json"));
        state_path()
            .and_then(|p| std::fs::read_to_string(p).ok())
            .or_else(|| legacy().and_then(|p| std::fs::read_to_string(p).ok()))
            .and_then(|t| serde_json::from_str(&t).ok())
            .unwrap_or_default()
    }

    pub fn save(&self) {
        let Some(path) = state_path() else { return };
        if let Some(dir) = path.parent() {
            let _ = std::fs::create_dir_all(dir);
        }
        if let Ok(json) = serde_json::to_string_pretty(self) {
            let _ = std::fs::write(path, json);
        }
    }

    pub fn add_recent(&mut self, path: PathBuf) {
        self.recent.retain(|p| p != &path);
        self.recent.insert(0, path);
        self.recent.truncate(10);
    }

    pub fn solution_mut(&mut self, path: &Path) -> &mut SolutionState {
        self.solutions.entry(key(path)).or_default()
    }

    pub fn solution(&self, path: &Path) -> Option<&SolutionState> {
        self.solutions.get(&key(path))
    }
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use super::{AppState, SavedProject};
    use crate::project::ProjectKind;

    #[test]
    fn projects_load_with_their_kind_or_as_solutions() {
        let json = r#"{ "projects": ["/src/App.slnx", { "path": "/src/docs", "kind": "folder" }] }"#;
        let state: AppState = serde_json::from_str(json).unwrap();
        assert_eq!(state.projects, vec![
            SavedProject { path: PathBuf::from("/src/App.slnx"), kind: ProjectKind::DotNet },
            SavedProject { path: PathBuf::from("/src/docs"), kind: ProjectKind::Folder },
        ]);
        let saved: AppState = serde_json::from_str(&serde_json::to_string(&state).unwrap()).unwrap();
        assert_eq!(saved.projects, state.projects);
    }
}
