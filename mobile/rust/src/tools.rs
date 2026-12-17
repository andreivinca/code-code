//! The machine's code-code tools the phone's Explorer, Search, Changes, Files
//! and Run pages use, typed, and bounded so that a large project sends little.

use std::path::PathBuf;

use agent_chat_ui::store::ProjectGit;
use anyhow::Result;
use code_code_remote_client::Session;
use serde::{Deserialize, Serialize};
use serde::de::DeserializeOwned;
use serde_json::{Value, json};

/// The most lines of a file the phone reads at once.
pub const FILE_LINES: usize = 2000;

/// The most lines of a program's output the phone reads at once.
pub const OUTPUT_LINES: usize = 200;

/// A project's changes in git, without their diffs.
#[derive(Clone, Debug, Default, PartialEq, Eq, Deserialize)]
pub struct Changes {
    /// The repository's folder; `None` when the project isn't in git.
    pub repository: Option<String>,
    /// The branch checked out; `None` when none is, or the machine doesn't say.
    #[serde(default)]
    pub branch: Option<String>,
    #[serde(default)]
    pub changes: Vec<Change>,
}

/// A changed file.
#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
pub struct Change {
    pub path: String,
    pub relative_path: String,
    /// Where a renamed file was, relative to the repository: reverting the
    /// rename brings it back there.
    #[serde(default)]
    pub original_relative_path: Option<String>,
    /// `modified`, `added`, `deleted`, `renamed`, `untracked` or `conflicted`.
    pub kind: String,
    /// The machine's version of the change as the phone was given it, which
    /// a revert of it checks; `None` from a machine that gives none.
    #[serde(default)]
    pub revert_version: Option<String>,
    /// Why the machine gave the change no version, when it says.
    #[serde(default)]
    pub revert_unavailable: Option<String>,
}

/// A change as the phone showed it before reverting it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Reviewed {
    pub relative_path: String,
    /// The version the machine gave it then ([`Change::revert_version`]).
    pub revert_version: String,
}

/// Some lines of a file, as the machine's editor has them.
#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
pub struct FileText {
    pub path: String,
    pub total_lines: usize,
    /// The number of the first line, from 1.
    pub start_line: usize,
    pub text: String,
    /// Whether the editor there holds changes not saved yet.
    #[serde(default)]
    pub unsaved: bool,
}

/// What a project runs, and how it runs.
#[derive(Clone, Debug, Default, PartialEq, Eq, Deserialize)]
pub struct RunStatus {
    /// The project's status text.
    #[serde(default)]
    pub status: String,
    /// How it runs; `None` for a project with nothing to run, such as a plain folder.
    #[serde(default)]
    pub run: Option<Run>,
}

/// The project's run.
#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
pub struct Run {
    pub state: RunState,
    /// What it starts (`Api`, a startup profile's name).
    #[serde(default)]
    pub starts: String,
    /// How it starts it (`https · Debug`).
    #[serde(default)]
    pub how: String,
}

/// Whether the project's program runs.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum RunState {
    Idle,
    Building,
    Running,
    /// A state this app doesn't know, from a newer code-code.
    #[serde(other)]
    Unknown,
}

/// A tab of a project's bottom panel: a shell, the build's or an app's output.
#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
pub struct Terminal {
    pub id: String,
    pub title: String,
    /// `shell`, `build`, `app` or `debug`.
    pub kind: String,
}

/// A project's bottom panel, as `list_terminals` gives it.
#[derive(Deserialize)]
struct Panel {
    #[serde(default)]
    tabs: Vec<Terminal>,
    /// The tab the desktop shows, if any.
    #[serde(default)]
    active_tab: Option<String>,
}

impl Panel {
    fn shells(self) -> Vec<Terminal> {
        self.tabs.into_iter().filter(|tab| tab.kind == "shell").collect()
    }
}

/// The last lines a program wrote, in the selected tab of the project's panel.
#[derive(Clone, Debug, Default, PartialEq, Eq, Deserialize)]
pub struct Output {
    /// The tab's title.
    #[serde(default)]
    pub title: String,
    #[serde(default)]
    pub total_lines: usize,
    #[serde(default)]
    pub text: String,
}

/// The most matches of a search the phone reads.
pub const SEARCH_MATCHES: usize = 200;

/// A row of a project's tree, as its explorer shows it, with the rows below it
/// one level down.
#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
pub struct TreeRow {
    pub label: String,
    /// `folder`, `file`, or what else the explorer shows: `project`, `group`, `root`.
    pub kind: String,
    /// Its path there; `None` for a row that is neither a file nor a folder.
    pub path: Option<String>,
    #[serde(default)]
    pub children: Vec<TreeRow>,
    /// How many rows are below it, when the listing stopped above them.
    pub children_count: Option<usize>,
}

impl TreeRow {
    /// Whether it opens as a file, rather than showing rows below it.
    pub fn is_file(&self) -> bool {
        self.kind == "file"
    }
}

/// What `list_files` answers.
#[derive(Deserialize)]
struct Tree {
    tree: TreeRow,
}

/// What a search found in a project's files.
#[derive(Clone, Debug, Default, PartialEq, Eq, Deserialize)]
pub struct Found {
    #[serde(default)]
    pub files: Vec<FoundFile>,
    #[serde(default)]
    pub total_matches: usize,
    /// More matched than came.
    #[serde(default)]
    pub truncated: bool,
}

/// A file a search matched, with its matching lines.
#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
pub struct FoundFile {
    pub path: String,
    pub matches: Vec<Match>,
}

/// A matching line.
#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
pub struct Match {
    /// Its number, from 1.
    pub line: usize,
    /// The line's text around the match.
    pub text: String,
}

/// The row at `path` of the project at `project` there (its top when `None`),
/// with the rows one level below it.
pub async fn list_files(session: Session, project: PathBuf, path: Option<String>) -> Result<TreeRow> {
    let mut args = json!({ "project": project, "depth": 1 });
    if let Some(path) = path {
        args["path"] = json!(path);
    }
    let tree: Tree = call(&session, "list_files", args).await?;
    Ok(tree.tree)
}

/// The first [`SEARCH_MATCHES`] lines of the project at `project` there holding `query`.
pub async fn search_files(session: Session, project: PathBuf, query: String) -> Result<Found> {
    call(&session, "search_files", json!({ "project": project, "query": query, "max_matches": SEARCH_MATCHES })).await
}

/// The changes of the project at `project` there.
pub async fn git_changes(session: Session, project: PathBuf) -> Result<Changes> {
    call(&session, "get_git_changes", json!({ "project": project, "include_revert_versions": true })).await
}

/// Undo the `reviewed` changes there, in the project at `project`, as the
/// desktop's Revert does, unless one changed since the phone showed it; the
/// changes left come back.
pub async fn revert_git_changes(session: Session, project: PathBuf, reviewed: Vec<Reviewed>) -> Result<Changes> {
    call(&session, "revert_git_changes", json!({ "project": project, "reviewed_changes": reviewed })).await
}

/// The first [`FILE_LINES`] lines of the file at `path` there, as the
/// project at `project` has it when one is named.
pub async fn read_file(session: Session, project: Option<PathBuf>, path: String) -> Result<FileText> {
    let mut args = json!({ "path": path, "line_count": FILE_LINES });
    if let Some(project) = project {
        args["project"] = json!(project);
    }
    call(&session, "read_file", args).await
}

/// How the project at `project` runs.
pub async fn run_status(session: Session, project: PathBuf) -> Result<RunStatus> {
    call(&session, "get_status", json!({ "project": project })).await
}

/// Build and start what the project at `project` starts, without waiting for the build.
pub async fn start(session: Session, project: PathBuf) -> Result<()> {
    session.tool("start", json!({ "project": project, "wait": false })).await.map(drop)
}

/// End the project's build and the programs it started.
pub async fn stop(session: Session, project: PathBuf) -> Result<()> {
    session.tool("stop", json!({ "project": project })).await.map(drop)
}

/// The last [`OUTPUT_LINES`] lines its program wrote in the project at
/// `project` (its build's or its app's tab, the one shown on the desktop
/// first), or nothing when it has written none; and the project's shells.
pub async fn program_output(session: Session, project: PathBuf) -> Result<(Output, Vec<Terminal>)> {
    let panel: Panel = call(&session, "list_terminals", json!({ "project": project })).await?;
    let program = |tab: &&Terminal| tab.kind == "build" || tab.kind == "app";
    let shown = panel.tabs.iter().filter(program).find(|tab| panel.active_tab.as_ref() == Some(&tab.id));
    let output = match shown.or_else(|| panel.tabs.iter().rfind(program)) {
        Some(tab) => terminal_output(session, project, tab.id.clone()).await?,
        None => Output::default(),
    };
    Ok((output, panel.shells()))
}

/// The shells of the project at `project`, in the order of its panel's tabs.
pub async fn shells(session: Session, project: PathBuf) -> Result<Vec<Terminal>> {
    let panel: Panel = call(&session, "list_terminals", json!({ "project": project })).await?;
    Ok(panel.shells())
}

/// Open a shell in the project at `project`, leaving the desktop's panel on
/// the tab it shows.
pub async fn open_shell(session: Session, project: PathBuf) -> Result<Terminal> {
    call(&session, "open_terminal", json!({ "project": project, "select": false })).await
}

/// Close the terminal `terminal` of the project at `project`.
pub async fn close_terminal(session: Session, project: PathBuf, terminal: String) -> Result<()> {
    session.tool("close_terminal", json!({ "project": project, "terminal": terminal })).await.map(drop)
}

/// The last [`OUTPUT_LINES`] lines of the terminal `terminal` of the project at `project`.
pub async fn terminal_output(session: Session, project: PathBuf, terminal: String) -> Result<Output> {
    call(&session, "get_terminal_output", json!({ "project": project, "terminal": terminal, "tail_lines": OUTPUT_LINES })).await
}

/// Type `text` in the terminal `terminal` of the project at `project`, then Enter.
pub async fn send_input(session: Session, project: PathBuf, terminal: String, text: String) -> Result<()> {
    session.tool("send_terminal_input", json!({ "project": project, "terminal": terminal, "text": text, "press_enter": true })).await.map(drop)
}

/// The branch of the project at `project` and how many files it has changed
/// in git; `None` when it isn't in git.
pub async fn project_git(session: Session, project: PathBuf) -> Result<Option<ProjectGit>> {
    let changes: Changes = call(&session, "get_git_changes", json!({ "project": project })).await?;
    Ok(changes.repository.map(|_| ProjectGit { branch: changes.branch, changed_files: changes.changes.len() }))
}

/// The page of the newest version of the artifact named `name` that chat
/// thread `thread` published.
pub async fn artifact_page(session: Session, thread: String, name: String) -> Result<String> {
    let page: ArtifactPage = call(&session, "get_artifact", json!({ "thread": thread, "name": name })).await?;
    Ok(page.html)
}

/// An artifact as `get_artifact` gives it, of which the phone reads its page.
#[derive(Deserialize)]
struct ArtifactPage {
    html: String,
}

/// Run tool `name` with `args` there, reading its answer as `T`.
async fn call<T: DeserializeOwned>(session: &Session, name: &str, args: Value) -> Result<T> {
    Ok(serde_json::from_value(session.tool(name, args).await?)?)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_folder_has_nothing_to_run_and_a_project_says_what_it_starts() {
        let folder: RunStatus = serde_json::from_value(json!({ "project": "/home/me/notes", "kind": "folder", "status": "Ready" })).unwrap();
        assert_eq!(folder.run, None);
        let project: RunStatus = serde_json::from_value(json!({ "status": "Ready", "run": { "state": "building", "starts": "Api", "how": "https · Debug", "options": [] } })).unwrap();
        assert_eq!(project.run, Some(Run { state: RunState::Building, starts: "Api".into(), how: "https · Debug".into() }));
        let newer: Run = serde_json::from_value(json!({ "state": "paused" })).unwrap();
        assert_eq!(newer.state, RunState::Unknown);
    }
}
