//! The machine's code-code tools the phone's Explorer, Search, Changes, Files
//! and Run pages use, typed, and bounded so that a large project sends little;
//! each on a project there or on the workspace a thread of its chat works in.

use std::path::PathBuf;

use agent_chat_ui::project_threads::CreationState;
use agent_chat_ui::store::ProjectGit;
use anyhow::Result;
use code_code_chat::bindings::{self, Proposal};
use code_code_core::plugin::remote::RemoteProjectInfo;
use code_code_core::plugin::view::FormValues;
use code_code_remote_client::Session;
use serde::{Deserialize, Serialize};
use serde::de::DeserializeOwned;
use serde_json::{Value, json};

/// What the tools of a project's pages act on: the project, or the workspace one of
/// its chat's threads works in, a worktree of its own or the project itself.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Target {
    pub project: RemoteProjectInfo,
    /// The thread whose workspace they act on; `None` for the project's own.
    pub thread: Option<WorkingThread>,
}

/// A thread of a project's chat, made in a workspace of the project, whose
/// workspace the project's pages show.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WorkingThread {
    /// Its id, as the chat's host knows it.
    pub id: String,
    /// The folder it works in there.
    pub dir: String,
    /// The revision of where it works, as the chat last heard: the tools act on its
    /// workspace only while it still works there.
    pub revision: u64,
}

impl Target {
    /// `project` itself.
    pub fn project(project: RemoteProjectInfo) -> Self {
        Self { project, thread: None }
    }

    /// The folder the tools act in there: the thread's, else the project's.
    pub fn dir(&self) -> String {
        match &self.thread {
            Some(thread) => thread.dir.clone(),
            None => self.project.dir.to_string_lossy().into_owned(),
        }
    }
}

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

/// The row at `path` of `target` (its top when `None`), with the rows one level
/// below it.
pub async fn list_files(session: Session, target: Target, path: Option<String>) -> Result<TreeRow> {
    let mut args = json!({ "project": target.project.path, "depth": 1 });
    if let Some(path) = path {
        args["path"] = json!(path);
    }
    let tree: Tree = call(&session, &target, "list_files", args).await?;
    Ok(tree.tree)
}

/// The first [`SEARCH_MATCHES`] lines of `target`'s files holding `query`.
pub async fn search_files(session: Session, target: Target, query: String) -> Result<Found> {
    call(&session, &target, "search_files", json!({ "project": target.project.path, "query": query, "max_matches": SEARCH_MATCHES })).await
}

/// The changes of `target`.
pub async fn git_changes(session: Session, target: Target) -> Result<Changes> {
    call(&session, &target, "get_git_changes", json!({ "project": target.project.path, "include_revert_versions": true })).await
}

/// Undo the `reviewed` changes there, in `target`, as the desktop's Revert
/// does, unless one changed since the phone showed it; the changes left come
/// back.
pub async fn revert_git_changes(session: Session, target: Target, reviewed: Vec<Reviewed>) -> Result<Changes> {
    call(&session, &target, "revert_git_changes", json!({ "project": target.project.path, "reviewed_changes": reviewed })).await
}

/// The first [`FILE_LINES`] lines of the file at `path` there, as `target`
/// has it when one is named.
pub async fn read_file(session: Session, target: Option<Target>, path: String) -> Result<FileText> {
    match target {
        Some(target) => call(&session, &target, "read_file", json!({ "project": target.project.path, "path": path, "line_count": FILE_LINES })).await,
        None => Ok(serde_json::from_value(session.tool("read_file", json!({ "path": path, "line_count": FILE_LINES })).await?)?),
    }
}

/// How `target` runs.
pub async fn run_status(session: Session, target: Target) -> Result<RunStatus> {
    call(&session, &target, "get_status", json!({ "project": target.project.path })).await
}

/// Build and start what `target` starts, without waiting for the build.
pub async fn start(session: Session, target: Target) -> Result<()> {
    run(&session, &target, "start", json!({ "project": target.project.path, "wait": false })).await.map(drop)
}

/// End `target`'s build and the programs it started.
pub async fn stop(session: Session, target: Target) -> Result<()> {
    run(&session, &target, "stop", json!({ "project": target.project.path })).await.map(drop)
}

/// The last [`OUTPUT_LINES`] lines its program wrote in `target` (its build's
/// or its app's tab, the one shown on the desktop first), or nothing when it
/// has written none; and its shells.
pub async fn program_output(session: Session, target: Target) -> Result<(Output, Vec<Terminal>)> {
    let panel: Panel = call(&session, &target, "list_terminals", json!({ "project": target.project.path })).await?;
    let program = |tab: &&Terminal| tab.kind == "build" || tab.kind == "app";
    let shown = panel.tabs.iter().filter(program).find(|tab| panel.active_tab.as_ref() == Some(&tab.id));
    let output = match shown.or_else(|| panel.tabs.iter().rfind(program)) {
        Some(tab) => terminal_output(session, target, tab.id.clone()).await?,
        None => Output::default(),
    };
    Ok((output, panel.shells()))
}

/// The shells of `target`, in the order of its panel's tabs.
pub async fn shells(session: Session, target: Target) -> Result<Vec<Terminal>> {
    let panel: Panel = call(&session, &target, "list_terminals", json!({ "project": target.project.path })).await?;
    Ok(panel.shells())
}

/// Open a shell in `target`, leaving the desktop's panel on the tab it shows.
pub async fn open_shell(session: Session, target: Target) -> Result<Terminal> {
    call(&session, &target, "open_terminal", json!({ "project": target.project.path, "select": false })).await
}

/// Close the terminal `terminal` of `target`.
pub async fn close_terminal(session: Session, target: Target, terminal: String) -> Result<()> {
    run(&session, &target, "close_terminal", json!({ "project": target.project.path, "terminal": terminal })).await.map(drop)
}

/// The last [`OUTPUT_LINES`] lines of the terminal `terminal` of `target`.
pub async fn terminal_output(session: Session, target: Target, terminal: String) -> Result<Output> {
    call(&session, &target, "get_terminal_output", json!({ "project": target.project.path, "terminal": terminal, "tail_lines": OUTPUT_LINES })).await
}

/// Type `text` in the terminal `terminal` of `target`, then Enter.
pub async fn send_input(session: Session, target: Target, terminal: String, text: String) -> Result<()> {
    run(&session, &target, "send_terminal_input", json!({ "project": target.project.path, "terminal": terminal, "text": text, "press_enter": true })).await.map(drop)
}

/// The branch of `target` and how many files it has changed in git; `None`
/// when it isn't in git.
pub async fn project_git(session: Session, target: Target) -> Result<Option<ProjectGit>> {
    let changes: Changes = call(&session, &target, "get_git_changes", json!({ "project": target.project.path })).await?;
    Ok(changes.repository.map(|_| ProjectGit { branch: changes.branch, changed_files: changes.changes.len() }))
}

/// The page of the newest version of the artifact named `name` that chat
/// thread `thread` published.
pub async fn artifact_page(session: Session, thread: String, name: String) -> Result<String> {
    let page: ArtifactPage = serde_json::from_value(session.tool("get_artifact", json!({ "thread": thread, "name": name })).await?)?;
    Ok(page.html)
}

/// An artifact as `get_artifact` gives it, of which the phone reads its page.
#[derive(Deserialize)]
struct ArtifactPage {
    html: String,
}

/// How a person's new thread of the chat of the project at `project` is made,
/// as the project's plugin there proposes it; refused, saying why, when it
/// can't be made now.
pub async fn new_thread(session: Session, project: PathBuf) -> CreationState {
    let proposed = async {
        let choices = session.thread_choices(project.clone()).await?;
        let configure = |choice| session.configure_thread(project.clone(), choice, FormValues::new());
        bindings::proposal(choices, configure, || session.new_thread(project.clone())).await
    };
    match proposed.await {
        Ok(Proposal::Made(made)) => CreationState::Ready { binding: made.binding, pinned: made.pinned },
        Ok(Proposal::Asks(_)) => CreationState::Asks,
        Err(error) => CreationState::Refused(format!("{error:#}")),
    }
}

/// Switch the folder the thread `thread` of the chat of the project at `project`
/// works in to `branch`, as `git switch` does: there, once no editor of that folder's
/// checkout has unsaved documents.
pub async fn switch_thread_branch(session: Session, project: PathBuf, thread: String, revision: u64, branch: String) -> Result<()> {
    session.thread_tool(project.clone(), thread, revision, code_code_chat::branches::SWITCH_THREAD_BRANCH, json!({ "project": project, "branch": branch })).await.map(drop)
}

/// Run tool `name` with `args` there, on `target`: what it answered.
async fn run(session: &Session, target: &Target, name: &str, args: Value) -> Result<Value> {
    match &target.thread {
        Some(thread) => session.thread_tool(target.project.path.clone(), thread.id.clone(), thread.revision, name, args).await,
        None => session.tool(name, args).await,
    }
}

/// Run tool `name` with `args` there, on `target`, reading its answer as `T`.
async fn call<T: DeserializeOwned>(session: &Session, target: &Target, name: &str, args: Value) -> Result<T> {
    Ok(serde_json::from_value(run(session, target, name, args).await?)?)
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
