//! The machine's code-code tools the phone's Explorer, Changes, Files
//! and Run pages use, typed, and bounded so that a large project sends little;
//! each on a project there or on the workspace a thread of its chat works in.
//! [`data`] has those of a project that is a server, [`test_runs`] those of a project's tests.

pub mod data;
pub mod test_runs;

use std::path::PathBuf;

use agent_chat_ui::project_threads::CreationState;
use agent_chat_ui::store::ProjectGit;
use anyhow::Result;
use code_code_chat::bindings::{self, Proposal};
use code_code_chat::closing;
use code_code_core::git::{ChangeKind, Comparison, DiffRange};
use code_code_core::plugin::remote::RemoteProjectInfo;
use code_code_core::plugin::view::FormValues;
use code_code_remote_client::{Session, calls};
use code_code_remote_protocol::files;
pub use code_code_remote_protocol::files::FileText;
use loft_protocol::ThreadId;
use serde::{Deserialize, Deserializer, Serialize};
use serde::de::{DeserializeOwned, IgnoredAny};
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

/// How many files a project has changed.
#[derive(Deserialize)]
struct ChangeCount {
    repository: Option<String>,
    #[serde(default)]
    branch: Option<String>,
    /// `None` from an older code-code, which lists the changes instead.
    changed_files: Option<usize>,
    #[serde(default)]
    changes: Vec<IgnoredAny>,
}

/// The branches of a project's repository.
#[derive(Deserialize)]
struct Branches {
    #[serde(default)]
    branches: Vec<String>,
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
    #[serde(deserialize_with = "change_kind")]
    pub kind: ChangeKind,
    /// The machine's version of the change as the phone was given it, which
    /// a revert of it checks; `None` from a machine that gives none.
    #[serde(default)]
    pub revert_version: Option<String>,
    /// Why the machine gave the change no version, when it says.
    #[serde(default)]
    pub revert_unavailable: Option<String>,
    /// The versions its diff is between, in a comparison; `None` for a change of the
    /// working tree.
    #[serde(default)]
    pub range: Option<DiffRange>,
}

/// The kind of a change; one that only a newer machine knows is taken for a modified file.
fn change_kind<'de, D: Deserializer<'de>>(deserializer: D) -> Result<ChangeKind, D::Error> {
    let name = String::deserialize(deserializer)?;
    Ok(ChangeKind::named(&name).unwrap_or(ChangeKind::Modified))
}

/// A change as the phone showed it before reverting it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Reviewed {
    pub relative_path: String,
    /// The version the machine gave it then ([`Change::revert_version`]).
    pub revert_version: String,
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
    #[serde(default)]
    pub options: Vec<RunOption>,
}

#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
pub struct RunOption {
    pub section: String,
    pub choices: Vec<RunChoice>,
}

#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
pub struct RunChoice {
    pub id: String,
    pub label: String,
    pub selected: bool,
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
    #[serde(default)]
    pub accepts_input: bool,
    /// `shell`, `build`, `app` or `debug`.
    pub kind: String,
    /// Whether what it shows still runs.
    #[serde(default)]
    pub running: bool,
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
    /// Whether the project's apps run under the debugger, which has a tab of its own.
    fn is_debugging(&self) -> bool {
        self.tabs.iter().any(|tab| tab.kind == "debug" && tab.running)
    }

    fn interactive(self) -> Vec<Terminal> {
        self.tabs.into_iter().filter(|tab| tab.kind == "shell" || tab.accepts_input).collect()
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
    #[serde(default)]
    pub projects: Vec<code_code_core::plugin::DiscoveredProject>,
    /// Its id there, which names it also when it has no path.
    pub row: String,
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

/// The row `asked` of `target` (its top when `None`), with the rows one level below
/// it. One without a path, such as a solution's project, is asked for by its id; a
/// machine too old for that answers with the top one.
pub async fn list_files(session: Session, target: Target, asked: Option<TreeRow>) -> Result<TreeRow> {
    let mut args = json!({ "project": target.project.path, "depth": 1 });
    match &asked {
        Some(TreeRow { path: Some(path), .. }) => args["path"] = json!(path),
        Some(asked) => args["row"] = json!(asked.row),
        None => {}
    }
    let Tree { tree } = call(&session, &target, "list_files", args).await?;
    if let Some(asked) = asked.filter(|asked| asked.path.is_none() && asked.row != tree.row) {
        anyhow::bail!("Update code-code on the machine to open {} here.", asked.label);
    }
    Ok(tree)
}

/// The first [`SEARCH_MATCHES`] lines of `target`'s files holding `query`.
pub async fn search_files(session: Session, target: Target, query: String) -> Result<Found> {
    call(&session, &target, "search_files", json!({ "project": target.project.path, "query": query, "max_matches": SEARCH_MATCHES })).await
}

/// The changes of `target`.
pub async fn git_changes(session: Session, target: Target) -> Result<Changes> {
    call(&session, &target, "get_git_changes", json!({ "project": target.project.path, "include_revert_versions": true })).await
}

/// The files of `target` that differ in `comparison`.
pub async fn compared_changes(session: Session, target: Target, comparison: Comparison) -> Result<Changes> {
    let args = json!({ "project": target.project.path, "comparison": comparison });
    Ok(serde_json::from_value(compared(&session, &target, args).await?)?)
}

/// What `get_git_changes` answers to `args` that ask for a comparison. An older machine
/// doesn't know them and answers with the working tree's changes, which are not it.
async fn compared(session: &Session, target: &Target, args: Value) -> Result<Value> {
    let listing = run(session, target, "get_git_changes", args).await?;
    anyhow::ensure!(listing["compared"] == true, "Update code-code on the computer to view historical diffs.");
    Ok(listing)
}

/// The local branches of the repository of `target`; none outside git.
pub async fn branches(session: Session, target: Target) -> Result<Vec<String>> {
    let repository: Branches = call(&session, &target, "list_branches", json!({ "project": target.project.path })).await?;
    Ok(repository.branches)
}

/// A single-file unified diff, possibly shortened for display.
pub struct Diff {
    pub deleted: bool,
    pub context_lines: Option<u16>,
    pub text: String,
    pub truncated: bool,
}

/// Request just this patch. Older machines may return every patch.
/// It is the one in `range` for a change of a comparison.
pub async fn git_diff(session: Session, target: Target, path: String, context_lines: u16, range: Option<DiffRange>) -> Result<Diff> {
    let mut args = json!({ "project": target.project.path, "path": path, "diff": true, "context_lines": context_lines });
    let mut listing = match range {
        Some(range) => {
            args["range"] = json!(range);
            compared(&session, &target, args).await?
        }
        None => run(&session, &target, "get_git_changes", args).await?,
    };
    let change = listing["changes"].as_array_mut()
        .and_then(|changes| changes.iter_mut().find(|change| change["path"] == path))
        .ok_or_else(|| anyhow::anyhow!("This file is no longer listed in Changes."))?;
    match change["diff"].take() {
        Value::String(mut text) if !text.is_empty() => {
            let end = code_code_core::git::diff_preview(&text).len();
            let truncated = change["diff_truncated"] == true || end < text.len();
            text.truncate(end);
            let context_lines = change["context_lines"].as_u64().and_then(|n| u16::try_from(n).ok());
            Ok(Diff { text, truncated, context_lines, deleted: change["kind"] == "deleted" })
        }
        _ => anyhow::bail!("No diff available for this file."),
    }
}

/// Undo the `reviewed` changes there, in `target`, as the desktop's Revert
/// does, unless one changed since the phone showed it; the changes left come
/// back.
pub async fn revert_git_changes(session: Session, target: Target, reviewed: Vec<Reviewed>) -> Result<Changes> {
    call(&session, &target, "revert_git_changes", json!({ "project": target.project.path, "reviewed_changes": reviewed })).await
}

/// A file request stays in the workspace from which it was opened, including
/// the revision check for a thread's worktree.
async fn file_request(session: &Session, target: Option<&Target>, mut args: Value) -> Result<Value> {
    match target {
        Some(target) => {
            args["project"] = json!(target.project.path);
            run(session, target, "read_file", args).await
        }
        None => session.call(calls::tool("read_file", args)).await,
    }
}

/// Raw bytes in the explorer's workspace. Links from the machine's
/// Lead have no project selected, so find the innermost project holding it.
pub async fn read_bytes(session: Session, target: Option<Target>, path: &str) -> Result<Vec<u8>> {
    let (project, thread) = match target {
        Some(target) => (target.project.path, target.thread.map(|thread| (thread.id, thread.revision))),
        None => {
            let project = session.call(calls::list_projects()).await?.into_iter()
                .filter(|project| code_code_core::paths::spelled_within(path, &project.dir.to_string_lossy()))
                .max_by_key(|project| project.dir.as_os_str().len())
                .ok_or_else(|| anyhow::anyhow!("Open the project containing this file first"))?;
            (project.path, None)
        }
    };
    session.read_bytes(project, thread, path.into()).await
}

/// A raster file or an SVG embedded in Markdown, read in the current workspace.
pub async fn inline_image(session: Session, target: Option<Target>, path: String) -> Result<Vec<u8>> {
    files::inline_image(&path, |args| file_request(&session, target.as_ref(), args)).await
}

/// The text of the file in the machine's editor, including unsaved edits.
pub async fn read_file(session: Session, target: Option<Target>, path: String) -> Result<FileText> {
    files::read_text(&path, |args| file_request(&session, target.as_ref(), args)).await
}

/// How `target` runs.
pub async fn run_status(session: Session, target: Target) -> Result<RunStatus> {
    call(&session, &target, "get_status", json!({ "project": target.project.path })).await
}

/// Build and start what `target` starts, under the debugger when `debug`, without waiting
/// for the build.
pub async fn start(session: Session, target: Target, debug: bool) -> Result<()> {
    run(&session, &target, "start", json!({ "project": target.project.path, "debug": debug, "wait": false })).await.map(drop)
}

/// Stop what runs in `target`, then build and start it again, under the debugger when
/// `debug`, without waiting for the build.
pub async fn restart(session: Session, target: Target, debug: bool) -> Result<()> {
    run(&session, &target, "restart", json!({ "project": target.project.path, "debug": debug, "wait": false })).await.map(drop)
}

pub async fn select_run(session: Session, target: Target, section: String, choice: String) -> Result<()> {
    run(&session, &target, "set_run_options", json!({ "project": target.project.path, "options": { (section): choice } })).await.map(drop)
}

/// End `target`'s build and the programs it started.
pub async fn stop(session: Session, target: Target) -> Result<()> {
    run(&session, &target, "stop", json!({ "project": target.project.path })).await.map(drop)
}

/// What the bottom panel of a project says of its programs.
pub struct Programs {
    /// The last lines the project's program wrote; empty when it has written none.
    pub output: Output,
    /// The interactive terminals.
    pub terminals: Vec<Terminal>,
    /// Whether the project's apps run under the debugger.
    pub debugging: bool,
}

/// The last [`OUTPUT_LINES`] lines its program wrote in `target` (its build's
/// or its app's tab, the one shown on the desktop first), its interactive
/// terminals, and whether it is debugged.
pub async fn programs(session: Session, target: Target) -> Result<Programs> {
    let panel: Panel = call(&session, &target, "list_terminals", json!({ "project": target.project.path })).await?;
    let program = |tab: &&Terminal| tab.kind == "build" || tab.kind == "app";
    let shown = panel.tabs.iter().filter(program).find(|tab| panel.active_tab.as_ref() == Some(&tab.id));
    let output = match shown.or_else(|| panel.tabs.iter().rfind(program)) {
        Some(tab) => terminal_output(session, target, tab.id.clone()).await?,
        None => Output::default(),
    };
    Ok(Programs { output, debugging: panel.is_debugging(), terminals: panel.interactive() })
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

/// The branch of `target` and how many files it has changed in git; `None`
/// when it isn't in git.
pub async fn project_git(session: Session, target: Target) -> Result<Option<ProjectGit>> {
    let count: ChangeCount = call(&session, &target, "get_git_changes", json!({ "project": target.project.path, "count_only": true })).await?;
    Ok(count.repository.map(|_| ProjectGit { branch: count.branch, changed_files: count.changed_files.unwrap_or(count.changes.len()) }))
}

/// The page of the newest version of the artifact named `name` that chat
/// thread `thread` published.
pub async fn artifact_page(session: Session, thread: String, name: String) -> Result<String> {
    let page: ArtifactPage = serde_json::from_value(session.call(calls::tool("get_artifact", json!({ "thread": thread, "name": name }))).await?)?;
    Ok(page.html)
}

/// An artifact as `get_artifact` gives it, of which the phone reads its page.
#[derive(Deserialize)]
struct ArtifactPage {
    html: String,
}

/// Whether and where a machine tells the phone that an agent waits, as
/// `get_phone_notifications` gives it.
#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
pub struct PhoneNotifications {
    pub enabled: bool,
    /// The ntfy topic's address.
    pub address: String,
}

/// How the machine tells the phone that an agent waits.
pub async fn phone_notifications(session: Session) -> Result<PhoneNotifications> {
    Ok(serde_json::from_value(session.call(calls::tool("get_phone_notifications", json!({}))).await?)?)
}

/// Have the machine tell the phone from now on.
pub async fn turn_on_phone_notifications(session: Session) -> Result<PhoneNotifications> {
    Ok(serde_json::from_value(session.call(calls::tool("set_phone_notifications", json!({ "enabled": true }))).await?)?)
}

/// How a person's new thread of the chat of the project at `project` is made,
/// as the project's plugin there proposes it; refused, saying why, when it
/// can't be made now.
pub async fn new_thread(session: Session, project: PathBuf) -> CreationState {
    let proposed = async {
        let choices = session.call(calls::thread_choices(project.clone())).await?;
        let configure = |choice| session.call(calls::configure_thread(project.clone(), choice, FormValues::new()));
        bindings::proposal(choices, configure).await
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
    session.call(calls::thread_tool(project.clone(), thread, revision, code_code_chat::branches::SWITCH_THREAD_BRANCH, json!({ "project": project, "branch": branch }))).await.map(drop)
}

/// Close the thread `thread` of the chat of the project at `project`, or of the Lead, with
/// everything it started, there. While something of it still runs, or is unsaved, it stays
/// open unless `stop` says to end that: what.
pub async fn close_thread(session: Session, project: Option<PathBuf>, thread: ThreadId, stop: bool) -> Result<Vec<String>> {
    let answer = session.call(calls::tool(closing::CLOSE_CHAT_THREAD, closing::arguments(project.as_deref(), &thread, stop))).await;
    closing::closed(answer, async { closing::close_over(Box::new(session.open_chat().await?), thread, stop).await }).await
}

/// Run tool `name` with `args` there, on `target`: what it answered.
async fn run(session: &Session, target: &Target, name: &str, args: Value) -> Result<Value> {
    match &target.thread {
        Some(thread) => session.call(calls::thread_tool(target.project.path.clone(), thread.id.clone(), thread.revision, name, args)).await,
        None => session.call(calls::tool(name, args)).await,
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
    fn explorer_accepts_folder_projects_and_older_hosts() {
        let row: TreeRow = serde_json::from_value(json!({
            "row": "d:/home/me/web", "kind": "folder", "label": "web",
            "projects": [{"kind": "nodejs", "manifest": "package.json", "open_file": false}],
            "children": [{"row": "f:/home/me/web/package.json", "kind": "file", "label": "package.json"}]
        })).unwrap();
        assert_eq!(row.projects[0].kind, "nodejs");
        assert!(!row.is_file());
        assert!(row.children[0].projects.is_empty());
    }

    #[test]
    fn a_folder_has_nothing_to_run_and_a_project_says_what_it_starts() {
        let folder: RunStatus = serde_json::from_value(json!({ "project": "/home/me/notes", "kind": "folder", "status": "Ready" })).unwrap();
        assert_eq!(folder.run, None);
        let project: RunStatus = serde_json::from_value(json!({ "status": "Ready", "run": { "state": "building", "starts": "Api", "how": "https · Debug", "options": [] } })).unwrap();
        assert_eq!(project.run, Some(Run { state: RunState::Building, starts: "Api".into(), how: "https · Debug".into(), options: vec![] }));
        let newer: Run = serde_json::from_value(json!({ "state": "paused" })).unwrap();
        assert_eq!(newer.state, RunState::Unknown);
    }
}
