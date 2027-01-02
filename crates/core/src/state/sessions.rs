//! What is remembered of each project between sessions: its open files, breakpoints,
//! watches, and the choices its plugin keeps.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use super::{AddedTestCommands, AppState};
use crate::plugin::Settings;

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
    /// The test machine its tests run on, by its name from the project's machine; `None` for
    /// that one itself.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub test_machine: Option<String>,
    /// The commands the user gave to run its tests with, and the one that does.
    #[serde(default, skip_serializing_if = "AddedTestCommands::is_empty")]
    pub test_commands: AddedTestCommands,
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

impl AppState {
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

#[cfg(test)]
mod tests {
    use std::path::{Path, PathBuf};

    use serde_json::json;

    use super::AppState;

    #[test]
    fn plugin_choices_round_trip_beside_the_session() {
        let json = r#"{ "solutions": { "/src/app.slnx": { "configuration": "Release", "startup": "Api", "open_files": ["/src/a.cs"] } } }"#;
        let state: AppState = serde_json::from_str(json).unwrap();
        let session = state.project(Path::new("/src/App.slnx")).unwrap();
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
        let saved = super::ProjectState { watches: vec!["kept".into()], ..Default::default() };
        state.sessions.insert("/code-code-test-missing/api".into(), saved);
        assert_eq!(state.project(path).unwrap().watches, ["kept"]);
        state.project_mut(path).watches.push("added".into());
        assert_eq!(state.sessions.len(), 1);
        assert_eq!(state.sessions["/code-code-test-missing/Api"].watches, ["kept", "added"]);
    }
}
