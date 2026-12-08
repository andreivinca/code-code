//! The window root: the Projects panel on the left and one live workspace per open project.
//!
//! A project keeps its documents, terminals (and the processes in them) and explorer state
//! while another project is shown. Projects load the first time they are selected.

use std::cell::RefCell;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::time::{Duration, Instant};

use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::menu::{ContextMenuExt as _, DropdownMenu as _, PopupMenuItem};
use gpui_kit::component::resizable::{HandleEdge, resize_handle};
use gpui_kit::component::{ActiveTheme as _, Icon, IconName, Sizable as _, h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use serde_json::{Value, json};

use crate::mcp::{self, ToolCall};
use crate::solution::{Solution, same_path};
use crate::state::{AppState, SharedState};
use crate::workspace::{RunState, Workspace};

struct Project {
    path: PathBuf,
    name: SharedString,
    /// Git branch, or the parent folder, to tell worktrees of one solution apart.
    detail: SharedString,
    workspace: Option<Entity<Workspace>>,
    _observe: Option<Subscription>,
}

impl Project {
    fn new(path: PathBuf) -> Self {
        let name = if path.is_dir() { path.file_name() } else { path.file_stem() };
        let name = name.map(|n| n.to_string_lossy().into_owned()).unwrap_or_else(|| path.display().to_string());
        Self { detail: describe(&path), name: name.into(), path, workspace: None, _observe: None }
    }
}

enum ToolResult {
    Done(Value),
    /// Answered when the task ends (e.g. after a build).
    Later(Task<anyhow::Result<Value>>),
}

pub struct Shell {
    state: SharedState,
    panel: Entity<ProjectsPanel>,
    projects: Vec<Project>,
    active: Option<usize>,
    /// The start page, shown while no project is open.
    start: Option<Entity<Workspace>>,
}

impl Shell {
    pub fn new(open: Option<PathBuf>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let state: SharedState = Rc::new(RefCell::new(AppState::load()));
        let weak = cx.weak_entity();
        let width = state.borrow().projects_width.map(px).unwrap_or(px(220.)).clamp(MIN_PANEL_WIDTH, MAX_PANEL_WIDTH);
        let panel = cx.new(|_| ProjectsPanel { shell: weak, state: state.clone(), width });

        let (mut paths, last_active) = {
            let s = state.borrow();
            let mut paths = s.projects.clone();
            // First run with projects: start from the last solution.
            if paths.is_empty() {
                paths.extend(s.recent.first().cloned());
            }
            (paths, s.active_project.clone())
        };
        paths.retain(|p| p.exists());

        let mut this = Self { state, panel, projects: paths.into_iter().map(Project::new).collect(), active: None, start: None };
        this.install_close_guard(window, cx);
        let mcp_error = this.start_mcp(window, cx).err();
        match open {
            Some(path) => this.open_project(path, window, cx),
            None => {
                let ix = last_active
                    .and_then(|a| this.projects.iter().position(|p| same_path(&p.path, &a)))
                    .or((!this.projects.is_empty()).then_some(0));
                match ix {
                    Some(ix) => this.activate(ix, window, cx),
                    None => this.show_start(window, cx),
                }
            }
        }
        if let (Some(error), Some(workspace)) = (mcp_error, this.current()) {
            workspace.update(cx, |w, cx| w.set_status(error, cx));
        }
        this
    }

    // ------------------------------------------------------------ MCP

    /// Serve MCP on localhost; tool calls arrive here and run on the UI thread.
    fn start_mcp(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Result<(), String> {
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
        match self.tool(&call.name, &call.args, window, cx) {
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

    fn tool(&mut self, name: &str, args: &Value, window: &mut Window, cx: &mut Context<Self>) -> anyhow::Result<ToolResult> {
        let text = |key: &str| args.get(key).and_then(Value::as_str).filter(|s| !s.trim().is_empty());
        let flag = |key: &str, default: bool| args.get(key).and_then(Value::as_bool).unwrap_or(default);
        let timeout = Duration::from_secs(args.get("timeout_seconds").and_then(Value::as_u64).unwrap_or(600));
        Ok(match name {
            "list_projects" => ToolResult::Done(self.projects_json(cx)),
            "get_status" => {
                let workspace = self.resolve(text("project"), window, cx)?;
                ToolResult::Done(workspace.read(cx).status_json(cx))
            }
            "get_build_errors" => {
                let workspace = self.resolve(text("project"), window, cx)?;
                ToolResult::Done(workspace.read(cx).build_report(cx))
            }
            "build" => {
                let workspace = self.resolve(text("project"), window, cx)?;
                let all = text("target").is_none_or(|t| !t.eq_ignore_ascii_case("startup"));
                workspace.update(cx, |w, cx| w.mcp_build(all, flag("rebuild", false), cx))?;
                self.after_build(workspace, flag("wait", true), timeout, cx)
            }
            "start" | "restart" => {
                let workspace = self.resolve(text("project"), window, cx)?;
                workspace.update(cx, |w, cx| {
                    if name == "restart" {
                        w.stop(cx);
                    }
                    w.mcp_start(cx)
                })?;
                self.after_build(workspace, flag("wait", true), timeout, cx)
            }
            "stop" => {
                let workspace = self.resolve(text("project"), window, cx)?;
                workspace.update(cx, |w, cx| w.stop(cx));
                ToolResult::Done(workspace.read(cx).build_report(cx))
            }
            "get_terminal_output" => {
                let workspace = self.resolve(text("project"), window, cx)?;
                let tail = args.get("tail_lines").and_then(Value::as_u64).unwrap_or(200) as usize;
                ToolResult::Done(workspace.read(cx).terminal_output(args.get("terminal"), tail, cx)?)
            }
            "set_startup" => {
                let workspace = self.resolve(text("project"), window, cx)?;
                let (startup, configuration) = (text("startup"), text("configuration"));
                anyhow::ensure!(startup.is_some() || configuration.is_some(), "Give a startup and/or a configuration");
                workspace.update(cx, |w, cx| -> anyhow::Result<()> {
                    if let Some(configuration) = configuration {
                        w.set_configuration_named(configuration, cx)?;
                    }
                    if let Some(startup) = startup {
                        w.set_startup_named(startup, cx)?;
                    }
                    Ok(())
                })?;
                ToolResult::Done(workspace.read(cx).status_json(cx))
            }
            "open_file" => {
                let path = PathBuf::from(text("path").ok_or_else(|| anyhow::anyhow!("`path` is required"))?);
                anyhow::ensure!(path.is_file(), "No such file: {}", path.display());
                let ix = match text("project") {
                    Some(query) => self.find_project(query)?,
                    // The project whose folder holds the file, the innermost one if several do.
                    None => self
                        .projects
                        .iter()
                        .enumerate()
                        .filter_map(|(ix, p)| p.path.parent().filter(|dir| path.starts_with(dir)).map(|dir| (ix, dir.as_os_str().len())))
                        .max_by_key(|(_, len)| *len)
                        .map(|(ix, _)| ix)
                        .or(self.active)
                        .ok_or_else(|| anyhow::anyhow!("No project is open"))?,
                };
                self.activate(ix, window, cx);
                let workspace = self.loaded_workspace(ix, window, cx)?;
                let line = args.get("line").and_then(Value::as_u64).unwrap_or(1) as usize;
                let column = args.get("column").and_then(Value::as_u64).unwrap_or(1) as usize;
                workspace.update(cx, |w, cx| w.open_at(&path, line.max(1), column.max(1), window, cx));
                ToolResult::Done(json!({ "opened": path, "project": self.projects[ix].name.to_string() }))
            }
            "open_project" => {
                let path = PathBuf::from(text("path").ok_or_else(|| anyhow::anyhow!("`path` is required"))?);
                anyhow::ensure!(path.exists(), "No such file or folder: {}", path.display());
                let ix = self.try_open_project(path, window, cx)?;
                let project = &self.projects[ix];
                ToolResult::Done(json!({
                    "project": project.name.to_string(),
                    "path": project.path,
                    "branch": project.detail.to_string(),
                    "hint": "Pass this path as `project` to build, start and the other tools.",
                }))
            }
            "list_worktrees" => {
                let ix = match text("project") {
                    Some(query) => self.find_project(query)?,
                    None => self.active.ok_or_else(|| anyhow::anyhow!("No project is open in code-code"))?,
                };
                let dir = self.projects[ix].path.parent().map(Path::to_path_buf).unwrap_or_default();
                let root = crate::git::repo_root(&dir).ok_or_else(|| anyhow::anyhow!("{} is not in a git repository", dir.display()))?;
                let worktrees: Vec<_> = crate::git::worktrees(&root)
                    .into_iter()
                    .map(|w| {
                        let open = self.projects.iter().find(|p| p.path.starts_with(&w.path)).map(|p| p.path.clone());
                        json!({
                            "path": w.path,
                            "branch": w.branch,
                            "head": w.head,
                            "open_as_project": open,
                        })
                    })
                    .collect();
                ToolResult::Done(json!({ "worktrees": worktrees }))
            }
            _ => anyhow::bail!("Unknown tool: {name}"),
        })
    }

    /// Report a build that was just started, after it ends when `wait` is set.
    fn after_build(&self, workspace: Entity<Workspace>, wait: bool, timeout: Duration, cx: &mut Context<Self>) -> ToolResult {
        if !wait {
            return ToolResult::Done(workspace.read(cx).status_json(cx));
        }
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
        let ix = match query {
            Some(query) => self.find_project(query)?,
            None => self.active.ok_or_else(|| anyhow::anyhow!("No project is open in code-code"))?,
        };
        self.loaded_workspace(ix, window, cx)
    }

    fn find_project(&self, query: &str) -> anyhow::Result<usize> {
        let by_path: Vec<usize> = (0..self.projects.len()).filter(|&ix| same_path(&self.projects[ix].path, Path::new(query))).collect();
        let matches: Vec<usize> = if by_path.is_empty() {
            (0..self.projects.len())
                .filter(|&ix| self.projects[ix].name.eq_ignore_ascii_case(query) || self.projects[ix].detail.eq_ignore_ascii_case(query))
                .collect()
        } else {
            by_path
        };
        match matches.as_slice() {
            [ix] => Ok(*ix),
            [] => anyhow::bail!("No project '{query}'; see list_projects"),
            many => anyhow::bail!(
                "'{query}' matches several projects; use the path: {}",
                many.iter().map(|&ix| self.projects[ix].path.display().to_string()).collect::<Vec<_>>().join(", ")
            ),
        }
    }

    fn loaded_workspace(&mut self, ix: usize, window: &mut Window, cx: &mut Context<Self>) -> anyhow::Result<Entity<Workspace>> {
        if self.projects[ix].workspace.is_none() {
            let solution = Solution::open(&self.projects[ix].path)?;
            self.attach(ix, Rc::new(solution), window, cx);
            cx.notify();
        }
        Ok(self.projects[ix].workspace.clone().expect("attached above"))
    }

    fn current(&self) -> Option<Entity<Workspace>> {
        match self.active {
            Some(ix) => self.projects[ix].workspace.clone(),
            None => self.start.clone(),
        }
    }

    fn loaded(&self) -> Vec<Entity<Workspace>> {
        self.projects.iter().filter_map(|p| p.workspace.clone()).chain(self.start.clone()).collect()
    }

    fn new_workspace(&self, solution: Option<Rc<Solution>>, window: &mut Window, cx: &mut Context<Self>) -> Entity<Workspace> {
        let (shell, panel, state) = (cx.weak_entity(), self.panel.clone(), self.state.clone());
        cx.new(|cx| Workspace::new(solution, shell, panel, state, window, cx))
    }

    /// Show the project at `ix`, loading it the first time.
    pub fn activate(&mut self, ix: usize, window: &mut Window, cx: &mut Context<Self>) {
        if self.projects[ix].workspace.is_none() {
            match Solution::open(&self.projects[ix].path) {
                Ok(s) => self.attach(ix, Rc::new(s), window, cx),
                Err(e) => {
                    let message = format!("Could not open {}", self.projects[ix].path.display());
                    let _ = window.prompt(PromptLevel::Critical, &message, Some(&format!("{e:#}")), &["OK"], cx);
                    if self.current().is_none() {
                        self.show_start(window, cx);
                    }
                    return;
                }
            }
        }
        if let Some(start) = self.start.take() {
            start.update(cx, |w, cx| w.shutdown(cx));
        }
        self.active = Some(ix);
        let project = &mut self.projects[ix];
        project.detail = describe(&project.path);
        window.set_window_title(&format!("{} - code-code", project.name));
        if let Some(workspace) = project.workspace.clone() {
            workspace.update(cx, |w, cx| w.focus_default(window, cx));
        }
        self.persist();
        cx.notify();
    }

    fn attach(&mut self, ix: usize, solution: Rc<Solution>, window: &mut Window, cx: &mut Context<Self>) {
        let workspace = self.new_workspace(Some(solution.clone()), window, cx);
        let project = &mut self.projects[ix];
        project.path = solution.path.clone();
        project.name = solution.name.clone().into();
        // Redraw the Projects panel when a background project starts or stops running.
        project._observe = Some(cx.observe(&workspace, |_, _, cx| cx.notify()));
        project.workspace = Some(workspace);
    }

    /// Switch to `path` if it is already a project, otherwise add it.
    pub fn open_project(&mut self, path: PathBuf, window: &mut Window, cx: &mut Context<Self>) {
        if let Err(e) = self.try_open_project(path.clone(), window, cx) {
            let message = format!("Could not open {}", path.display());
            let _ = window.prompt(PromptLevel::Critical, &message, Some(&format!("{e:#}")), &["OK"], cx);
            if self.current().is_none() {
                self.show_start(window, cx);
            }
        }
    }

    /// Open (or show, if open) the solution at `path`, or the one in that folder, and
    /// return its index. A worktree folder without a solution at its top resolves to the
    /// solution an open project has at the same place in its own worktree.
    fn try_open_project(&mut self, path: PathBuf, window: &mut Window, cx: &mut Context<Self>) -> anyhow::Result<usize> {
        if let Some(ix) = self.projects.iter().position(|p| same_path(&p.path, &path)) {
            self.activate(ix, window, cx);
            return Ok(ix);
        }
        let solution = match Solution::open(&path) {
            Ok(s) => s,
            Err(e) if path.is_dir() => self
                .projects
                .iter()
                .find_map(|p| crate::git::same_file_in_worktree(&p.path, &path))
                .and_then(|found| Solution::open(&found).ok())
                .ok_or(e)?,
            Err(e) => return Err(e),
        };
        // A folder resolves to the solution inside it, which may already be open.
        if let Some(ix) = self.projects.iter().position(|p| same_path(&p.path, &solution.path)) {
            self.activate(ix, window, cx);
            return Ok(ix);
        }
        self.projects.push(Project::new(solution.path.clone()));
        let ix = self.projects.len() - 1;
        self.attach(ix, Rc::new(solution), window, cx);
        self.activate(ix, window, cx);
        Ok(ix)
    }

    /// Close a project, asking first if it has unsaved changes.
    pub fn close_project(&mut self, workspace: &Entity<Workspace>, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(ix) = self.projects.iter().position(|p| p.workspace.as_ref() == Some(workspace)) {
            self.close_project_at(ix, window, cx);
        }
    }

    pub fn close_project_at(&mut self, ix: usize, window: &mut Window, cx: &mut Context<Self>) {
        let Some(project) = self.projects.get(ix) else { return };
        let dirty = project.workspace.as_ref().map_or(0, |w| w.read(cx).dirty_count());
        if dirty == 0 {
            self.remove_project(ix, window, cx);
            return;
        }
        let answer = window.prompt(
            PromptLevel::Warning,
            &format!("Save changes to {dirty} file(s) in {} before closing it?", project.name),
            None,
            &["Save All", "Don't Save", "Cancel"],
            cx,
        );
        let path = project.path.clone();
        cx.spawn_in(window, async move |this, cx| {
            let choice = answer.await.unwrap_or(2);
            if choice == 2 {
                return;
            }
            let _ = this.update_in(cx, |this, window, cx| {
                let Some(ix) = this.projects.iter().position(|p| p.path == path) else { return };
                if let Some(workspace) = this.projects[ix].workspace.clone() {
                    workspace.update(cx, |w, cx| if choice == 0 { w.save_all(cx) } else { w.discard_changes() });
                }
                this.remove_project(ix, window, cx);
            });
        })
        .detach();
    }

    fn remove_project(&mut self, ix: usize, window: &mut Window, cx: &mut Context<Self>) {
        let project = self.projects.remove(ix);
        if let Some(workspace) = project.workspace {
            workspace.update(cx, |w, cx| w.shutdown(cx));
        }
        match self.active {
            Some(a) if a == ix => {
                self.active = None;
                if self.projects.is_empty() {
                    self.show_start(window, cx);
                } else {
                    self.activate(ix.min(self.projects.len() - 1), window, cx);
                }
            }
            Some(a) if a > ix => self.active = Some(a - 1),
            _ => {}
        }
        self.persist();
        cx.notify();
    }

    fn show_start(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.active = None;
        if self.start.is_none() {
            self.start = Some(self.new_workspace(None, window, cx));
        }
        window.set_window_title("code-code");
        if let Some(start) = self.start.clone() {
            start.update(cx, |w, cx| w.focus_default(window, cx));
        }
        cx.notify();
    }

    fn persist(&self) {
        let mut state = self.state.borrow_mut();
        state.projects = self.projects.iter().map(|p| p.path.clone()).collect();
        state.active_project = self.active.map(|ix| self.projects[ix].path.clone());
        state.save();
    }

    /// Ask before closing the window when any project has unsaved changes.
    fn install_close_guard(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let weak = cx.weak_entity();
        window.on_window_should_close(cx, move |window, cx| {
            let Some(this) = weak.upgrade() else { return true };
            this.read(cx).persist();
            let workspaces = this.read(cx).loaded();
            let dirty: usize = workspaces.iter().map(|w| w.read(cx).dirty_count()).sum();
            if dirty == 0 {
                for w in &workspaces {
                    w.update(cx, |w, cx| w.shutdown(cx));
                }
                return true;
            }
            let answer = window.prompt(
                PromptLevel::Warning,
                &format!("Save changes to {dirty} file(s) before closing?"),
                None,
                &["Save All", "Don't Save", "Cancel"],
                cx,
            );
            window
                .spawn(cx, async move |cx| {
                    let choice = answer.await.unwrap_or(2);
                    if choice == 2 {
                        return;
                    }
                    let _ = cx.update(|window, cx| {
                        for w in &workspaces {
                            w.update(cx, |w, cx| {
                                if choice == 0 { w.save_all(cx) } else { w.discard_changes() }
                                w.shutdown(cx);
                            });
                        }
                        window.remove_window();
                    });
                })
                .detach();
            false
        });
    }
}

impl Render for Shell {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div().size_full().children(self.current())
    }
}

/// The list of projects on the left. Shared by every workspace, which places it in its layout.
pub struct ProjectsPanel {
    shell: WeakEntity<Shell>,
    state: SharedState,
    width: Pixels,
}

const MIN_PANEL_WIDTH: Pixels = px(140.);
const MAX_PANEL_WIDTH: Pixels = px(600.);

impl ProjectsPanel {
    pub fn width(&self) -> Pixels {
        self.width
    }
}

/// Dragged while resizing the Projects panel.
struct ResizePanel;

impl Render for ResizePanel {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        Empty
    }
}

struct Row {
    name: SharedString,
    detail: SharedString,
    path: PathBuf,
    active: bool,
    run_state: Option<RunState>,
    dirty: bool,
}

impl Render for ProjectsPanel {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme();
        let (fg, muted, hover, active_bg, border) =
            (theme.foreground, theme.muted_foreground, theme.list_hover, theme.list_active, theme.border);
        let rows: Vec<Row> = match self.shell.upgrade() {
            Some(shell) => {
                let shell = shell.read(cx);
                shell
                    .projects
                    .iter()
                    .enumerate()
                    .map(|(ix, p)| {
                        let workspace = p.workspace.as_ref().map(|w| w.read(cx));
                        Row {
                            name: p.name.clone(),
                            detail: p.detail.clone(),
                            path: p.path.clone(),
                            active: shell.active == Some(ix),
                            run_state: workspace.map(|w| w.run_state()),
                            dirty: workspace.is_some_and(|w| w.dirty_count() > 0),
                        }
                    })
                    .collect()
            }
            None => Vec::new(),
        };
        let shell = self.shell.clone();

        let header = h_flex()
            .h(px(30.))
            .flex_none()
            .px_2()
            .gap_1()
            .border_b_1()
            .border_color(border)
            .text_sm()
            .child(div().flex_1().font_weight(FontWeight::SEMIBOLD).child("Projects"))
            .child({
                let shell = shell.clone();
                Button::new("add-project").icon(IconName::Plus).ghost().xsmall().tooltip("Add Project").dropdown_menu(move |menu, _, _| {
                    let (s1, s2) = (shell.clone(), shell.clone());
                    menu.item(PopupMenuItem::new("Open Solution...").on_click(move |_, window, cx| prompt_open(s1.clone(), false, window, cx)))
                        .item(PopupMenuItem::new("Open Folder...").on_click(move |_, window, cx| prompt_open(s2.clone(), true, window, cx)))
                })
            });

        let items = rows.into_iter().enumerate().map(|(ix, row)| {
            let group: SharedString = format!("project-{ix}").into();
            let dot: Option<Hsla> = match row.run_state {
                Some(RunState::Building) => Some(rgb(0xca5100).into()),
                Some(RunState::Running) => Some(rgb(0x4ec94e).into()),
                _ => None,
            };
            let (s_click, s_close, s_menu) = (shell.clone(), shell.clone(), shell.clone());
            let close = div()
                .id(("close-project", ix))
                .size(px(16.))
                .flex_none()
                .flex()
                .items_center()
                .justify_center()
                .rounded_sm()
                .hover(|s| s.bg(hover))
                .on_click(move |_, window, cx| {
                    cx.stop_propagation();
                    let _ = s_close.update(cx, |s, cx| s.close_project_at(ix, window, cx));
                })
                .map(|el| {
                    if row.dirty {
                        el.child(div().size(px(6.)).rounded_full().bg(muted).group_hover(group.clone(), |s| s.invisible()))
                    } else {
                        el.child(div().invisible().group_hover(group.clone(), |s| s.visible()).child(Icon::new(IconName::Close).xsmall().text_color(muted)))
                    }
                });
            let path = row.path.clone();
            h_flex()
                .id(("project", ix))
                .group(group.clone())
                .px_2()
                .py_1()
                .gap_2()
                .cursor_pointer()
                .when(row.active, |el| el.bg(active_bg))
                .when(!row.active, |el| el.hover(|s| s.bg(hover)))
                .child(div().size(px(7.)).flex_none().rounded_full().when_some(dot, |d, c| d.bg(c)))
                .child(
                    v_flex()
                        .flex_1()
                        .min_w_0()
                        .child(div().text_sm().truncate().text_color(if row.active { fg } else { muted }).child(row.name.clone()))
                        .child(div().text_xs().truncate().text_color(muted).child(row.detail.clone())),
                )
                .child(close)
                .on_click(move |_, window, cx| {
                    let _ = s_click.update(cx, |s, cx| s.activate(ix, window, cx));
                })
                .context_menu(move |menu, _, _| {
                    let (s1, p1, p2) = (s_menu.clone(), path.clone(), path.clone());
                    menu.item(PopupMenuItem::new("Close Project").on_click(move |_, window, cx| {
                        let _ = s1.update(cx, |s, cx| s.close_project_at(ix, window, cx));
                    }))
                    .separator()
                    .item(PopupMenuItem::new("Copy Full Path").on_click(move |_, _, cx| {
                        cx.write_to_clipboard(ClipboardItem::new_string(p1.display().to_string()));
                    }))
                    .item(PopupMenuItem::new("Open Containing Folder").on_click(move |_, _, cx| cx.reveal_path(&p2)))
                })
        });

        v_flex()
            .id("projects-panel")
            .relative()
            .w(self.width)
            .h_full()
            .flex_none()
            .bg(crate::tabs::left_column_bg())
            .on_drag_move(cx.listener(|this, e: &DragMoveEvent<ResizePanel>, _, cx| {
                this.width = (e.event.position.x - e.bounds.left()).clamp(MIN_PANEL_WIDTH, MAX_PANEL_WIDTH);
                // Saved with the next state write (switching projects, opening files, closing).
                this.state.borrow_mut().projects_width = Some(f32::from(this.width));
                cx.notify();
            }))
            .child(header)
            .child(v_flex().id("projects-list").flex_1().min_h_0().overflow_y_scroll().children(items))
            .child(
                // The design system's divider, the same one the resizable panels use.
                resize_handle::<ResizePanel, ResizePanel>("projects-resize", Axis::Horizontal)
                    .inside(HandleEdge::Trailing)
                    .on_drag(ResizePanel, |_, _, _, cx| cx.new(|_| ResizePanel)),
            )
    }
}

fn prompt_open(shell: WeakEntity<Shell>, directories: bool, window: &mut Window, cx: &mut App) {
    let prompt = if directories { "Open Folder" } else { "Open Solution" };
    let rx = cx.prompt_for_paths(PathPromptOptions { files: !directories, directories, multiple: false, prompt: Some(prompt.into()) });
    window
        .spawn(cx, async move |cx| {
            if let Ok(Ok(Some(paths))) = rx.await {
                if let Some(path) = paths.into_iter().next() {
                    let _ = cx.update(|window, cx| shell.update(cx, |s, cx| s.open_project(path, window, cx)));
                }
            }
        })
        .detach();
}

/// The git branch of the folder holding `path` (worktrees included), else that folder's parent name.
fn describe(path: &Path) -> SharedString {
    let dir = if path.is_dir() { path } else { path.parent().unwrap_or(path) };
    git_branch(dir)
        .or_else(|| dir.parent().and_then(|p| p.file_name()).map(|n| n.to_string_lossy().into_owned()))
        .unwrap_or_default()
        .into()
}

/// The checked-out branch (or short commit when detached) of the repository holding `dir`.
pub fn git_branch(dir: &Path) -> Option<String> {
    // A `.git` without a readable HEAD (e.g. a stray folder left by Visual Studio) is skipped.
    dir.ancestors().find_map(|d| {
        let git = d.join(".git");
        let head = if git.is_dir() {
            git.join("HEAD")
        } else if git.is_file() {
            // A worktree: `.git` is a file pointing at its own git dir.
            let text = std::fs::read_to_string(&git).ok()?;
            let gitdir = PathBuf::from(text.trim().strip_prefix("gitdir:")?.trim());
            if gitdir.is_relative() { d.join(gitdir) } else { gitdir }.join("HEAD")
        } else {
            return None;
        };
        let head = std::fs::read_to_string(head).ok()?;
        let head = head.trim();
        Some(match head.strip_prefix("ref: refs/heads/") {
            Some(branch) => branch.to_string(),
            None => head.chars().take(7).collect(),
        })
    })
}

#[cfg(test)]
mod tests {
    use super::git_branch;

    #[test]
    fn finds_branch_past_stray_git_folders_and_in_worktrees() {
        let root = std::env::temp_dir().join(format!("code-code-git-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let src = root.join("src");
        std::fs::create_dir_all(root.join(".git")).unwrap();
        std::fs::create_dir_all(src.join(".git")).unwrap();
        std::fs::write(root.join(".git/HEAD"), "ref: refs/heads/feature/x\n").unwrap();
        assert_eq!(git_branch(&src).as_deref(), Some("feature/x"));

        let worktree = root.join("wt");
        let gitdir = root.join(".git/worktrees/wt");
        std::fs::create_dir_all(&worktree).unwrap();
        std::fs::create_dir_all(&gitdir).unwrap();
        std::fs::write(gitdir.join("HEAD"), "ref: refs/heads/other\n").unwrap();
        std::fs::write(worktree.join(".git"), format!("gitdir: {}\n", gitdir.display())).unwrap();
        assert_eq!(git_branch(&worktree).as_deref(), Some("other"));
        let _ = std::fs::remove_dir_all(&root);
    }
}
