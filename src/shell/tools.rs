//! The MCP tools, run on the UI thread through the same methods the window uses.
//! `mcp::Tool` lists them; each has its handler here.

use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use gpui_kit::*;
use serde_json::{Value, json};

use super::Shell;
use crate::git;
use crate::mcp::{self, Tool, ToolArgs, ToolCall};
use crate::paths;
use crate::workspace::{BuildScope, RunState, Step, Workspace};

pub(super) enum ToolResult {
    Done(Value),
    /// Answered when the task ends (e.g. after a build).
    Later(Task<anyhow::Result<Value>>),
}

impl Shell {
    /// Serve MCP on localhost; tool calls arrive here and run on the UI thread.
    pub(super) fn start_mcp(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Result<(), String> {
        let port = self.state.borrow().mcp_port();
        let (calls, incoming) = smol::channel::unbounded::<ToolCall>();
        mcp::serve(port, calls).map_err(|e| format!("MCP server not started: port {port} is unavailable ({e})"))?;
        cx.spawn_in(window, async move |this, cx| {
            while let Ok(call) = incoming.recv().await {
                if this.update_in(cx, |shell, window, cx| shell.run_tool(call, window, cx)).is_err() {
                    break;
                }
            }
        })
        .detach();
        Ok(())
    }

    fn run_tool(&mut self, call: ToolCall, window: &mut Window, cx: &mut Context<Self>) {
        let reply = call.reply.clone();
        match self.tool(call.tool, &call.args, window, cx) {
            Ok(ToolResult::Done(value)) => {
                let _ = reply.try_send(Ok(value));
            }
            Ok(ToolResult::Later(task)) => cx
                .spawn(async move |_, _| {
                    let _ = reply.send(task.await.map_err(|e| format!("{e:#}"))).await;
                })
                .detach(),
            Err(e) => {
                let _ = reply.try_send(Err(format!("{e:#}")));
            }
        }
    }

    fn tool(&mut self, tool: Tool, args: &ToolArgs, window: &mut Window, cx: &mut Context<Self>) -> anyhow::Result<ToolResult> {
        match tool {
            Tool::ListProjects => Ok(ToolResult::Done(self.projects_json(cx))),
            Tool::GetStatus => self.get_status(args, window, cx),
            Tool::GetBuildErrors => self.get_build_errors(args, window, cx),
            Tool::Build => self.build(args, window, cx),
            Tool::Start => self.start(false, args, window, cx),
            Tool::Restart => self.start(true, args, window, cx),
            Tool::Stop => self.stop(args, window, cx),
            Tool::GetTerminalOutput => self.get_terminal_output(args, window, cx),
            Tool::ListTerminals | Tool::OpenTerminal | Tool::SelectTerminal | Tool::CloseTerminal
            | Tool::ExecuteTerminalCommand | Tool::SendTerminalInput | Tool::RenameTerminal | Tool::SetBottomPanelVisibility => {
                self.terminal_tool(tool, args, window, cx)
            }
            Tool::SetStartup => self.set_startup(args, window, cx),
            Tool::CreateStartupConfiguration => self.create_startup_configuration(args, window, cx),
            Tool::OpenFile => self.open_file(args, window, cx),
            Tool::NavigateBack => self.navigate_history(true, args, window, cx),
            Tool::NavigateForward => self.navigate_history(false, args, window, cx),
            Tool::OpenProject => self.open_project_tool(args, window, cx),
            Tool::ListWorktrees => self.list_worktrees(args),
            Tool::SwitchWorktree => self.switch_worktree(args, window, cx),
            Tool::SetBreakpoints => self.set_breakpoints(args, window, cx),
            Tool::ListBreakpoints => self.list_breakpoints(args, window, cx),
            Tool::GetDebugState => self.get_debug_state(args, window, cx),
            Tool::Continue => self.continue_debugging(None, args, window, cx),
            Tool::Step => self.step(args, window, cx),
            Tool::Pause => self.pause(args, window, cx),
            Tool::Evaluate => self.evaluate(args, window, cx),
            Tool::AddWatch => self.change_watches(true, args, window, cx),
            Tool::RemoveWatch => self.change_watches(false, args, window, cx),
            Tool::GetWatches => self.get_watches(args, window, cx),
            Tool::CreateFile => self.create(false, args, window, cx),
            Tool::CreateFolder => self.create(true, args, window, cx),
            Tool::Rename => self.rename(args, window, cx),
            Tool::Move => self.move_path(args, window, cx),
            Tool::CopyFile => self.copy_file(args, window, cx),
            Tool::Delete => self.delete(args, window, cx),
            Tool::GoToDefinition => self.go_to_definition(args, window, cx),
        }
    }

    fn get_status(&mut self, args: &ToolArgs, window: &mut Window, cx: &mut Context<Self>) -> anyhow::Result<ToolResult> {
        let workspace = self.resolve(args.text("project"), window, cx)?;
        Ok(ToolResult::Done(workspace.read(cx).status_json(cx)))
    }

    fn get_build_errors(&mut self, args: &ToolArgs, window: &mut Window, cx: &mut Context<Self>) -> anyhow::Result<ToolResult> {
        let workspace = self.resolve(args.text("project"), window, cx)?;
        Ok(ToolResult::Done(workspace.read(cx).build_report(cx)))
    }

    fn navigate_history(&mut self, backward: bool, args: &ToolArgs, window: &mut Window, cx: &mut Context<Self>) -> anyhow::Result<ToolResult> {
        let ix = self.project_index(args.text("project"))?;
        self.activate(ix, window, cx);
        let workspace = self.loaded_workspace(ix, window, cx)?;
        let result = workspace.update(cx, |workspace, cx| {
            let moved = workspace.navigate_history(backward, window, cx);
            let mut result = workspace.navigation_status(cx);
            result["moved"] = json!(moved);
            result
        });
        Ok(ToolResult::Done(result))
    }

    fn build(&mut self, args: &ToolArgs, window: &mut Window, cx: &mut Context<Self>) -> anyhow::Result<ToolResult> {
        let workspace = self.resolve(args.text("project"), window, cx)?;
        let scope = match args.text("target") {
            Some(target) if target.eq_ignore_ascii_case("startup") => BuildScope::StartupProjects,
            _ => BuildScope::Solution,
        };
        workspace.update(cx, |w, cx| w.mcp_build(scope, args.flag("rebuild", false), cx))?;
        Ok(self.after_build(workspace, args, cx))
    }

    /// Start the startup projects, stopping what runs first when `restart` is set.
    fn start(&mut self, restart: bool, args: &ToolArgs, window: &mut Window, cx: &mut Context<Self>) -> anyhow::Result<ToolResult> {
        let workspace = self.resolve(args.text("project"), window, cx)?;
        workspace.update(cx, |w, cx| {
            w.configure_startup(args.text("startup"), args.text("configuration"), cx)?;
            if restart {
                w.stop(cx);
            }
            w.mcp_start(args.flag("debug", false), cx)
        })?;
        Ok(self.after_build(workspace, args, cx))
    }

    fn stop(&mut self, args: &ToolArgs, window: &mut Window, cx: &mut Context<Self>) -> anyhow::Result<ToolResult> {
        let workspace = self.resolve(args.text("project"), window, cx)?;
        workspace.update(cx, |w, cx| w.stop(cx));
        Ok(ToolResult::Done(workspace.read(cx).build_report(cx)))
    }

    fn get_terminal_output(&mut self, args: &ToolArgs, window: &mut Window, cx: &mut Context<Self>) -> anyhow::Result<ToolResult> {
        let workspace = self.resolve(args.text("project"), window, cx)?;
        let tail = match args.value("tail_lines") {
            None => 200,
            Some(value) => value.as_u64().and_then(|tail| usize::try_from(tail).ok())
                .ok_or_else(|| anyhow::anyhow!("tail_lines must be a non-negative integer"))?,
        };
        Ok(ToolResult::Done(workspace.read(cx).terminal_output(args.value("terminal"), tail, cx)?))
    }

    fn set_startup(&mut self, args: &ToolArgs, window: &mut Window, cx: &mut Context<Self>) -> anyhow::Result<ToolResult> {
        let workspace = self.resolve(args.text("project"), window, cx)?;
        let (startup, configuration) = (args.text("startup"), args.text("configuration"));
        anyhow::ensure!(startup.is_some() || configuration.is_some(), "Give a startup and/or a configuration");
        workspace.update(cx, |w, cx| w.configure_startup(startup, configuration, cx))?;
        Ok(ToolResult::Done(workspace.read(cx).status_json(cx)))
    }

    fn create_startup_configuration(&mut self, args: &ToolArgs, window: &mut Window, cx: &mut Context<Self>) -> anyhow::Result<ToolResult> {
        let name = args.required_text("name")?;
        let projects = args.value("startup_projects").and_then(Value::as_array)
            .ok_or_else(|| anyhow::anyhow!("`startup_projects` must be an array of runnable project names or paths"))?;
        let projects: Vec<String> = projects.iter().map(|value| {
            value.as_str().filter(|name| !name.trim().is_empty()).map(str::to_string)
                .ok_or_else(|| anyhow::anyhow!("Every startup project must be a non-empty name or path"))
        }).collect::<anyhow::Result<_>>()?;
        let workspace = self.resolve(args.text("project"), window, cx)?;
        let file = workspace.update(cx, |w, cx| w.create_startup_configuration(name, &projects, args.flag("select", true), cx))?;
        let mut result = workspace.read(cx).status_json(cx);
        result["created"] = json!(name.trim());
        result["launch_file"] = json!(file);
        Ok(ToolResult::Done(result))
    }

    fn open_file(&mut self, args: &ToolArgs, window: &mut Window, cx: &mut Context<Self>) -> anyhow::Result<ToolResult> {
        let path = paths::normalize(Path::new(args.required_text("path")?));
        anyhow::ensure!(path.is_file(), "No such file: {}", path.display());
        let ix = self.project_for_path(&path, args.text("project"))?;
        self.activate(ix, window, cx);
        let workspace = self.loaded_workspace(ix, window, cx)?;
        let line = args.number("line").unwrap_or(1) as usize;
        let column = args.number("column").unwrap_or(1) as usize;
        workspace.update(cx, |w, cx| w.open_at(&path, line.max(1), column.max(1), window, cx));
        Ok(ToolResult::Done(json!({ "opened": path, "project": self.projects[ix].name.to_string() })))
    }

    fn open_project_tool(&mut self, args: &ToolArgs, window: &mut Window, cx: &mut Context<Self>) -> anyhow::Result<ToolResult> {
        let path = paths::normalize(Path::new(args.required_text("path")?));
        anyhow::ensure!(path.exists(), "No such file or folder: {}", path.display());
        let count = self.projects.len();
        let ix = self.try_open_project(path, window, cx)?;
        let project = &self.projects[ix];
        Ok(ToolResult::Done(json!({
            "project": project.name.to_string(),
            "path": project.path,
            "branch": project.detail.to_string(),
            "action": if self.projects.len() > count { "added" } else { "activated" },
            "hint": "Pass this path as `project` to build, start and the other tools.",
        })))
    }

    fn list_worktrees(&self, args: &ToolArgs) -> anyhow::Result<ToolResult> {
        let ix = self.project_index(args.text("project"))?;
        let dir = self.projects[ix].dir().to_path_buf();
        let root = git::repo_root(&dir).ok_or_else(|| anyhow::anyhow!("{} is not in a git repository", dir.display()))?;
        let worktrees: Vec<_> = git::worktrees(&root)
            .into_iter()
            .map(|w| {
                let open = self.projects.iter().find(|p| paths::relative_to(&p.path, &w.path).is_some()).map(|p| p.path.clone());
                json!({
                    "path": w.path,
                    "branch": w.branch,
                    "head": w.head,
                    "open_as_project": open,
                })
            })
            .collect();
        Ok(ToolResult::Done(json!({ "worktrees": worktrees })))
    }

    fn switch_worktree(&mut self, args: &ToolArgs, window: &mut Window, cx: &mut Context<Self>) -> anyhow::Result<ToolResult> {
        let source = self.project_index(args.text("project"))?;
        let worktree = paths::normalize(Path::new(args.required_text("worktree")?));
        let switched = self.switch_project_worktree(source, &worktree, window, cx)?;
        let project = &self.projects[switched.index];
        Ok(ToolResult::Done(json!({
            "mode": "replace",
            "changed": switched.changed,
            "reused_existing": switched.reused_existing,
            "previous_path": switched.previous_path,
            "worktree": switched.worktree,
            "project": project.name.to_string(),
            "path": project.path,
            "branch": project.detail.to_string(),
            "hint": "Pass path as project in subsequent MCP calls.",
        })))
    }

    fn set_breakpoints(&mut self, args: &ToolArgs, window: &mut Window, cx: &mut Context<Self>) -> anyhow::Result<ToolResult> {
        let workspace = self.resolve(args.text("project"), window, cx)?;
        let path = paths::normalize(Path::new(args.required_text("path")?));
        let lines = args
            .value("lines")
            .and_then(Value::as_array)
            .ok_or_else(|| anyhow::anyhow!("`lines` is required: a list of 1-based line numbers"))?
            .iter()
            .map(|line| line.as_u64().map(|l| l as usize).ok_or_else(|| anyhow::anyhow!("Invalid line: {line}")))
            .collect::<anyhow::Result<Vec<_>>>()?;
        workspace.update(cx, |w, cx| w.set_breakpoints(&path, &lines, cx))?;
        Ok(ToolResult::Done(workspace.read(cx).breakpoints_json()))
    }

    fn list_breakpoints(&mut self, args: &ToolArgs, window: &mut Window, cx: &mut Context<Self>) -> anyhow::Result<ToolResult> {
        let workspace = self.resolve(args.text("project"), window, cx)?;
        Ok(ToolResult::Done(workspace.read(cx).breakpoints_json()))
    }

    fn get_debug_state(&mut self, args: &ToolArgs, window: &mut Window, cx: &mut Context<Self>) -> anyhow::Result<ToolResult> {
        let workspace = self.resolve(args.text("project"), window, cx)?;
        Ok(self.debug_state_when_settled(workspace, args, false, cx))
    }

    /// Continue, or take one step when `step` is given.
    fn continue_debugging(&mut self, step: Option<Step>, args: &ToolArgs, window: &mut Window, cx: &mut Context<Self>) -> anyhow::Result<ToolResult> {
        let workspace = self.resolve(args.text("project"), window, cx)?;
        workspace.update(cx, |w, cx| w.mcp_continue(step, cx))?;
        Ok(self.debug_state_when_settled(workspace, args, true, cx))
    }

    fn step(&mut self, args: &ToolArgs, window: &mut Window, cx: &mut Context<Self>) -> anyhow::Result<ToolResult> {
        let step = match args.text("kind").unwrap_or("over") {
            "over" => Step::Over,
            "into" => Step::Into,
            "out" => Step::Out,
            other => anyhow::bail!("Unknown kind '{other}': over, into or out"),
        };
        self.continue_debugging(Some(step), args, window, cx)
    }

    fn pause(&mut self, args: &ToolArgs, window: &mut Window, cx: &mut Context<Self>) -> anyhow::Result<ToolResult> {
        let workspace = self.resolve(args.text("project"), window, cx)?;
        workspace.update(cx, |w, cx| w.mcp_pause(cx))?;
        Ok(self.debug_state_when_settled(workspace, args, true, cx))
    }

    fn evaluate(&mut self, args: &ToolArgs, window: &mut Window, cx: &mut Context<Self>) -> anyhow::Result<ToolResult> {
        let workspace = self.resolve(args.text("project"), window, cx)?;
        let (frame, depth) = (args.number("frame").unwrap_or(0) as usize, args.number("depth").unwrap_or(1) as usize);
        let evaluation = workspace.read(cx).mcp_evaluate(args.required_text("expression")?, frame, depth)?;
        Ok(ToolResult::Later(cx.spawn(async move |_, _| evaluation.await)))
    }

    /// Add (or remove) a watch expression; returns the watches as `get_watches` does.
    fn change_watches(&mut self, add: bool, args: &ToolArgs, window: &mut Window, cx: &mut Context<Self>) -> anyhow::Result<ToolResult> {
        let workspace = self.resolve(args.text("project"), window, cx)?;
        let expression = args.required_text("expression")?;
        workspace.update(cx, |w, cx| {
            if add {
                w.add_watch(expression, cx)
            } else {
                w.remove_watch(expression, cx)
            }
        })?;
        self.get_watches(args, window, cx)
    }

    fn get_watches(&mut self, args: &ToolArgs, window: &mut Window, cx: &mut Context<Self>) -> anyhow::Result<ToolResult> {
        let workspace = self.resolve(args.text("project"), window, cx)?;
        let (frame, depth) = (args.number("frame").unwrap_or(0) as usize, args.number("depth").unwrap_or(1) as usize);
        let report = workspace.read(cx).watches_report(frame, depth)?;
        Ok(ToolResult::Later(cx.spawn(async move |_, _| Ok(report.await))))
    }

    /// The debug state once there is nothing to wait for (see `Workspace::debug_settled`)
    /// or the timeout passed; at once when the call does not wait (`wait` by default).
    fn debug_state_when_settled(&self, workspace: Entity<Workspace>, args: &ToolArgs, wait: bool, cx: &mut Context<Self>) -> ToolResult {
        let wait = args.flag("wait", wait);
        let (frame, depth) = (args.number("frame").unwrap_or(0) as usize, args.number("depth").unwrap_or(1) as usize);
        let timeout = Duration::from_secs(args.number("timeout_seconds").unwrap_or(30));
        ToolResult::Later(cx.spawn(async move |_, cx| {
            let deadline = Instant::now() + timeout;
            while wait && Instant::now() < deadline && !cx.update(|cx| workspace.read(cx).debug_settled()) {
                cx.background_executor().timer(Duration::from_millis(300)).await;
            }
            cx.update(|cx| workspace.read(cx).debug_state(frame, depth))?.await
        }))
    }

    /// Create an empty file, or a folder, at `path`.
    fn create(&mut self, folder: bool, args: &ToolArgs, window: &mut Window, cx: &mut Context<Self>) -> anyhow::Result<ToolResult> {
        let (path, workspace) = self.path_and_workspace(args, window, cx)?;
        let dir = path.parent().ok_or_else(|| anyhow::anyhow!("{} has no folder", path.display()))?.to_path_buf();
        let name = paths::file_name(&path);
        let created = workspace.update(cx, |w, cx| w.create_path(&dir, &name, folder, window, cx))?;
        Ok(ToolResult::Done(json!({ "path": created })))
    }

    fn rename(&mut self, args: &ToolArgs, window: &mut Window, cx: &mut Context<Self>) -> anyhow::Result<ToolResult> {
        let (path, workspace) = self.path_and_workspace(args, window, cx)?;
        let name = args.required_text("new_name")?;
        let renamed = workspace.update(cx, |w, cx| w.rename_path(&path, name, cx))?;
        Ok(ToolResult::Done(json!({ "path": renamed })))
    }

    fn move_path(&mut self, args: &ToolArgs, window: &mut Window, cx: &mut Context<Self>) -> anyhow::Result<ToolResult> {
        let (path, workspace) = self.path_and_workspace(args, window, cx)?;
        let folder = paths::normalize(Path::new(args.required_text("to_folder")?));
        let moved = workspace.update(cx, |w, cx| w.move_path(&path, &folder, cx))?;
        Ok(ToolResult::Done(json!({ "path": moved })))
    }

    fn copy_file(&mut self, args: &ToolArgs, window: &mut Window, cx: &mut Context<Self>) -> anyhow::Result<ToolResult> {
        let (path, workspace) = self.path_and_workspace(args, window, cx)?;
        let folder = paths::normalize(Path::new(args.required_text("to_folder")?));
        let copy = workspace.update(cx, |w, cx| w.copy_path(&path, &folder, cx))?;
        Ok(ToolResult::Done(json!({ "path": copy })))
    }

    fn delete(&mut self, args: &ToolArgs, window: &mut Window, cx: &mut Context<Self>) -> anyhow::Result<ToolResult> {
        let (path, workspace) = self.path_and_workspace(args, window, cx)?;
        workspace.update(cx, |w, cx| w.delete_path(&path, window, cx))?;
        Ok(ToolResult::Done(json!({ "deleted": path })))
    }

    /// Where a symbol is defined, once the language server has loaded the solution
    /// (or the timeout passed: then it answers with what it knows).
    fn go_to_definition(&mut self, args: &ToolArgs, window: &mut Window, cx: &mut Context<Self>) -> anyhow::Result<ToolResult> {
        let (path, workspace) = self.path_and_workspace(args, window, cx)?;
        let line = args.number("line").ok_or_else(|| anyhow::anyhow!("`line` is required"))? as usize;
        let column = args.number("column").ok_or_else(|| anyhow::anyhow!("`column` is required"))? as usize;
        let timeout = Duration::from_secs(args.number("timeout_seconds").unwrap_or(120));
        workspace.update(cx, |w, cx| w.start_csharp_for(&path, cx))?;
        Ok(ToolResult::Later(cx.spawn(async move |_, cx| {
            let deadline = Instant::now() + timeout;
            while Instant::now() < deadline && !cx.update(|cx| workspace.read(cx).csharp_settled()) {
                cx.background_executor().timer(Duration::from_millis(300)).await;
            }
            let links = cx.update(|cx| workspace.read(cx).definitions_at(&path, line, column, cx))?.await?;
            Ok(cx.update(|cx| workspace.read(cx).definitions_json(&links, cx)))
        })))
    }

    /// The `path` a file tool acts on, and the project it acts in: the one named, else
    /// the one whose folder holds the path.
    fn path_and_workspace(&mut self, args: &ToolArgs, window: &mut Window, cx: &mut Context<Self>) -> anyhow::Result<(PathBuf, Entity<Workspace>)> {
        let path = paths::normalize(Path::new(args.required_text("path")?));
        anyhow::ensure!(path.is_absolute(), "`path` must be absolute: {}", path.display());
        let ix = self.project_for_path(&path, args.text("project"))?;
        Ok((path, self.loaded_workspace(ix, window, cx)?))
    }

    /// The project named by `query`, else the one whose folder holds `path` (the innermost
    /// one if several do), else the active one.
    fn project_for_path(&self, path: &Path, query: Option<&str>) -> anyhow::Result<usize> {
        if let Some(query) = query {
            return self.find_project(query);
        }
        self.projects
            .iter()
            .enumerate()
            .filter_map(|(ix, p)| Some(p.dir()).filter(|dir| paths::relative_to(path, dir).is_some()).map(|dir| (ix, dir.as_os_str().len())))
            .max_by_key(|(_, len)| *len)
            .map(|(ix, _)| ix)
            .or(self.active)
            .ok_or_else(|| anyhow::anyhow!("No project is open"))
    }

    /// Report a build that was just started, after it ends unless the call says not to wait.
    fn after_build(&self, workspace: Entity<Workspace>, args: &ToolArgs, cx: &mut Context<Self>) -> ToolResult {
        if !args.flag("wait", true) {
            return ToolResult::Done(workspace.read(cx).status_json(cx));
        }
        let timeout = Duration::from_secs(args.number("timeout_seconds").unwrap_or(600));
        ToolResult::Later(cx.spawn(async move |_, cx| {
            let deadline = Instant::now() + timeout;
            loop {
                cx.background_executor().timer(Duration::from_millis(300)).await;
                let building = cx.update(|cx| workspace.read(cx).run_state() == RunState::Building);
                if !building {
                    break;
                }
                if Instant::now() >= deadline {
                    anyhow::bail!("Still building after {}s; check again with get_build_errors", timeout.as_secs());
                }
            }
            Ok(cx.update(|cx| workspace.read(cx).build_report(cx)))
        }))
    }

    fn projects_json(&self, cx: &App) -> Value {
        let projects: Vec<_> = self
            .projects
            .iter()
            .enumerate()
            .map(|(ix, p)| {
                let workspace = p.workspace.as_ref().map(|w| w.read(cx));
                json!({
                    "name": p.name.to_string(),
                    "path": p.path,
                    "kind": p.kind.as_str(),
                    "branch": p.detail.to_string(),
                    "active": self.active == Some(ix),
                    "loaded": workspace.is_some(),
                    "state": workspace.map_or("not loaded", |w| w.run_state().as_str()),
                })
            })
            .collect();
        json!({ "projects": projects })
    }

    /// The project a tool call names (the active one when it names none), loaded if needed.
    fn resolve(&mut self, query: Option<&str>, window: &mut Window, cx: &mut Context<Self>) -> anyhow::Result<Entity<Workspace>> {
        let ix = self.project_index(query)?;
        self.loaded_workspace(ix, window, cx)
    }

    /// The index of the project a tool call names, or of the active one when it names none.
    pub(super) fn project_index(&self, query: Option<&str>) -> anyhow::Result<usize> {
        match query {
            Some(query) => self.find_project(query),
            None => self.active.ok_or_else(|| anyhow::anyhow!("No project is open in code-code")),
        }
    }

    fn find_project(&self, query: &str) -> anyhow::Result<usize> {
        super::project_paths::find(&self.projects, query)
    }
}
