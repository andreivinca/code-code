//! Settings remembered between sessions (last project, per-project choices).

use std::cell::RefCell;
use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};
use std::rc::Rc;

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::plugin::Settings;
use crate::plugin::remote::reached_through;

/// The port the MCP server listens on when the state names none.
pub const DEFAULT_MCP_PORT: u16 = 47811;

#[derive(Debug, Default, Clone, Serialize, Deserialize)]
pub struct AppState {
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
    /// The projects the Projects panel shows; `None` for all of them. Those of the
    /// machine whose Lead shows until the user picks.
    #[serde(default = "following_the_lead")]
    pub projects_filter: Option<ProjectsFilter>,
    /// What the Projects panel's search box narrows the list to; not kept between sessions.
    #[serde(skip)]
    pub projects_search: String,
    /// Width of the Lead panel, left of the Projects panel, in pixels.
    pub lead_width: Option<f32>,
    /// Whether the Lead panel is hidden.
    #[serde(default)]
    pub lead_hidden: bool,
    /// The machine added whose Lead the Lead panel shows; this machine's when `None`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub lead_machine: Option<String>,
    /// Height of the bottom panel (a project's terminals), in pixels.
    pub bottom_panel_height: Option<f32>,
    /// Width of the right panel (Explorer, Search, Changes), in pixels.
    pub right_panel_width: Option<f32>,
    /// The right panel's tab shown; the Explorer when `None`.
    pub right_panel_tab: Option<RightPanelTab>,
    /// Whether the right panel (Explorer, Search, Changes) is hidden.
    #[serde(default)]
    pub right_panel_hidden: bool,
    /// How the Changes panel lays out the changed files.
    #[serde(default)]
    pub changes_layout: ChangesLayout,
    /// Port of the MCP server (`http://127.0.0.1:<port>/mcp`).
    pub mcp_port: Option<u16>,
    /// The other machines added, in the order they were added.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub machines: Vec<SavedRemote>,
}

/// The Projects panel's filter until the user picks one: it follows the Lead.
fn following_the_lead() -> Option<ProjectsFilter> {
    Some(ProjectsFilter::Lead)
}

/// Which projects the Projects panel shows, when not all of them.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ProjectsFilter {
    /// Those that run on this machine.
    ThisMachine,
    /// Those of the machine with this name, as its remote plugin names it.
    Machine(String),
    /// Those of the machine whose Lead the Lead panel shows, whichever it is.
    Lead,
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

/// How the Projects panel shows the list: which projects. It groups them by the machine
/// they run on.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ProjectsView {
    /// `None` for all projects.
    pub filter: Option<ProjectsFilter>,
    /// Text a shown project has in its name, path, branch or machine; empty for any.
    pub search: String,
}

impl ProjectsView {
    /// Whether the panel shows the projects of `machine` (`None` for this one), while
    /// the Lead panel shows the Lead of `lead` (`None` for this machine's). Following
    /// the Lead, it shows what that machine's own panel shows: its projects, and those
    /// of the machines it added; otherwise, this machine's view.
    pub fn picks(&self, machine: Option<&str>, lead: Option<&str>) -> bool {
        match &self.filter {
            None => seen_from(machine, None),
            Some(ProjectsFilter::ThisMachine) => machine.is_none(),
            Some(ProjectsFilter::Machine(wanted)) => machine == Some(wanted.as_str()),
            Some(ProjectsFilter::Lead) => seen_from(machine, lead),
        }
    }

    /// Whether the panel shows the project `name` at `path`, on git branch `branch`
    /// (or its plugin's detail), that runs on `machine` (`None` for this one), while
    /// the Lead panel shows the Lead of `lead` (`None` for this machine's).
    pub fn shows(&self, name: &str, path: &Path, branch: &str, machine: Option<&str>, lead: Option<&str>) -> bool {
        let picked = self.picks(machine, lead);
        let query = self.search.trim().to_lowercase();
        let texts = [name.to_string(), path.to_string_lossy().into_owned(), branch.to_string(), machine.unwrap_or_default().to_string()];
        picked && (query.is_empty() || texts.iter().any(|text| text.to_lowercase().contains(&query)))
    }
}

/// Whether the Projects panel of machine `from` (`None` for this one) lists the projects
/// of `machine`: they are its own, or those of a machine it added.
fn seen_from(machine: Option<&str>, from: Option<&str>) -> bool {
    machine == from || (machine.is_some() && machine.and_then(reached_through) == from)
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

/// How a path is spelled as a key of the state's maps (Windows paths differ in case only).
pub fn path_key(path: &Path) -> String {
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
            .unwrap_or_else(Self::first)
    }

    /// The state of a first start: what the fields' serde defaults make of nothing.
    fn first() -> Self {
        serde_json::from_str("{}").unwrap_or_default()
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

    pub fn project_mut(&mut self, path: &Path) -> &mut ProjectState {
        self.sessions.entry(path_key(path)).or_default()
    }

    pub fn project(&self, path: &Path) -> Option<&ProjectState> {
        self.sessions.get(&path_key(path))
    }
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use serde_json::json;

    use super::{AppState, ProjectsFilter, ProjectsView, SavedProject};

    #[test]
    fn the_projects_view_picks_by_machine_and_search() {
        let path = PathBuf::from("/src/Api.slnx");
        let all = ProjectsView::default();
        assert!(all.shows("Api", &path, "main", None, None));
        let workpc = ProjectsView { filter: Some(ProjectsFilter::Machine("workpc".into())), ..ProjectsView::default() };
        assert!(workpc.shows("Api", &path, "main", Some("workpc"), None));
        assert!(!workpc.shows("Api", &path, "main", None, None));
        let here = ProjectsView { filter: Some(ProjectsFilter::ThisMachine), ..ProjectsView::default() };
        assert!(here.shows("Api", &path, "main", None, None) && !here.shows("Api", &path, "main", Some("workpc"), None));
        let search = |text: &str| ProjectsView { search: text.into(), ..ProjectsView::default() };
        assert!(search(" API ").shows("Api", &path, "main", None, None));
        assert!(search("feature/x").shows("Web", &PathBuf::from("/w"), "feature/x", None, None));
        assert!(search("workpc").shows("Web", &PathBuf::from("/w"), "", Some("workpc"), None));
        assert!(!search("nope").shows("Api", &path, "main", Some("workpc"), None));
        let lead = ProjectsView { filter: Some(ProjectsFilter::Lead), ..ProjectsView::default() };
        assert!(lead.shows("Api", &path, "main", Some("workpc"), Some("workpc")));
        assert!(!lead.shows("Api", &path, "main", None, Some("workpc")));
    }

    #[test]
    fn following_the_lead_shows_what_its_machine_shows() {
        let path = PathBuf::from("/src/Api.slnx");
        let lead = ProjectsView { filter: Some(ProjectsFilter::Lead), ..ProjectsView::default() };
        let from_workpc = |machine: Option<&str>| lead.shows("Api", &path, "main", machine, Some("workpc"));
        assert!(from_workpc(Some("workpc")) && from_workpc(Some("workpc/buildbox")));
        assert!(!from_workpc(None) && !from_workpc(Some("workpc/buildbox/deep")) && !from_workpc(Some("laptop")));
        let from_here = |machine: Option<&str>| lead.shows("Api", &path, "main", machine, None);
        assert!(from_here(None) && from_here(Some("workpc")) && !from_here(Some("workpc/buildbox")));
        let all = ProjectsView::default();
        assert!(!all.shows("Api", &path, "main", Some("workpc/buildbox"), None));
    }

    #[test]
    fn a_first_start_follows_the_lead() {
        assert_eq!(AppState::first().projects_filter, Some(ProjectsFilter::Lead));
        let all: AppState = serde_json::from_str(r#"{ "projects_filter": null }"#).unwrap();
        assert_eq!(all.projects_filter, None);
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
}
