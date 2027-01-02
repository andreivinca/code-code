//! The tools of the scripted machine: those the phone uses, answering as code-code's do.

use std::path::{Path, PathBuf};

use anyhow::{Context as _, Result, anyhow, bail};
use base64::Engine as _;
use base64::engine::general_purpose::STANDARD as BASE64;
use code_code_chat::test_runs::{PROJECT_TESTS, TestsPage};
use code_code_core::explorer;
use code_code_core::plugin::FOLDER_KIND;
use code_code_core::terminal::TerminalSize;
use serde_json::{Value, json};

use super::terminals::Shell;
use super::{API_KIND, CHANGED, SOLUTION_KIND, ScriptedMachine, State, kind_of};
use crate::scripted::{PROJECT, agent};

/// The branch the scripted project is on.
const BRANCH: &str = "main";

/// The id of the tab of the project's app while it runs.
const APP_TAB: &str = "app-1";

/// The key of the one project of a solution.
const SOLUTION_PROJECT: &str = "0";

/// What the project prints while it runs.
const RUN_OUTPUT: &str = "   Compiling api v0.1.0
    Finished `dev` profile in 2.41s
     Running `target/debug/api`
Listening on http://127.0.0.1:8080
GET /login 200 3ms
GET /sessions/42 200 1ms";

impl ScriptedMachine {
    /// The changes of the project, as `get_git_changes` lists them with
    /// `include_revert_versions`: its changed file while it differs from the
    /// file before the agent's edit, then each file added to the project
    /// since, untracked; each with the version of its contents.
    fn git_changes(&self) -> Result<Value> {
        let dir = &self.inner.host.dir;
        let mut changes = Vec::new();
        let changed = dir.join(CHANGED);
        if std::fs::read_to_string(&changed)? != agent::SESSION_RS {
            changes.push(json!({ "path": text(&changed), "relative_path": CHANGED, "kind": "modified", "revert_version": version(&changed)? }));
        }
        let mut files = Vec::new();
        files_under(dir, &mut files)?;
        for file in files {
            let relative = file.strip_prefix(dir)?.to_string_lossy().replace('\\', "/");
            if relative != CHANGED {
                changes.push(json!({ "path": text(&file), "relative_path": relative, "kind": "untracked", "revert_version": version(&file)? }));
            }
        }
        Ok(json!({ "repository": text(dir), "branch": BRANCH, "changes": changes }))
    }

    /// Undo the `reviewed` changes, as `revert_git_changes` does with
    /// `reviewed_changes`: none when one changed since its version was given;
    /// else the changed file goes back to before the agent's edit, and an
    /// added file is deleted. Then the changes left.
    fn revert_git_changes(&self, reviewed: &Value) -> Result<Value> {
        let dir = &self.inner.host.dir;
        let reviewed = reviewed.as_array().context("reviewed_changes must be a list of changes")?;
        let mut files = Vec::new();
        for change in reviewed {
            let (Some(path), Some(seen)) = (change["relative_path"].as_str(), change["revert_version"].as_str()) else {
                bail!("reviewed_changes must be a list of {{ relative_path, revert_version }}");
            };
            let file = dir.join(path);
            if !file.is_file() {
                bail!("{path} has no change any more: nothing was reverted. Look at the changes again.");
            }
            if version(&file)? != seen {
                bail!("{path} changed since it was looked at: nothing was reverted. Look at the changes again.");
            }
            files.push(file);
        }
        for file in files {
            match file == dir.join(CHANGED) {
                true => std::fs::write(&file, agent::SESSION_RS)?,
                false => std::fs::remove_file(&file)?,
            }
        }
        self.git_changes()
    }

    /// What tool `name` answers for `args`: those the phone uses, as code-code's do.
    pub(super) fn tool(&self, state: &mut State, name: &str, args: &Value) -> Result<Value> {
        *state.calls.entry(name.to_owned()).or_default() += 1;
        let project = args["project"].as_str().unwrap_or_default();
        let api = text(&self.inner.host.dir) == project;
        match name {
            #[cfg(test)]
            "get_artifact" if args["name"] == "session-report" => Ok(json!({ "html": "<p>Session report</p>" })),
            "list_branches" if api => Ok(json!({ "branches": ["main", "feature"] })),
            "get_git_changes" if api && args["diff"] == true => {
                let mut listing = self.git_changes()?;
                for change in listing["changes"].as_array_mut().unwrap() {
                    if change["path"] == args["path"] {
                        change["context_lines"] = args["context_lines"].clone();
                        change["diff"] = json!("--- a/src/session.rs\n+++ b/src/session.rs\n@@ -1 +1 @@\n-fn before() {}\n+fn after() {}\n");
                    }
                }
                Ok(listing)
            }
            #[cfg(test)]
            "get_git_changes" if api && state.omit_versions => {
                let mut listing = self.git_changes()?;
                for change in listing["changes"].as_array_mut().unwrap() {
                    change.as_object_mut().unwrap().remove("revert_version");
                }
                Ok(listing)
            }
            "get_git_changes" if api && args["count_only"] == true => {
                let mut listing = self.git_changes()?;
                let changes = listing.as_object_mut().unwrap().remove("changes").unwrap();
                listing["changed_files"] = json!(changes.as_array().unwrap().len());
                Ok(listing)
            }
            "get_git_changes" if api => self.git_changes(),
            "revert_git_changes" if api => self.revert_git_changes(&args["reviewed_changes"]),
            "get_git_changes" => Ok(json!({ "repository": null })),
            "read_file" => {
                let path = args["path"].as_str().context("read_file takes a path")?;
                if args["binary"] == true {
                    let bytes = code_code_core::document::read_bytes(Path::new(path))?;
                    return Ok(json!({ "path": path, "bytes_base64": BASE64.encode(bytes) }));
                }
                if args["image"] == true {
                    let bytes = code_code_core::document::read_image(Path::new(path))?;
                    return Ok(json!({ "path": path, "image_base64": BASE64.encode(bytes) }));
                }
                let (content, _) = code_code_core::document::load(Path::new(path)).with_context(|| format!("Cannot read {path}"))?;
                let lines: Vec<&str> = content.lines().collect();
                let count = args["line_count"].as_u64().map_or(lines.len(), |count| count as usize);
                let start = args["start_line"].as_u64().unwrap_or(1) as usize;
                let shown: Vec<_> = lines.iter().skip(start - 1).take(count).copied().collect();
                Ok(json!({ "path": path, "total_lines": lines.len(), "final_newline": content.ends_with('\n'), "start_line": start, "line_count": shown.len(), "unsaved": false, "text": shown.join("\n") }))
            }
            #[cfg(test)]
            "list_files" if state.ignore_row_ids && args["path"].is_null() => Ok(json!({ "tree": top_row(Path::new(project))? })),
            "list_files" => {
                let tree = match (args["row"].as_str(), args["path"].as_str()) {
                    (Some(row), _) if row == explorer::project_id(SOLUTION_PROJECT) => solution_project(Path::new(project), true)?,
                    (_, Some(path)) => tree_row(Path::new(path), true)?,
                    _ => top_row(Path::new(project))?,
                };
                Ok(json!({ "tree": tree }))
            }
            "search_files" => {
                let query = args["query"].as_str().context("search_files takes a query")?;
                let mut files = Vec::new();
                search(Path::new(project), &query.to_lowercase(), &mut files)?;
                let total: usize = files.iter().map(|file: &Value| file["matches"].as_array().map_or(0, Vec::len)).sum();
                Ok(json!({ "files": files, "total_matches": total, "truncated": false }))
            }
            "get_status" if api => {
                let mut run = json!({ "state": if state.running {
                    "running"
                } else {
                    "idle"
                }, "starts": PROJECT, "how": "cargo run" });
                if let Some(task) = &state.make_task {
                    run["starts"] = json!(format!("make {task}"));
                    run["how"] = json!("Make");
                    run["options"] = json!([{"section":"Make task","choices":[
                        {"id":"dev","label":"make dev","selected":task=="dev"},
                        {"id":"test","label":"make test","selected":task=="test"}
                    ]}, {"section":"Configuration","choices":(0..12).map(|at| json!({"id":format!("c{at}"),"label":format!("Profile {at}"),"selected":at==0})).collect::<Vec<_>>()}]);
                }
                Ok(json!({ "project": project, "kind": API_KIND, "status": "Ready", "run": run }))
            }
            "get_status" => Ok(json!({ "project": project, "kind": FOLDER_KIND, "status": "Ready" })),
            "set_run_options" if state.make_task.is_some() => {
                let task = args["options"]["Make task"].as_str().context("missing Make task")?;
                state.make_task = Some(task.into());
                Ok(json!({}))
            }
            "start" | "restart" => {
                state.running = true;
                state.debugging = args["debug"] == true;
                Ok(json!({ "state": "running" }))
            }
            "stop" => {
                state.running = false;
                Ok(json!({ "state": "idle" }))
            }
            "get_terminal_output" if state.running && args["terminal"].is_null() => Ok(json!({ "title": PROJECT, "total_lines": RUN_OUTPUT.lines().count(), "text": RUN_OUTPUT })),
            "get_terminal_output" if args["terminal"] == APP_TAB && state.running => Ok(json!({ "id": APP_TAB, "title": PROJECT, "kind": "app", "total_lines": RUN_OUTPUT.lines().count(), "text": RUN_OUTPUT })),
            "get_terminal_output" if args["terminal"].is_string() => {
                let shell = state.shell(&args["terminal"])?;
                let text = shell.typed.iter().map(|line| format!("$ {line}\n")).collect::<String>() + "$";
                Ok(json!({ "id": shell.id, "title": shell.title, "kind": "shell", "total_lines": text.lines().count(), "text": text }))
            }
            "get_terminal_output" => bail!("No bottom-panel tab is selected; use list_terminals"),
            "list_terminals" => {
                let app = state.running.then(|| json!({ "id": APP_TAB, "title": PROJECT, "kind": "app", "running": true, "accepts_input": false }));
                let debug = (state.running && state.debugging).then(|| json!({ "id": "panel:debug", "title": "Debug", "kind": "debug", "running": true, "accepts_input": false }));
                let tabs = state.shells.iter().map(Shell::tab).chain(app).chain(debug).collect::<Vec<_>>();
                Ok(json!({ "tabs": tabs, "active_tab": state.running.then_some(APP_TAB) }))
            }
            "open_terminal" => {
                let number = state.next_shell;
                state.next_shell += 1;
                let shell = Shell { id: format!("terminal-{number}"), title: format!("Terminal {number}"), typed: Vec::new(), line: String::new(), size: TerminalSize::default() };
                let tab = shell.tab();
                state.shells.push(shell);
                Ok(tab)
            }
            "close_terminal" => {
                let id = state.shell(&args["terminal"])?.id.clone();
                state.shells.retain(|shell| shell.id != id);
                Ok(json!({ "closed": { "id": id } }))
            }
            PROJECT_TESTS if api => state.tests.answer(serde_json::from_value(args["question"].clone())?, Path::new(project)),
            PROJECT_TESTS => Ok(json!(TestsPage::default())),
            "get_phone_notifications" | "set_phone_notifications" => {
                state.tells_phone = args["enabled"].as_bool().unwrap_or(state.tells_phone);
                Ok(json!({ "enabled": state.tells_phone, "address": "https://ntfy.sh/scripted" }))
            }
            _ => match state.tests.tool(name, args).or_else(|| state.server.tool(name, args)) {
                Some(answer) => answer,
                None => Err(anyhow!("No tool {name} here")),
            },
        }
    }
}

/// The top row of the tree of the project at `project`: a solution, with its one
/// project, else its folder.
fn top_row(project: &Path) -> Result<Value> {
    if kind_of(project) != Some(SOLUTION_KIND) {
        return tree_row(project, true);
    }
    Ok(json!({ "row": explorer::ROOT_ID, "label": "Solution", "kind": "root", "path": null, "children": [solution_project(project, false)?] }))
}

/// The one project of the solution at `solution`, which has the files of its folder
/// but, as the .NET plugin's, no path of its own.
fn solution_project(solution: &Path, with_children: bool) -> Result<Value> {
    let folder = solution.parent().context("a solution is in a folder")?;
    let mut row = tree_row(folder, with_children)?;
    row["row"] = json!(explorer::project_id(SOLUTION_PROJECT));
    row["kind"] = json!("project");
    row["path"] = Value::Null;
    Ok(row)
}

/// `path` as a row of `list_files`' tree, with the rows of what is in it when
/// `with_children`, else only how many there are.
fn tree_row(path: &Path, with_children: bool) -> Result<Value> {
    let label = path.file_name().map(|name| name.to_string_lossy().into_owned()).unwrap_or_default();
    if !path.is_dir() {
        return Ok(json!({ "row": explorer::file_id(path), "label": label, "kind": "file", "path": text(path) }));
    }
    let read = std::fs::read_dir(path).with_context(|| format!("No folder {} here", path.display()))?;
    let mut inside: Vec<PathBuf> = read.filter_map(|entry| entry.ok()).map(|entry| entry.path()).collect();
    if !with_children {
        return Ok(json!({ "row": explorer::dir_id(path), "label": label, "kind": "folder", "path": text(path), "children_count": inside.len() }));
    }
    inside.sort_by(|a, b| b.is_dir().cmp(&a.is_dir()).then_with(|| a.file_name().cmp(&b.file_name())));
    let children = inside.iter().map(|child| tree_row(child, false)).collect::<Result<Vec<_>>>()?;
    Ok(json!({ "row": explorer::dir_id(path), "label": label, "kind": "folder", "path": text(path), "children": children }))
}

/// The version of the file at `path` to revert it by: its contents' hash.
fn version(path: &Path) -> Result<String> {
    let mut hasher = std::hash::DefaultHasher::new();
    std::hash::Hash::hash(&std::fs::read(path)?, &mut hasher);
    Ok(format!("v1:{:x}", std::hash::Hasher::finish(&hasher)))
}

/// Add to `files` each file under `dir`, in the order of their paths.
fn files_under(dir: &Path, files: &mut Vec<PathBuf>) -> Result<()> {
    let read = std::fs::read_dir(dir).with_context(|| format!("No folder {} here", dir.display()))?;
    let mut inside: Vec<PathBuf> = read.filter_map(|entry| entry.ok()).map(|entry| entry.path()).collect();
    inside.sort();
    for path in inside {
        if path.file_name().is_some_and(|name| name == ".git") {
            continue;
        }
        match path.is_dir() {
            true => files_under(&path, files)?,
            false => files.push(path),
        }
    }
    Ok(())
}

/// Add to `files` each file under `dir` with the lines holding `query`, which
/// is lowercase, as `search_files` answers them.
fn search(dir: &Path, query: &str, files: &mut Vec<Value>) -> Result<()> {
    let read = std::fs::read_dir(dir).with_context(|| format!("No folder {} here", dir.display()))?;
    let mut inside: Vec<PathBuf> = read.filter_map(|entry| entry.ok()).map(|entry| entry.path()).collect();
    inside.sort();
    for path in inside {
        if path.is_dir() {
            search(&path, query, files)?;
            continue;
        }
        let Ok(content) = std::fs::read_to_string(&path) else {
            continue;
        };
        let matches: Vec<Value> = content
            .lines()
            .enumerate()
            .filter_map(|(ix, line)| {
                let column = line.to_lowercase().find(query)?;
                Some(json!({ "line": ix + 1, "column": column + 1, "text": line }))
            })
            .collect();
        if !matches.is_empty() {
            files.push(json!({ "path": text(&path), "matches": matches }));
        }
    }
    Ok(())
}

/// A path as code-code's messages carry it.
pub(super) fn text(path: &Path) -> String {
    path.to_string_lossy().into_owned()
}
