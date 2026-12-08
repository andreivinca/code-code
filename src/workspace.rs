//! The main window: toolbar, editor tabs, Solution Explorer, terminal tabs and status bar.

use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::time::Duration;

use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::input::{Editor, EditorState, InputEvent, TabSize};
use gpui_kit::component::list::ListItem;
use gpui_kit::component::menu::{ContextMenuExt as _, DropdownMenu as _, PopupMenuItem};

use gpui_kit::component::tree::{TreeItem, TreeState, tree};
use gpui_kit::component::{
    ActiveTheme as _, Disableable as _, Icon, IconName, Sizable as _, TitleBar, h_flex, h_resizable, resizable_panel, v_flex,
    v_resizable,
};
use gpui_kit::*;
use gpui_kit::prelude::FluentBuilder as _;
use serde_json::json;
use smol::channel::{Sender, unbounded};

use crate::document::{self, TextFormat};
use crate::explorer::{self, Node, NodeKind};
use crate::runner::{self, RunTarget};
use crate::shell::{ProjectsPanel, Shell};
use crate::solution::Solution;
use crate::state::SharedState;
use crate::terminal::{TerminalEvent, TerminalKind, TerminalView};

gpui_kit::actions!(
    code_code,
    [
        OpenSolution,
        OpenFile,
        CloseSolution,
        Save,
        SaveAll,
        CloseTab,
        NextTab,
        PreviousTab,
        Start,
        StartWithoutDebugging,
        Stop,
        Restart,
        BuildSolution,
        RebuildSolution,
        BuildStartup,
        ToggleTerminal,
        NewTerminal,
        RevealInExplorer,
    ]
);

/// `mod!("s")` is Cmd+S on macOS and Ctrl+S elsewhere (like Visual Studio).
macro_rules! m {
    ($keys:literal) => {
        if cfg!(target_os = "macos") { concat!("cmd-", $keys) } else { concat!("ctrl-", $keys) }
    };
}

pub fn bind_keys(cx: &mut App) {
    cx.bind_keys([
        KeyBinding::new(m!("shift-o"), OpenSolution, None),
        KeyBinding::new(m!("o"), OpenFile, None),
        KeyBinding::new(m!("s"), Save, None),
        KeyBinding::new(m!("shift-s"), SaveAll, None),
        KeyBinding::new("ctrl-f4", CloseTab, None),
        KeyBinding::new("ctrl-tab", NextTab, None),
        KeyBinding::new("ctrl-shift-tab", PreviousTab, None),
        KeyBinding::new("f5", Start, None),
        KeyBinding::new("ctrl-f5", StartWithoutDebugging, None),
        KeyBinding::new("shift-f5", Stop, None),
        KeyBinding::new("ctrl-shift-f5", Restart, None),
        KeyBinding::new(m!("shift-b"), BuildSolution, None),
        KeyBinding::new("ctrl-`", ToggleTerminal, None),
        KeyBinding::new("ctrl-shift-`", NewTerminal, None),
        KeyBinding::new("ctrl-[", RevealInExplorer, None),
    ]);
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum RunState {
    Idle,
    Building,
    Running,
}

impl RunState {
    pub fn as_str(self) -> &'static str {
        match self {
            RunState::Idle => "idle",
            RunState::Building => "building",
            RunState::Running => "running",
        }
    }
}

/// What F5 starts: a `.slnLaunch` profile or a single project.
#[derive(Clone, PartialEq)]
enum Startup {
    Profile(String),
    Project(usize),
}

struct Doc {
    path: PathBuf,
    title: SharedString,
    editor: Entity<EditorState>,
    format: TextFormat,
    dirty: bool,
    /// Set while we change the text programmatically (reload), so it does not count as an edit.
    loading: Rc<std::cell::Cell<bool>>,
    _subscription: Subscription,
}

struct TermTab {
    view: Entity<TerminalView>,
    _subscription: Subscription,
}

enum FsChange {
    /// Files whose contents may have changed.
    Modified(Vec<PathBuf>),
    /// Files or folders were created, removed or renamed.
    Structure,
}

pub struct Workspace {
    focus: FocusHandle,
    solution: Option<Rc<Solution>>,
    tree: Entity<TreeState>,
    tree_root: Option<Node>,
    tree_items: Vec<TreeItem>,
    docs: Vec<Doc>,
    active: Option<usize>,
    terminals: Vec<TermTab>,
    active_terminal: usize,
    show_terminal: bool,
    configuration: String,
    startup: Option<Startup>,
    run_state: RunState,
    pending_run: Option<Vec<RunTarget>>,
    build_errors: usize,
    build_warnings: usize,
    status: SharedString,
    state: SharedState,
    shell: WeakEntity<Shell>,
    projects_panel: Entity<ProjectsPanel>,
    fs_events: Sender<FsChange>,
    watcher: Option<notify::RecommendedWatcher>,
    _subscriptions: Vec<Subscription>,
}

impl Workspace {
    /// A project's workspace. `solution` is `None` only for the start page shown when no project is open.
    pub fn new(
        solution: Option<Rc<Solution>>,
        shell: WeakEntity<Shell>,
        projects_panel: Entity<ProjectsPanel>,
        state: SharedState,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let tree = cx.new(|cx| TreeState::new(cx));

        // File system changes (debounced), so edits made by other tools show up.
        let (fs_events, fs_rx) = unbounded::<FsChange>();
        cx.spawn_in(window, async move |this, cx| {
            while let Ok(first) = fs_rx.recv().await {
                cx.background_executor().timer(Duration::from_millis(250)).await;
                let mut changes = vec![first];
                while let Ok(more) = fs_rx.try_recv() {
                    changes.push(more);
                }
                if this.update_in(cx, |this, window, cx| this.on_fs_changes(changes, window, cx)).is_err() {
                    break;
                }
            }
        })
        .detach();

        let quit = cx.on_app_quit(|this, cx| {
            this.kill_all_terminals(cx);
            this.persist();
            async {}
        });

        let mut this = Self {
            focus: cx.focus_handle(),
            solution: None,
            tree,
            tree_root: None,
            tree_items: Vec::new(),
            docs: Vec::new(),
            active: None,
            terminals: Vec::new(),
            active_terminal: 0,
            show_terminal: true,
            configuration: "Debug".into(),
            startup: None,
            run_state: RunState::Idle,
            pending_run: None,
            build_errors: 0,
            build_warnings: 0,
            status: "Ready".into(),
            state,
            shell,
            projects_panel,
            fs_events,
            watcher: None,
            _subscriptions: vec![quit],
        };
        if let Some(solution) = solution {
            this.load_solution(solution, window, cx);
        }
        this.new_shell(cx);
        this
    }

    pub fn run_state(&self) -> RunState {
        self.run_state
    }

    pub fn dirty_count(&self) -> usize {
        self.docs.iter().filter(|d| d.dirty).count()
    }

    pub fn discard_changes(&mut self) {
        self.docs.iter_mut().for_each(|d| d.dirty = false);
    }

    /// Remember the session and end every process this project started.
    pub fn shutdown(&mut self, cx: &mut Context<Self>) {
        self.persist();
        self.kill_all_terminals(cx);
        self.watcher = None;
    }

    /// Focus the active document, or the workspace itself so its key bindings work.
    pub fn focus_default(&self, window: &mut Window, cx: &mut Context<Self>) {
        match self.active.and_then(|i| self.docs.get(i)) {
            Some(doc) => doc.editor.update(cx, |e, cx| e.focus(window, cx)),
            None => self.focus.focus(window, cx),
        }
    }

    /// Opening and closing projects is the shell's job; defer so this workspace isn't borrowed meanwhile.
    fn open_project(&self, path: PathBuf, window: &mut Window, cx: &mut Context<Self>) {
        let shell = self.shell.clone();
        window.defer(cx, move |window, cx| {
            let _ = shell.update(cx, |shell, cx| shell.open_project(path, window, cx));
        });
    }

    fn close_project(&self, window: &mut Window, cx: &mut Context<Self>) {
        let (shell, this) = (self.shell.clone(), cx.entity());
        window.defer(cx, move |window, cx| {
            let _ = shell.update(cx, |shell, cx| shell.close_project(&this, window, cx));
        });
    }

    // ------------------------------------------------------------ MCP

    pub fn set_status(&mut self, status: impl Into<SharedString>, cx: &mut Context<Self>) {
        self.status = status.into();
        cx.notify();
    }

    pub fn status_json(&self, cx: &App) -> serde_json::Value {
        let Some(solution) = &self.solution else { return json!({ "solution": null }) };
        let terminals: Vec<_> = self
            .terminals
            .iter()
            .enumerate()
            .map(|(ix, t)| {
                let v = t.view.read(cx);
                let kind = match &v.kind {
                    TerminalKind::Shell => "shell",
                    TerminalKind::Build => "build",
                    TerminalKind::Run(_) => "app",
                };
                json!({
                    "index": ix,
                    "title": v.title.to_string(),
                    "kind": kind,
                    "selected": ix == self.active_terminal,
                    "running": v.is_running(),
                    "exit_code": v.exit_code().flatten(),
                })
            })
            .collect();
        let profiles: Vec<_> = solution.launch_profiles.iter().map(|l| l.name.clone()).collect();
        let projects: Vec<_> = solution.startable_projects().map(|(_, p)| p.name.clone()).collect();
        json!({
            "solution": solution.path,
            "state": self.run_state.as_str(),
            "status": self.status.to_string(),
            "configuration": self.configuration,
            "configurations": solution.configurations,
            "startup": self.startup_label(),
            "startup_projects": self.startup_projects().iter().map(|&ix| solution.projects[ix].name.clone()).collect::<Vec<_>>(),
            "startup_options": { "launch_profiles": profiles, "projects": projects },
            "last_build": { "errors": self.build_errors, "warnings": self.build_warnings },
            "open_files": self.docs.iter().map(|d| json!({ "path": d.path, "unsaved": d.dirty })).collect::<Vec<_>>(),
            "active_file": self.active.and_then(|i| self.docs.get(i)).map(|d| d.path.clone()),
            "terminals": terminals,
        })
    }

    /// Errors and warnings in the output of the last build.
    fn diagnostics(&self, cx: &App) -> Vec<runner::Diagnostic> {
        let Some(build) = self.terminals.iter().map(|t| t.view.read(cx)).find(|v| v.kind == TerminalKind::Build) else {
            return Vec::new();
        };
        let mut seen = HashSet::new();
        let mut found: Vec<runner::Diagnostic> =
            build.text_lines().into_iter().filter(|l| seen.insert(l.clone())).filter_map(|l| runner::parse_diagnostic(&l)).collect();
        found.sort_by_key(|d| !d.is_error);
        found
    }

    /// The outcome of the last build, for MCP clients.
    pub fn build_report(&self, cx: &App) -> serde_json::Value {
        let build = self.terminals.iter().map(|t| t.view.read(cx)).find(|v| v.kind == TerminalKind::Build);
        let exit = build.and_then(|v| v.exit_code());
        let diagnostics = self.diagnostics(cx);
        let errors = diagnostics.iter().filter(|d| d.is_error).count();
        let list: Vec<_> = diagnostics
            .iter()
            .take(200)
            .map(|d| {
                json!({
                    "severity": if d.is_error { "error" } else { "warning" },
                    "file": d.file,
                    "line": d.line,
                    "column": d.column,
                    "code": d.code,
                    "message": d.message,
                })
            })
            .collect();
        let running: Vec<_> = self
            .terminals
            .iter()
            .map(|t| t.view.read(cx))
            .filter(|v| matches!(v.kind, TerminalKind::Run(_)) && v.is_running())
            .map(|v| v.title.to_string())
            .collect();
        json!({
            "state": self.run_state.as_str(),
            "status": self.status.to_string(),
            "build": match (build, exit) {
                (None, _) => "none",
                (Some(_), None) => "in progress",
                (Some(_), Some(Some(0))) => "succeeded",
                (Some(_), Some(Some(_))) => "failed",
                (Some(_), Some(None)) => "stopped",
            },
            "errors": errors,
            "warnings": diagnostics.len() - errors,
            "diagnostics": list,
            "running_apps": running,
        })
    }

    pub fn terminal_output(&self, which: Option<&serde_json::Value>, tail: usize, cx: &App) -> anyhow::Result<serde_json::Value> {
        let ix = match which {
            None | Some(serde_json::Value::Null) => self.active_terminal,
            Some(serde_json::Value::Number(n)) => n.as_u64().unwrap_or(u64::MAX) as usize,
            Some(serde_json::Value::String(title)) => self
                .terminals
                .iter()
                .position(|t| t.view.read(cx).title.eq_ignore_ascii_case(title))
                .ok_or_else(|| anyhow::anyhow!("No terminal tab named '{title}'"))?,
            Some(other) => anyhow::bail!("Invalid terminal: {other}"),
        };
        let view = self.terminals.get(ix).ok_or_else(|| anyhow::anyhow!("No terminal tab {ix}"))?.view.read(cx);
        let mut lines = view.text_lines();
        while lines.last().is_some_and(|l| l.trim().is_empty()) {
            lines.pop();
        }
        let total = lines.len();
        if tail > 0 && total > tail {
            lines.drain(..total - tail);
        }
        Ok(json!({
            "title": view.title.to_string(),
            "running": view.is_running(),
            "exit_code": view.exit_code().flatten(),
            "total_lines": total,
            "text": lines.join("\n"),
        }))
    }

    pub fn mcp_build(&mut self, all: bool, rebuild: bool, cx: &mut Context<Self>) -> anyhow::Result<()> {
        self.ensure_idle()?;
        self.build(all, if rebuild { "build --no-incremental" } else { "build" }, cx);
        self.ensure_started()
    }

    pub fn mcp_start(&mut self, cx: &mut Context<Self>) -> anyhow::Result<()> {
        self.ensure_idle()?;
        self.start(cx);
        self.ensure_started()
    }

    fn ensure_idle(&self) -> anyhow::Result<()> {
        anyhow::ensure!(self.solution.is_some(), "No solution is open");
        anyhow::ensure!(self.run_state == RunState::Idle, "The project is already {}; stop it first", self.run_state.as_str());
        Ok(())
    }

    fn ensure_started(&self) -> anyhow::Result<()> {
        anyhow::ensure!(self.run_state == RunState::Building, "{}", self.status);
        Ok(())
    }

    pub fn set_startup_named(&mut self, name: &str, cx: &mut Context<Self>) -> anyhow::Result<()> {
        let solution = self.solution.clone().ok_or_else(|| anyhow::anyhow!("No solution is open"))?;
        let startup = if let Some(profile) = solution.launch_profiles.iter().find(|l| l.name.eq_ignore_ascii_case(name)) {
            Startup::Profile(profile.name.clone())
        } else if let Some((ix, _)) = solution.startable_projects().find(|(_, p)| p.name.eq_ignore_ascii_case(name)) {
            Startup::Project(ix)
        } else {
            anyhow::bail!("'{name}' is neither a launch profile nor a startable project (see get_status startup_options)");
        };
        self.set_startup(startup, cx);
        Ok(())
    }

    pub fn set_configuration_named(&mut self, name: &str, cx: &mut Context<Self>) -> anyhow::Result<()> {
        let solution = self.solution.clone().ok_or_else(|| anyhow::anyhow!("No solution is open"))?;
        let config = solution
            .configurations
            .iter()
            .find(|c| c.eq_ignore_ascii_case(name))
            .ok_or_else(|| anyhow::anyhow!("Unknown configuration '{name}' (have: {})", solution.configurations.join(", ")))?;
        self.configuration = config.clone();
        self.persist();
        cx.notify();
        Ok(())
    }

    // ------------------------------------------------------------ solution

    fn load_solution(&mut self, solution: Rc<Solution>, window: &mut Window, cx: &mut Context<Self>) {
        self.state.borrow_mut().add_recent(solution.path.clone());
        let saved = self.state.borrow().solution(&solution.path).cloned().unwrap_or_default();
        self.configuration = saved
            .configuration
            .filter(|c| solution.configurations.contains(c))
            .or_else(|| solution.configurations.first().cloned())
            .unwrap_or_else(|| "Debug".into());
        self.startup = saved
            .startup
            .and_then(|s| match s.strip_prefix("project:") {
                Some(p) => solution.project_by_path(Path::new(p)).map(Startup::Project),
                None => solution.launch_profiles.iter().any(|l| l.name == s).then_some(Startup::Profile(s)),
            })
            .or_else(|| solution.launch_profiles.first().map(|l| Startup::Profile(l.name.clone())))
            .or_else(|| solution.startable_projects().next().map(|(i, _)| Startup::Project(i)));

        self.solution = Some(solution.clone());
        self.status = "Ready".into();
        self.watch(&solution);
        self.rescan_tree(true, cx);

        for file in saved.open_files.iter().filter(|f| f.exists()) {
            self.open_file(file, false, window, cx);
        }
        if let Some(active) = saved.active_file {
            if let Some(ix) = self.docs.iter().position(|d| d.path == active) {
                self.active = Some(ix);
            }
        }
        self.state.borrow().save();
        cx.notify();
    }

    /// Rescan the solution's files in the background and refresh the tree,
    /// keeping expanded folders expanded.
    fn rescan_tree(&mut self, first: bool, cx: &mut Context<Self>) {
        let Some(solution) = self.solution.clone() else { return };
        let snapshot = (*solution).clone();
        let task = cx.background_spawn(async move { explorer::scan(&snapshot) });
        cx.spawn(async move |this, cx| {
            let root = task.await;
            let _ = this.update(cx, |this, cx| {
                let mut expanded = HashSet::new();
                if first {
                    explorer::default_expanded(&root, &mut expanded);
                } else {
                    explorer::expanded_ids(&this.tree_items, &mut expanded);
                }
                let items = vec![explorer::to_tree_items(&root, &expanded)];
                this.tree_items = items.clone();
                this.tree_root = Some(root);
                this.tree.update(cx, |t, cx| t.set_items(items, cx));
                cx.notify();
            });
        })
        .detach();
    }

    fn watch(&mut self, solution: &Solution) {
        use notify::{EventKind, RecursiveMode, Watcher as _};
        let tx = self.fs_events.clone();
        let watcher = notify::recommended_watcher(move |res: notify::Result<notify::Event>| {
            let Ok(event) = res else { return };
            let paths: Vec<PathBuf> = event.paths.into_iter().filter(|p| !is_ignored(p)).collect();
            if paths.is_empty() {
                return;
            }
            let change = match event.kind {
                EventKind::Create(_) | EventKind::Remove(_) | EventKind::Modify(notify::event::ModifyKind::Name(_)) => FsChange::Structure,
                EventKind::Modify(_) => FsChange::Modified(paths),
                _ => return,
            };
            let _ = tx.send_blocking(change);
        });
        let Ok(mut watcher) = watcher else { return };
        let mut roots: Vec<PathBuf> = vec![solution.dir.clone()];
        for p in &solution.projects {
            if !roots.iter().any(|r| p.dir.starts_with(r)) {
                roots.push(p.dir.clone());
            }
        }
        for root in roots {
            let _ = watcher.watch(&root, RecursiveMode::Recursive);
        }
        self.watcher = Some(watcher);
    }

    fn on_fs_changes(&mut self, changes: Vec<FsChange>, window: &mut Window, cx: &mut Context<Self>) {
        let mut structure = false;
        let mut modified: HashSet<PathBuf> = HashSet::new();
        for change in changes {
            match change {
                FsChange::Structure => structure = true,
                FsChange::Modified(paths) => modified.extend(paths),
            }
        }
        if structure {
            self.rescan_tree(false, cx);
        }
        for ix in 0..self.docs.len() {
            let doc = &self.docs[ix];
            if doc.dirty || !(structure || modified.iter().any(|p| crate::solution::same_path(p, &doc.path))) {
                continue;
            }
            let Ok((text, format)) = document::load(&doc.path) else { continue };
            let editor = doc.editor.clone();
            if editor.read(cx).value().as_ref() == text {
                continue;
            }
            self.docs[ix].format = format;
            let loading = self.docs[ix].loading.clone();
            editor.update(cx, |state, cx| {
                // Keep the caret where it was, clamped to the new text.
                let cursor = state.cursor().min(text.len());
                loading.set(true);
                state.set_value(text.clone(), window, cx);
                loading.set(false);
                let cursor = (0..=cursor).rev().find(|c| text.is_char_boundary(*c)).unwrap_or(0);
                state.set_selected_range(cursor..cursor, cx);
            });
        }
        cx.notify();
    }

    fn persist(&mut self) {
        let Some(solution) = &self.solution else { return };
        let startup = match &self.startup {
            Some(Startup::Profile(name)) => Some(name.clone()),
            Some(Startup::Project(ix)) => Some(format!("project:{}", solution.projects[*ix].path.display())),
            None => None,
        };
        let open_files = self.docs.iter().map(|d| d.path.clone()).collect();
        let active_file = self.active.and_then(|i| self.docs.get(i)).map(|d| d.path.clone());
        let mut state = self.state.borrow_mut();
        let entry = state.solution_mut(&solution.path);
        entry.configuration = Some(self.configuration.clone());
        entry.startup = startup;
        entry.open_files = open_files;
        entry.active_file = active_file;
        state.save();
    }

    // ------------------------------------------------------------ documents

    fn open_file(&mut self, path: &Path, focus: bool, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(ix) = self.docs.iter().position(|d| crate::solution::same_path(&d.path, path)) {
            self.activate(ix, focus, window, cx);
            return;
        }
        let (text, format) = match document::load(path) {
            Ok(r) => r,
            Err(e) => {
                self.status = format!("Cannot open {}: {e}", path.display()).into();
                cx.notify();
                return;
            }
        };
        let language = document::language_for(path);
        let editor = cx.new(|cx| {
            EditorState::new(window, cx)
                .language(language)
                .line_number(true)
                .tab_size(TabSize { tab_size: 4, hard_tabs: false })
                .default_value(text)
        });
        let loading = Rc::new(std::cell::Cell::new(false));
        let doc_path = path.to_path_buf();
        let subscription = cx.subscribe(&editor, {
            let loading = loading.clone();
            move |this, _, event: &InputEvent, cx| {
                if matches!(event, InputEvent::Change) && !loading.get() {
                    if let Some(doc) = this.docs.iter_mut().find(|d| d.path == doc_path) {
                        if !doc.dirty {
                            doc.dirty = true;
                            cx.notify();
                        }
                    }
                }
            }
        });
        self.docs.push(Doc {
            path: path.to_path_buf(),
            title: path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default().into(),
            editor,
            format,
            dirty: false,
            loading,
            _subscription: subscription,
        });
        self.activate(self.docs.len() - 1, focus, window, cx);
        self.persist();
    }

    pub fn open_at(&mut self, path: &Path, line: usize, column: usize, window: &mut Window, cx: &mut Context<Self>) {
        self.open_file(path, true, window, cx);
        if let Some(doc) = self.active.and_then(|i| self.docs.get(i)) {
            doc.editor.update(cx, |state, cx| {
                let pos = gpui_kit::component::input::Position::new(line.saturating_sub(1) as u32, column.saturating_sub(1) as u32);
                state.set_cursor_position(pos, window, cx);
            });
        }
    }

    fn activate(&mut self, ix: usize, focus: bool, window: &mut Window, cx: &mut Context<Self>) {
        self.active = Some(ix);
        if focus {
            let editor = self.docs[ix].editor.clone();
            editor.update(cx, |e, cx| e.focus(window, cx));
        }
        cx.notify();
    }

    fn save_doc(&mut self, ix: usize, cx: &mut Context<Self>) -> bool {
        let Some(doc) = self.docs.get_mut(ix) else { return false };
        let text = doc.editor.read(cx).value().to_string();
        match document::save(&doc.path, &text, doc.format) {
            Ok(()) => {
                doc.dirty = false;
                self.status = format!("Saved {}", doc.title).into();
                cx.notify();
                true
            }
            Err(e) => {
                self.status = format!("Save failed: {e}").into();
                cx.notify();
                false
            }
        }
    }

    pub fn save_all(&mut self, cx: &mut Context<Self>) {
        for ix in 0..self.docs.len() {
            if self.docs[ix].dirty {
                self.save_doc(ix, cx);
            }
        }
    }

    fn close_doc(&mut self, ix: usize, window: &mut Window, cx: &mut Context<Self>) {
        if ix >= self.docs.len() {
            return;
        }
        if self.docs[ix].dirty {
            let answer = window.prompt(
                PromptLevel::Warning,
                &format!("Save changes to {}?", self.docs[ix].title),
                None,
                &["Save", "Don't Save", "Cancel"],
                cx,
            );
            cx.spawn_in(window, async move |this, cx| {
                let choice = answer.await.unwrap_or(2);
                let _ = this.update_in(cx, |this, window, cx| match choice {
                    0 => {
                        if this.save_doc(ix, cx) {
                            this.remove_doc(ix, window, cx);
                        }
                    }
                    1 => this.remove_doc(ix, window, cx),
                    _ => {}
                });
            })
            .detach();
            return;
        }
        self.remove_doc(ix, window, cx);
    }

    fn remove_doc(&mut self, ix: usize, window: &mut Window, cx: &mut Context<Self>) {
        if ix >= self.docs.len() {
            return;
        }
        self.docs.remove(ix);
        self.active = match self.active {
            _ if self.docs.is_empty() => None,
            Some(a) if a > ix => Some(a - 1),
            Some(a) if a == ix => Some(ix.min(self.docs.len() - 1)),
            other => other,
        };
        if let Some(a) = self.active {
            self.activate(a, true, window, cx);
        }
        self.persist();
        cx.notify();
    }


    // ------------------------------------------------------------ run / build

    fn startup_projects(&self) -> Vec<usize> {
        let Some(solution) = &self.solution else { return Vec::new() };
        match &self.startup {
            Some(Startup::Project(ix)) => vec![*ix],
            Some(Startup::Profile(name)) => solution
                .launch_profiles
                .iter()
                .find(|l| &l.name == name)
                .map(|l| l.projects.iter().filter_map(|p| solution.project_by_path(p)).collect())
                .unwrap_or_default(),
            None => Vec::new(),
        }
    }

    fn startup_label(&self) -> String {
        let Some(solution) = &self.solution else { return "Startup".into() };
        match &self.startup {
            Some(Startup::Profile(name)) => name.clone(),
            Some(Startup::Project(ix)) => solution.projects[*ix].name.clone(),
            None => "<No startup project>".into(),
        }
    }

    fn run_profile_for(&self, ix: usize) -> Option<String> {
        let solution = self.solution.as_ref()?;
        let project = &solution.projects[ix];
        let chosen = self.state.borrow().solution(&solution.path).and_then(|s| s.run_profiles.get(&project.path.to_string_lossy().to_lowercase()).cloned());
        chosen
            .or_else(|| project.active_profile.clone())
            .filter(|p| project.profiles.iter().any(|r| &r.name == p))
            .or_else(|| project.profiles.first().map(|p| p.name.clone()))
    }

    fn start(&mut self, cx: &mut Context<Self>) {
        if self.run_state != RunState::Idle {
            return;
        }
        let Some(solution) = self.solution.clone() else { return };
        let projects = self.startup_projects();
        if projects.is_empty() {
            self.status = "Select a startup project first.".into();
            cx.notify();
            return;
        }
        self.save_all(cx);
        let targets: Vec<RunTarget> = projects.iter().map(|&ix| RunTarget::new(&solution.projects[ix], self.run_profile_for(ix))).collect();
        self.pending_run = Some(targets);
        let paths: Vec<PathBuf> = projects.iter().map(|&ix| solution.projects[ix].path.clone()).collect();
        self.begin_build(&solution, &paths, "build", cx);
    }

    fn build(&mut self, all: bool, verb: &str, cx: &mut Context<Self>) {
        if self.run_state != RunState::Idle {
            return;
        }
        let Some(solution) = self.solution.clone() else { return };
        self.save_all(cx);
        self.pending_run = None;
        let paths: Vec<PathBuf> = if all {
            Vec::new()
        } else {
            self.startup_projects().iter().map(|&ix| solution.projects[ix].path.clone()).collect()
        };
        self.begin_build(&solution, &paths, verb, cx);
    }

    fn begin_build(&mut self, solution: &Solution, paths: &[PathBuf], verb: &str, cx: &mut Context<Self>) {
        let rebuild = verb.contains("no-incremental");
        let command = match runner::build_command(solution, paths, &self.configuration, rebuild) {
            Ok(c) => c,
            Err(e) => {
                self.status = format!("Could not prepare build: {e:#}").into();
                cx.notify();
                return;
            }
        };
        self.remove_managed_terminals(cx);
        self.run_state = RunState::Building;
        self.build_errors = 0;
        self.build_warnings = 0;
        self.status = "Build started...".into();
        self.show_terminal = true;
        let title = if rebuild { "Rebuild" } else { "Build" };
        if self.add_terminal(TerminalKind::Build, title, Some(command), solution.dir.clone(), cx).is_none() {
            self.run_state = RunState::Idle;
        }
        cx.notify();
    }

    pub fn stop(&mut self, cx: &mut Context<Self>) {
        self.pending_run = None;
        for tab in &self.terminals {
            if tab.view.read(cx).kind != TerminalKind::Shell {
                tab.view.update(cx, |v, _| v.kill());
            }
        }
        self.run_state = RunState::Idle;
        self.status = "Stopped".into();
        cx.notify();
    }

    // ------------------------------------------------------------ terminals

    /// Open a terminal tab running `command` (the default shell when `None`).
    fn add_terminal(
        &mut self,
        kind: TerminalKind,
        title: &str,
        command: Option<(String, Vec<String>)>,
        cwd: PathBuf,
        cx: &mut Context<Self>,
    ) -> Option<Entity<TerminalView>> {
        let parts = match TerminalView::spawn(kind, title, command, cwd) {
            Ok(p) => p,
            Err(e) => {
                self.status = format!("Could not start terminal: {e:#}").into();
                cx.notify();
                return None;
            }
        };
        let view = cx.new(|cx| TerminalView::from_parts(parts, cx));
        let weak = cx.weak_entity();
        view.update(cx, |v, _| {
            v.on_double_click(move |line, window, cx| {
                if let Some(d) = runner::parse_diagnostic(&line) {
                    let _ = weak.update(cx, |this, cx| this.open_at(&d.file, d.line, d.column, window, cx));
                }
            })
        });
        let subscription = cx.subscribe(&view, |this, view, event: &TerminalEvent, cx| this.on_terminal_event(view, event, cx));
        self.terminals.push(TermTab { view: view.clone(), _subscription: subscription });
        self.active_terminal = self.terminals.len() - 1;
        self.show_terminal = true;
        cx.notify();
        Some(view)
    }

    fn new_shell(&mut self, cx: &mut Context<Self>) -> Option<Entity<TerminalView>> {
        let cwd = self
            .solution
            .as_ref()
            .map(|s| s.dir.clone())
            .or_else(dirs::home_dir)
            .unwrap_or_else(|| PathBuf::from("."));
        let base = if cfg!(windows) { "PowerShell" } else { "Terminal" };
        let count = self.terminals.iter().filter(|t| t.view.read(cx).kind == TerminalKind::Shell).count();
        let title = if count == 0 { base.to_string() } else { format!("{base} {}", count + 1) };
        self.add_terminal(TerminalKind::Shell, &title, None, cwd, cx)
    }

    fn close_terminal(&mut self, ix: usize, cx: &mut Context<Self>) {
        if ix >= self.terminals.len() {
            return;
        }
        let tab = self.terminals.remove(ix);
        tab.view.update(cx, |v, _| v.kill());
        if self.active_terminal >= self.terminals.len() {
            self.active_terminal = self.terminals.len().saturating_sub(1);
        } else if self.active_terminal > ix {
            self.active_terminal -= 1;
        }
        cx.notify();
    }

    /// Close the build and run tabs of the previous F5.
    fn remove_managed_terminals(&mut self, cx: &mut Context<Self>) {
        for ix in (0..self.terminals.len()).rev() {
            if self.terminals[ix].view.read(cx).kind != TerminalKind::Shell {
                self.close_terminal(ix, cx);
            }
        }
    }

    fn kill_all_terminals(&mut self, cx: &mut Context<Self>) {
        for tab in &self.terminals {
            tab.view.update(cx, |v, _| v.kill());
        }
    }

    fn on_terminal_event(&mut self, view: Entity<TerminalView>, event: &TerminalEvent, cx: &mut Context<Self>) {
        let TerminalEvent::Exited(code) = event;
        let kind = view.read(cx).kind.clone();
        match kind {
            TerminalKind::Build => {
                let mut seen = HashSet::new();
                for line in view.read(cx).text_lines() {
                    if let Some(d) = runner::parse_diagnostic(&line) {
                        if seen.insert(line) {
                            if d.is_error { self.build_errors += 1 } else { self.build_warnings += 1 }
                        }
                    }
                }
                if self.run_state != RunState::Building {
                    return;
                }
                let success = *code == Some(0);
                match (success, self.pending_run.take()) {
                    (true, Some(targets)) => {
                        self.run_state = RunState::Running;
                        self.status = "Running".into();
                        for target in &targets {
                            let command = runner::run_command(target, &self.configuration);
                            if self.add_terminal(TerminalKind::Run(target.name.clone()), &target.name, Some(command), target.dir.clone(), cx).is_some() {
                                self.open_browser_when_ready(&target.name, cx);
                            }
                        }
                        // Show the first app, like Visual Studio brings up its console.
                        if let Some(ix) = self.terminals.iter().position(|t| matches!(t.view.read(cx).kind, TerminalKind::Run(_))) {
                            self.active_terminal = ix;
                        }
                    }
                    (true, None) => {
                        self.run_state = RunState::Idle;
                        self.status = "Build succeeded".into();
                    }
                    (false, _) => {
                        self.run_state = RunState::Idle;
                        self.status = format!("Build failed: {} error(s), {} warning(s)", self.build_errors, self.build_warnings).into();
                    }
                }
            }
            TerminalKind::Run(name) => {
                if code.is_some_and(|c| c != 0) && self.run_state == RunState::Running {
                    self.status = format!("{name} exited with code {}", code.unwrap_or_default()).into();
                }
                let any_running = self.terminals.iter().any(|t| {
                    let v = t.view.read(cx);
                    matches!(v.kind, TerminalKind::Run(_)) && v.is_running()
                });
                if self.run_state == RunState::Running && !any_running {
                    self.run_state = RunState::Idle;
                    if *code == Some(0) {
                        self.status = "Ready".into();
                    }
                }
            }
            TerminalKind::Shell => {
                // Closing the shell (`exit`) closes its tab.
                if let Some(ix) = self.terminals.iter().position(|t| t.view == view) {
                    self.close_terminal(ix, cx);
                }
            }
        }
        cx.notify();
    }

    /// Open the browser once the app accepts connections, if its launch profile asks for it.
    fn open_browser_when_ready(&self, project: &str, cx: &mut Context<Self>) {
        let Some(url) = self.browser_url(project) else { return };
        let Some(address) = host_port(&url) else { return };
        cx.spawn(async move |this, cx| {
            for _ in 0..240 {
                let address = address.clone();
                let ready = cx
                    .background_spawn(async move {
                        use std::net::ToSocketAddrs as _;
                        address
                            .to_socket_addrs()
                            .ok()
                            .into_iter()
                            .flatten()
                            .any(|a| std::net::TcpStream::connect_timeout(&a, Duration::from_millis(300)).is_ok())
                    })
                    .await;
                if ready {
                    let _ = cx.update(|cx| cx.open_url(&url));
                    return;
                }
                cx.background_executor().timer(Duration::from_millis(500)).await;
                let running = this.read_with(cx, |this, _| this.run_state == RunState::Running).unwrap_or(false);
                if !running {
                    return;
                }
            }
        })
        .detach();
    }

    /// The URL to open when a web project starts, if its launch profile asks for a browser.
    fn browser_url(&self, project: &str) -> Option<String> {
        let solution = self.solution.as_ref()?;
        let ix = solution.projects.iter().position(|p| p.name == project)?;
        let profile_name = self.run_profile_for(ix)?;
        let profile = solution.projects[ix].profiles.iter().find(|p| p.name == profile_name)?;
        if !profile.launch_browser {
            return None;
        }
        let base = profile
            .application_url
            .as_deref()
            .and_then(|u| u.split(';').next())?
            .trim_end_matches('/')
            .replace("0.0.0.0", "localhost")
            .replace("[::]", "localhost")
            .replace("//*", "//localhost")
            .replace("//+", "//localhost");
        Some(match profile.launch_url.as_deref().filter(|u| !u.is_empty()) {
            Some(path) if path.starts_with("http") => path.to_string(),
            Some(path) => format!("{base}/{}", path.trim_start_matches('/')),
            None => base,
        })
    }

    // ------------------------------------------------------------ actions

    fn on_open_solution(&mut self, _: &OpenSolution, window: &mut Window, cx: &mut Context<Self>) {
        let rx = cx.prompt_for_paths(PathPromptOptions { files: true, directories: false, multiple: false, prompt: Some("Open Solution".into()) });
        cx.spawn_in(window, async move |this, cx| {
            if let Ok(Ok(Some(paths))) = rx.await {
                if let Some(path) = paths.into_iter().next() {
                    let _ = this.update_in(cx, |this, window, cx| this.open_project(path, window, cx));
                }
            }
        })
        .detach();
    }

    fn on_open_file(&mut self, _: &OpenFile, window: &mut Window, cx: &mut Context<Self>) {
        let rx = cx.prompt_for_paths(PathPromptOptions { files: true, directories: false, multiple: true, prompt: Some("Open File".into()) });
        cx.spawn_in(window, async move |this, cx| {
            if let Ok(Ok(Some(paths))) = rx.await {
                let _ = this.update_in(cx, |this, window, cx| {
                    for path in paths {
                        this.open_file(&path, true, window, cx);
                    }
                });
            }
        })
        .detach();
    }

    fn on_close_solution(&mut self, _: &CloseSolution, window: &mut Window, cx: &mut Context<Self>) {
        if self.solution.is_some() {
            self.close_project(window, cx);
        }
    }

    fn on_save(&mut self, _: &Save, _: &mut Window, cx: &mut Context<Self>) {
        if let Some(ix) = self.active {
            self.save_doc(ix, cx);
        }
    }

    fn on_save_all(&mut self, _: &SaveAll, _: &mut Window, cx: &mut Context<Self>) {
        self.save_all(cx);
    }

    fn on_close_tab(&mut self, _: &CloseTab, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(ix) = self.active {
            self.close_doc(ix, window, cx);
        }
    }

    fn on_next_tab(&mut self, _: &NextTab, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(a) = self.active {
            let n = self.docs.len();
            self.activate((a + 1) % n, true, window, cx);
        }
    }

    fn on_previous_tab(&mut self, _: &PreviousTab, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(a) = self.active {
            let n = self.docs.len();
            self.activate((a + n - 1) % n, true, window, cx);
        }
    }

    fn on_start(&mut self, _: &Start, _: &mut Window, cx: &mut Context<Self>) {
        self.start(cx);
    }

    fn on_start_without_debugging(&mut self, _: &StartWithoutDebugging, _: &mut Window, cx: &mut Context<Self>) {
        self.start(cx);
    }

    fn on_stop(&mut self, _: &Stop, _: &mut Window, cx: &mut Context<Self>) {
        self.stop(cx);
    }

    fn on_restart(&mut self, _: &Restart, _: &mut Window, cx: &mut Context<Self>) {
        self.stop(cx);
        self.start(cx);
    }

    fn on_build_solution(&mut self, _: &BuildSolution, _: &mut Window, cx: &mut Context<Self>) {
        self.build(true, "build", cx);
    }

    fn on_rebuild_solution(&mut self, _: &RebuildSolution, _: &mut Window, cx: &mut Context<Self>) {
        self.build(true, "build --no-incremental", cx);
    }

    fn on_build_startup(&mut self, _: &BuildStartup, _: &mut Window, cx: &mut Context<Self>) {
        self.build(false, "build", cx);
    }

    fn on_toggle_terminal(&mut self, _: &ToggleTerminal, window: &mut Window, cx: &mut Context<Self>) {
        self.show_terminal = !self.show_terminal;
        if self.show_terminal {
            if self.terminals.is_empty() {
                self.new_shell(cx);
            }
            self.focus_terminal(window, cx);
        }
        cx.notify();
    }

    fn on_new_terminal(&mut self, _: &NewTerminal, window: &mut Window, cx: &mut Context<Self>) {
        if self.new_shell(cx).is_some() {
            self.focus_terminal(window, cx);
        }
    }

    fn focus_terminal(&self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(tab) = self.terminals.get(self.active_terminal) {
            let handle = tab.view.read(cx).focus_handle(cx);
            handle.focus(window, cx);
        }
    }

    /// Select the active document in the Solution Explorer (VS: Ctrl+[, S).
    fn on_reveal(&mut self, _: &RevealInExplorer, _: &mut Window, cx: &mut Context<Self>) {
        let (Some(doc), Some(root)) = (self.active.and_then(|i| self.docs.get(i)), &self.tree_root) else { return };
        let target = explorer::file_id(&doc.path);
        let mut trail = Vec::new();
        if !explorer::ancestors_of(root, &target, &mut trail) {
            return;
        }
        let mut expanded = HashSet::new();
        explorer::expanded_ids(&self.tree_items, &mut expanded);
        expanded.extend(trail);
        let items = vec![explorer::to_tree_items(root, &expanded)];
        self.tree_items = items.clone();
        self.tree.update(cx, |t, cx| {
            t.set_items(items, cx);
            if let Some(ix) = t.index_of(&SharedString::from(target)) {
                t.set_selected_index(Some(ix), cx);
                t.scroll_to_item(ix, ScrollStrategy::Center);
            }
        });
    }

    // ------------------------------------------------------------ rendering

    fn render_title_bar(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let title = self.solution.as_ref().map(|s| s.name.clone()).unwrap_or_default();
        let mcp_url = format!("http://127.0.0.1:{}/mcp", self.state.borrow().mcp_port());
        // The left part lines up with the Projects panel below, so the tabs start at its splitter.
        // macOS keeps the bar's padding for the traffic lights.
        let mac_padding = if cfg!(target_os = "macos") { px(80.) } else { px(0.) };
        let left_width = (self.projects_panel.read(cx).width() - mac_padding).max(px(0.));
        let (border, primary) = (cx.theme().border, cx.theme().primary);
        TitleBar::new().when(!cfg!(target_os = "macos"), |bar| bar.pl_0()).child(
            h_flex()
                .flex_1()
                .min_w_0()
                .h_full()
                .items_center()
                .child(
                    h_flex()
                        .w(left_width)
                        .h_full()
                        .flex_none()
                        .px_2()
                        .gap_1()
                        .border_r_1()
                        .border_color(border)
                        .child(div().px_1().font_weight(FontWeight::BOLD).text_color(primary).child("code-code"))
                        .child(
                    div().occlude().child(Button::new("main-menu")
                        .icon(IconName::Menu)
                        .ghost()
                        .small()
                        .tooltip("Menu")
                        .dropdown_menu(move |menu, window, cx| {
                            let mcp_url = mcp_url.clone();
                            menu.submenu("File", window, cx, move |menu, _, _| {
                                let mcp_url = mcp_url.clone();
                                menu.menu("Open Solution...", Box::new(OpenSolution))
                                    .menu("Open File...", Box::new(OpenFile))
                                    .separator()
                                    .menu("Save", Box::new(Save))
                                    .menu("Save All", Box::new(SaveAll))
                                    .separator()
                                    .menu("Close Solution", Box::new(CloseSolution))
                                    .separator()
                                    .item(PopupMenuItem::new("Copy MCP Server URL").on_click(move |_, _, cx| {
                                        cx.write_to_clipboard(ClipboardItem::new_string(mcp_url.clone()));
                                    }))
                            })
                            .submenu("View", window, cx, |menu, _, _| {
                                menu.menu("Terminal", Box::new(ToggleTerminal))
                                    .menu("New Terminal", Box::new(NewTerminal))
                                    .menu("Sync with Active Document", Box::new(RevealInExplorer))
                            })
                            .submenu("Build", window, cx, |menu, _, _| {
                                menu.menu("Build Solution", Box::new(BuildSolution))
                                    .menu("Rebuild Solution", Box::new(RebuildSolution))
                                    .menu("Build Startup Projects", Box::new(BuildStartup))
                            })
                            .submenu("Debug", window, cx, |menu, _, _| {
                                menu.menu("Start", Box::new(Start))
                                    .menu("Start Without Debugging", Box::new(StartWithoutDebugging))
                                    .menu("Stop", Box::new(Stop))
                                    .menu("Restart", Box::new(Restart))
                            })
                        })),
                        ),
                )
                .child(div().flex_1().min_w_0().h_full().overflow_hidden().children(self.render_doc_tabs(cx)))
                .child(self.render_toolbar(cx))
                .child(div().ml_2().mr_2().px_2().rounded_sm().bg(cx.theme().secondary).text_sm().child(title)),
        )
    }

    fn render_toolbar(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme();
        let has_solution = self.solution.is_some();
        let idle = self.run_state == RunState::Idle;

        let weak = cx.weak_entity();
        let configs = self.solution.as_ref().map(|s| s.configurations.clone()).unwrap_or_default();
        let current_config = self.configuration.clone();
        let config_button = Button::new("configuration")
            .label(self.configuration.clone())
            .small()
            .outline()
            .dropdown_caret(true)
            .disabled(!has_solution)
            .dropdown_menu(move |menu, _, _| {
                configs.iter().fold(menu, |menu, config| {
                    let weak = weak.clone();
                    let value = config.clone();
                    menu.item(PopupMenuItem::new(config.clone()).checked(*config == current_config).on_click(move |_, _, cx| {
                        let _ = weak.update(cx, |this, cx| {
                            this.configuration = value.clone();
                            this.persist();
                            cx.notify();
                        });
                    }))
                })
            });

        let weak = cx.weak_entity();
        let solution = self.solution.clone();
        let current = self.startup.clone();
        let startup_button = Button::new("startup")
            .label(self.startup_label())
            .small()
            .outline()
            .dropdown_caret(true)
            .disabled(!has_solution)
            .dropdown_menu(move |menu, _, _| {
                let Some(solution) = &solution else { return menu };
                let mut menu = menu.max_h(px(560.)).scrollable(true);
                for profile in &solution.launch_profiles {
                    let weak = weak.clone();
                    let value = Startup::Profile(profile.name.clone());
                    let checked = current.as_ref() == Some(&value);
                    menu = menu.item(PopupMenuItem::new(profile.name.clone()).checked(checked).on_click(move |_, _, cx| {
                        let _ = weak.update(cx, |this, cx| this.set_startup(value.clone(), cx));
                    }));
                }
                if !solution.launch_profiles.is_empty() {
                    menu = menu.separator();
                }
                let mut projects: Vec<_> = solution.startable_projects().collect();
                projects.sort_by_key(|(_, p)| p.name.to_lowercase());
                for (ix, project) in projects {
                    let weak = weak.clone();
                    let value = Startup::Project(ix);
                    let checked = current.as_ref() == Some(&value);
                    menu = menu.item(PopupMenuItem::new(project.name.clone()).checked(checked).on_click(move |_, _, cx| {
                        let _ = weak.update(cx, |this, cx| this.set_startup(value.clone(), cx));
                    }));
                }
                menu
            });

        // Launch profile (http/https) when a single project is selected.
        let profile_button = match (&self.solution, &self.startup) {
            (Some(solution), Some(Startup::Project(ix))) if solution.projects[*ix].profiles.len() > 1 => {
                let ix = *ix;
                let profiles: Vec<String> = solution.projects[ix].profiles.iter().map(|p| p.name.clone()).collect();
                let current = self.run_profile_for(ix).unwrap_or_default();
                let weak = cx.weak_entity();
                Some(
                    Button::new("run-profile")
                        .label(current.clone())
                        .small()
                        .ghost()
                        .dropdown_caret(true)
                        .tooltip("Launch profile")
                        .dropdown_menu(move |menu, _, _| {
                            profiles.iter().fold(menu, |menu, name| {
                                let weak = weak.clone();
                                let value = name.clone();
                                menu.item(PopupMenuItem::new(name.clone()).checked(*name == current).on_click(move |_, _, cx| {
                                    let _ = weak.update(cx, |this, cx| this.set_run_profile(ix, value.clone(), cx));
                                }))
                            })
                        }),
                )
            }
            _ => None,
        };

        let running = self.run_state != RunState::Idle;
        // Occlude the title bar's drag area: on Windows a press over it otherwise becomes a
        // window move and the buttons never get the click.
        h_flex()
            .occlude()
            .gap_1()
            .items_center()
            .child(config_button)
            .child(startup_button)
            .children(profile_button)
            .child(
                Button::new("start")
                    .icon(Icon::new(IconName::Play).text_color(if has_solution && idle { rgb(0x4ec94e).into() } else { theme.muted_foreground }))
                    .label(if self.run_state == RunState::Building { "Building..." } else { "Start" })
                    .small()
                    .ghost()
                    .disabled(!has_solution || !idle)
                    .tooltip("Start (F5)")
                    .on_click(cx.listener(|this, _, _, cx| this.start(cx))),
            )
            .child(
                Button::new("stop")
                    .icon(Icon::new(IconName::Square).text_color(if running { rgb(0xe51400).into() } else { theme.muted_foreground }))
                    .small()
                    .ghost()
                    .disabled(!running)
                    .tooltip("Stop (Shift+F5)")
                    .on_click(cx.listener(|this, _, _, cx| this.stop(cx))),
            )
            .child(
                Button::new("restart")
                    .icon(IconName::RotateCw)
                    .small()
                    .ghost()
                    .disabled(!running)
                    .tooltip("Restart (Ctrl+Shift+F5)")
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.stop(cx);
                        this.start(cx);
                    })),
            )
    }

    fn set_startup(&mut self, startup: Startup, cx: &mut Context<Self>) {
        self.startup = Some(startup);
        self.persist();
        cx.notify();
    }

    fn set_run_profile(&mut self, ix: usize, profile: String, cx: &mut Context<Self>) {
        let Some(solution) = &self.solution else { return };
        let key = solution.projects[ix].path.to_string_lossy().to_lowercase();
        let path = solution.path.clone();
        let mut state = self.state.borrow_mut();
        state.solution_mut(&path).run_profiles.insert(key, profile);
        state.save();
        cx.notify();
    }

    fn render_editor_area(&self, cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme();
        let Some(doc) = self.active.and_then(|i| self.docs.get(i)) else {
            return self.render_start_page(cx).into_any_element();
        };
        div()
            .size_full()
            .bg(theme.background)
            .child(Editor::new(&doc.editor).bordered(false).h(relative(1.)))
            .into_any_element()
    }

    /// Open documents, shown in the title bar as flat Visual Studio-style tabs.
    fn render_doc_tabs(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let active_ix = self.active?;
        let theme = cx.theme();
        let (fg, muted, hover, active_bg) = (theme.foreground, theme.muted_foreground, theme.list_hover, theme.secondary);
        let tabs = self.docs.iter().enumerate().map(|(ix, doc)| {
            let is_active = ix == active_ix;
            let group: SharedString = format!("doc-tab-{ix}").into();
            let weak = cx.weak_entity();
            let close = div()
                .id(("close-tab", ix))
                .size(px(16.))
                .flex()
                .items_center()
                .justify_center()
                .rounded_sm()
                .hover(|s| s.bg(hover))
                .on_click(cx.listener(move |this, _, window, cx| {
                    cx.stop_propagation();
                    this.close_doc(ix, window, cx);
                }))
                .map(|el| {
                    if doc.dirty {
                        // A dot for unsaved changes, the close cross while hovered.
                        el.child(div().size(px(6.)).rounded_full().bg(if is_active { fg } else { muted }).group_hover(group.clone(), |s| s.invisible()))
                    } else {
                        el.child(
                            div()
                                .when(!is_active, |d| d.invisible().group_hover(group.clone(), |s| s.visible()))
                                .child(Icon::new(IconName::Close).xsmall().text_color(muted)),
                        )
                    }
                });
            let menu_weak = weak.clone();
            h_flex()
                .id(("doc-tab", ix))
                .group(group.clone())
                .occlude()
                .relative()
                .h_full()
                .pl_2p5()
                .pr_1()
                .gap_1p5()
                .flex_none()
                .cursor_pointer()
                .text_sm()
                .text_color(if is_active { fg } else { muted })
                .when(is_active, |el| el.bg(active_bg))
                .when(!is_active, |el| el.hover(|s| s.bg(hover).text_color(fg)))
                .child(Icon::new(IconName::File).xsmall().text_color(icon_color(NodeKind::File, &doc.title)))
                .child(div().max_w(px(220.)).truncate().child(doc.title.clone()))
                .when_some(disambiguation(&self.docs, ix), |el, hint| {
                    el.child(div().text_xs().text_color(muted).max_w(px(160.)).truncate().child(hint))
                })
                .child(close)
                .on_click(cx.listener(move |this, _, window, cx| this.activate(ix, true, window, cx)))
                .on_mouse_down(
                    MouseButton::Middle,
                    cx.listener(move |this, _, window, cx| this.close_doc(ix, window, cx)),
                )
                .context_menu(move |menu, _, _| {
                    let (w1, w2, w3, w4) = (menu_weak.clone(), menu_weak.clone(), menu_weak.clone(), menu_weak.clone());
                    menu.item(PopupMenuItem::new("Close").on_click(move |_, window, cx| {
                        let _ = w1.update(cx, |this, cx| this.close_doc(ix, window, cx));
                    }))
                    .item(PopupMenuItem::new("Close All But This").on_click(move |_, window, cx| {
                        let _ = w2.update(cx, |this, cx| this.close_others(ix, window, cx));
                    }))
                    .separator()
                    .item(PopupMenuItem::new("Copy Full Path").on_click(move |_, _, cx| {
                        if let Some(path) = w3.read_with(cx, |this, _| this.docs.get(ix).map(|d| d.path.clone())).ok().flatten() {
                            cx.write_to_clipboard(ClipboardItem::new_string(path.display().to_string()));
                        }
                    }))
                    .item(PopupMenuItem::new("Open Containing Folder").on_click(move |_, _, cx| {
                        if let Some(path) = w4.read_with(cx, |this, _| this.docs.get(ix).map(|d| d.path.clone())).ok().flatten() {
                            cx.reveal_path(&path);
                        }
                    }))
                })
        });
        Some(
            h_flex()
                .id("doc-tabs")
                .h_full()
                .items_center()
                .overflow_x_scroll()
                .children(tabs)
                .into_any_element(),
        )
    }

    fn render_terminal_panel(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme();
        let (fg, muted, hover, active_bg, background, border) =
            (theme.foreground, theme.muted_foreground, theme.list_hover, theme.secondary, theme.background, theme.border);
        // Flat tabs, styled like the document tabs in the title bar.
        let tabs: Vec<_> = self
            .terminals
            .iter()
            .enumerate()
            .map(|(ix, tab)| {
                let view = tab.view.read(cx);
                let is_active = ix == self.active_terminal;
                let group: SharedString = format!("terminal-tab-{ix}").into();
                let icon = match &view.kind {
                    TerminalKind::Shell => IconName::SquareTerminal,
                    TerminalKind::Build => IconName::Settings,
                    TerminalKind::Run(_) => IconName::Play,
                };
                let color: Hsla = match view.exit_code() {
                    None if view.kind != TerminalKind::Shell => rgb(0x4ec94e).into(),
                    Some(Some(code)) if code != 0 => rgb(0xe51400).into(),
                    _ => muted,
                };
                let close = div()
                    .id(("close-terminal", ix))
                    .size(px(16.))
                    .flex()
                    .items_center()
                    .justify_center()
                    .rounded_sm()
                    .hover(|s| s.bg(hover))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        cx.stop_propagation();
                        this.close_terminal(ix, cx);
                    }))
                    .child(
                        div()
                            .when(!is_active, |d| d.invisible().group_hover(group.clone(), |s| s.visible()))
                            .child(Icon::new(IconName::Close).xsmall().text_color(muted)),
                    );
                h_flex()
                    .id(("terminal-tab", ix))
                    .group(group.clone())
                    .h_full()
                    .pl_2p5()
                    .pr_1()
                    .gap_1p5()
                    .flex_none()
                    .cursor_pointer()
                    .text_sm()
                    .text_color(if is_active { fg } else { muted })
                    .when(is_active, |el| el.bg(active_bg))
                    .when(!is_active, |el| el.hover(|s| s.bg(hover).text_color(fg)))
                    .child(Icon::new(icon).xsmall().text_color(color))
                    .child(div().max_w(px(220.)).truncate().child(view.title.clone()))
                    .child(close)
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.active_terminal = ix;
                        this.focus_terminal(window, cx);
                        cx.notify();
                    }))
                    .on_mouse_down(MouseButton::Middle, cx.listener(move |this, _, _, cx| this.close_terminal(ix, cx)))
            })
            .collect();
        let active = self.terminals.get(self.active_terminal).map(|t| t.view.clone());
        v_flex()
            .size_full()
            .bg(background)
            .border_t_1()
            .border_color(border)
            .child(
                h_flex()
                    .h(px(30.))
                    .flex_none()
                    .border_b_1()
                    .border_color(border)
                    .child(h_flex().id("terminal-tabs").flex_1().min_w_0().h_full().overflow_x_scroll().children(tabs))
                    .child(
                        div().px_1().child(
                            Button::new("new-terminal")
                                .icon(IconName::Plus)
                                .ghost()
                                .xsmall()
                                .tooltip("New Terminal (Ctrl+Shift+`)")
                                .on_click(cx.listener(|this, _, window, cx| this.on_new_terminal(&NewTerminal, window, cx))),
                        ),
                    ),
            )
            .child(div().flex_1().min_h_0().children(active))
    }

    fn close_others(&mut self, keep: usize, window: &mut Window, cx: &mut Context<Self>) {
        let Some(path) = self.docs.get(keep).map(|d| d.path.clone()) else { return };
        let clean: Vec<usize> = (0..self.docs.len()).rev().filter(|&i| i != keep && !self.docs[i].dirty).collect();
        for ix in clean {
            self.docs.remove(ix);
        }
        if let Some(ix) = self.docs.iter().position(|d| d.path == path) {
            self.activate(ix, true, window, cx);
        }
    }

    fn render_start_page(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme();
        v_flex()
            .size_full()
            .p_8()
            .gap_4()
            .bg(theme.background)
            .child(div().text_2xl().font_weight(FontWeight::SEMIBOLD).child(if self.solution.is_some() { "No document open" } else { "code-code" }))
            .child(
                div()
                    .text_color(theme.muted_foreground)
                    .child(if self.solution.is_some() { "Open a file from the Solution Explorer." } else { "Open a .sln, .slnx or project file to get started." }),
            )
            .child(
                h_flex()
                    .gap_2()
                    .child(Button::new("open-solution").label("Open Solution...").primary().on_click(|_, window, cx| window.dispatch_action(Box::new(OpenSolution), cx)))
                    .child(Button::new("open-file").label("Open File...").outline().on_click(|_, window, cx| window.dispatch_action(Box::new(OpenFile), cx))),
            )
    }

    fn render_explorer(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme();
        let muted = theme.muted_foreground;
        let weak = cx.weak_entity();
        let menu_weak = cx.weak_entity();
        let active_path = self.active.and_then(|i| self.docs.get(i)).map(|d| explorer::file_id(&d.path));
        let startup = self.startup_projects();
        v_flex()
            .size_full()
            .bg(theme.sidebar)
            .border_l_1()
            .border_color(theme.border)
            .child(
                h_flex()
                    .h(px(30.))
                    .px_2()
                    .gap_1()
                    .border_b_1()
                    .border_color(theme.border)
                    .text_sm()
                    .child(div().flex_1().font_weight(FontWeight::SEMIBOLD).child("Solution Explorer"))
                    .child(
                        Button::new("sync-explorer")
                            .icon(IconName::ArrowLeft)
                            .ghost()
                            .xsmall()
                            .tooltip("Sync with Active Document (Ctrl+[)")
                            .on_click(cx.listener(|this, _, window, cx| this.on_reveal(&RevealInExplorer, window, cx))),
                    )
                    .child(
                        Button::new("refresh-explorer")
                            .icon(IconName::RefreshCw)
                            .ghost()
                            .xsmall()
                            .tooltip("Refresh")
                            .on_click(cx.listener(|this, _, _, cx| this.rescan_tree(false, cx))),
                    ),
            )
            .child(
                div().flex_1().min_h_0().text_sm().child(
                    tree(&self.tree, move |ix, entry, selected, _, _| {
                        let item = entry.item();
                        let id = item.id.to_string();
                        let kind = explorer::kind_of(&id);
                        let icon = match kind {
                            NodeKind::Solution => IconName::LayoutDashboard,
                            NodeKind::Project => IconName::Frame,
                            NodeKind::SolutionFolder | NodeKind::Folder => {
                                if entry.is_expanded() { IconName::FolderOpen } else { IconName::Folder }
                            }
                            NodeKind::File if entry.is_folder() => IconName::FileText,
                            NodeKind::File => IconName::File,
                        };
                        let bold = kind == NodeKind::Project && explorer::project_of(&id).is_some_and(|p| startup.contains(&p));
                        let is_active = active_path.as_deref() == Some(id.as_str());
                        let chevron = if entry.is_folder() {
                            Icon::new(if entry.is_expanded() { IconName::ChevronDown } else { IconName::ChevronRight })
                                .xsmall()
                                .text_color(muted)
                                .into_any_element()
                        } else {
                            div().w(px(12.)).into_any_element()
                        };
                        let weak = weak.clone();
                        ListItem::new(ix)
                            .selected(selected || is_active)
                            .h(px(22.))
                            .py_0()
                            .pl(px(4.) + px(14.) * entry.depth())
                            .child(
                                h_flex()
                                    .gap_1()
                                    .child(chevron)
                                    .child(Icon::new(icon).small().text_color(icon_color(kind, &item.label)))
                                    .child(div().when(bold, |d| d.font_weight(FontWeight::BOLD)).child(item.label.clone())),
                            )
                            .on_click(move |event, window, cx| {
                                let id = id.clone();
                                let _ = weak.update(cx, |this, cx| this.on_tree_click(&id, event.click_count(), window, cx));
                            })
                    })
                    .context_menu(move |_, entry, menu, _, _| {
                        let id = entry.item().id.to_string();
                        tree_context_menu(menu, &id, menu_weak.clone())
                    }),
                ),
            )
    }

    fn on_tree_click(&mut self, id: &str, clicks: usize, window: &mut Window, cx: &mut Context<Self>) {
        match explorer::kind_of(id) {
            NodeKind::File => {
                if let Some(path) = explorer::path_of(id) {
                    self.open_file(&path, clicks >= 2, window, cx);
                }
            }
            NodeKind::Project if clicks >= 2 => {
                if let Some(path) = explorer::project_of(id).and_then(|ix| self.solution.as_ref().map(|s| s.projects[ix].path.clone())) {
                    self.open_file(&path, true, window, cx);
                }
            }
            NodeKind::Solution if clicks >= 2 => {
                if let Some(path) = self.solution.as_ref().map(|s| s.path.clone()) {
                    self.open_file(&path, true, window, cx);
                }
            }
            _ => {}
        }
    }

    fn render_status_bar(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme();
        let (bg, fg) = match self.run_state {
            RunState::Idle => (theme.primary, theme.primary_foreground),
            RunState::Building | RunState::Running => (rgb(0xca5100).into(), rgb(0xffffff).into()),
        };
        let position = self.active.and_then(|i| self.docs.get(i)).map(|doc| {
            let editor = doc.editor.read(cx);
            let pos = editor.cursor_position();
            let eol = if doc.format.crlf { "CRLF" } else { "LF" };
            let encoding = if doc.format.bom { "UTF-8 with BOM" } else { "UTF-8" };
            format!("Ln: {}   Ch: {}   {eol}   {encoding}", pos.line + 1, pos.character + 1)
        });
        h_flex()
            .h(px(24.))
            .px_3()
            .gap_4()
            .bg(bg)
            .text_color(fg)
            .text_xs()
            .child(div().flex_1().truncate().child(self.status.clone()))
            .when(self.build_errors + self.build_warnings > 0, |this| {
                this.child(format!("{} errors, {} warnings", self.build_errors, self.build_warnings))
            })
            .children(position)
    }
}

/// Icon tint by item type, loosely following Visual Studio.
fn icon_color(kind: NodeKind, label: &str) -> Hsla {
    let hex = match kind {
        NodeKind::Solution | NodeKind::Project => 0x8f7fe5,
        NodeKind::SolutionFolder | NodeKind::Folder => 0xdcb67a,
        NodeKind::File => match label.rsplit('.').next().unwrap_or_default().to_ascii_lowercase().as_str() {
            "cs" => 0x68a0ff,
            "json" => 0xcbcb41,
            "razor" | "cshtml" | "html" => 0xe37933,
            "ts" | "js" => 0x519aba,
            "css" | "scss" => 0x42a5f5,
            "md" => 0x9d9d9d,
            _ => 0xc5c5c5,
        },
    };
    rgb(hex).into()
}

/// For tabs sharing a file name (e.g. several `Program.cs`), the parent folder that tells them apart.
fn disambiguation(docs: &[Doc], ix: usize) -> Option<String> {
    let doc = &docs[ix];
    let duplicate = docs.iter().enumerate().any(|(i, d)| i != ix && d.title.eq_ignore_ascii_case(&doc.title));
    if !duplicate {
        return None;
    }
    doc.path.parent().and_then(|p| p.file_name()).map(|n| n.to_string_lossy().into_owned())
}

/// `host:port` of a URL, for checking when an app accepts connections.
fn host_port(url: &str) -> Option<String> {
    let (scheme, rest) = url.split_once("://")?;
    let authority = rest.split(['/', '?', '#']).next()?;
    if authority.contains(':') && !authority.ends_with(']') {
        Some(authority.to_string())
    } else {
        Some(format!("{authority}:{}", if scheme == "https" { 443 } else { 80 }))
    }
}

fn tree_context_menu(
    menu: gpui_kit::component::menu::PopupMenu,
    id: &str,
    weak: WeakEntity<Workspace>,
) -> gpui_kit::component::menu::PopupMenu {
    let kind = explorer::kind_of(id);
    let path: Option<PathBuf> = match kind {
        NodeKind::File | NodeKind::Folder => explorer::path_of(id),
        _ => None,
    };
    let mut menu = menu;
    match kind {
        NodeKind::Project => {
            let Some(ix) = explorer::project_of(id) else { return menu };
            let (w1, w2, w3, w4) = (weak.clone(), weak.clone(), weak.clone(), weak.clone());
            menu = menu
                .item(PopupMenuItem::new("Set as Startup Project").on_click(move |_, _, cx| {
                    let _ = w1.update(cx, |this, cx| this.set_startup(Startup::Project(ix), cx));
                }))
                .item(PopupMenuItem::new("Build").on_click(move |_, _, cx| {
                    let _ = w2.update(cx, |this, cx| {
                        if let Some(s) = this.solution.clone() {
                            if this.run_state == RunState::Idle {
                                this.save_all(cx);
                                this.pending_run = None;
                                this.begin_build(&s, &[s.projects[ix].path.clone()], "build", cx);
                            }
                        }
                    });
                }))
                .item(PopupMenuItem::new("Edit Project File").on_click(move |_, window, cx| {
                    let _ = w3.update(cx, |this, cx| {
                        if let Some(p) = this.solution.as_ref().map(|s| s.projects[ix].path.clone()) {
                            this.open_file(&p, true, window, cx);
                        }
                    });
                }))
                .separator()
                .item(PopupMenuItem::new("Open Folder in File Explorer").on_click(move |_, _, cx| {
                    if let Some(dir) = w4.read_with(cx, |this, _| this.solution.as_ref().map(|s| s.projects[ix].path.clone())).ok().flatten() {
                        cx.reveal_path(&dir);
                    }
                }));
        }
        NodeKind::File => {
            let w = weak.clone();
            let p = path.clone();
            menu = menu.item(PopupMenuItem::new("Open").on_click(move |_, window, cx| {
                if let Some(p) = &p {
                    let _ = w.update(cx, |this, cx| this.open_file(p, true, window, cx));
                }
            }));
        }
        NodeKind::Solution => {
            let w = weak.clone();
            menu = menu.item(PopupMenuItem::new("Build Solution").on_click(move |_, _, cx| {
                let _ = w.update(cx, |this, cx| this.build(true, "build", cx));
            }));
        }
        _ => {}
    }
    if let Some(path) = path {
        let (p1, p2) = (path.clone(), path);
        menu = menu
            .separator()
            .item(PopupMenuItem::new("Copy Full Path").on_click(move |_, _, cx| {
                cx.write_to_clipboard(ClipboardItem::new_string(p1.display().to_string()));
            }))
            .item(PopupMenuItem::new("Open Containing Folder").on_click(move |_, _, cx| cx.reveal_path(&p2)));
    }
    menu
}

fn is_ignored(path: &Path) -> bool {
    path.components().any(|c| {
        let s = c.as_os_str().to_string_lossy();
        s.eq_ignore_ascii_case("bin") || s.eq_ignore_ascii_case("obj") || s == ".git" || s == ".vs" || s == "node_modules"
    })
}

impl Focusable for Workspace {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl Render for Workspace {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let (background, foreground) = (cx.theme().background, cx.theme().foreground);
        let center = v_resizable("center")
            .child(resizable_panel().child(self.render_editor_area(cx)))
            .child(resizable_panel().size(px(240.)).visible(self.show_terminal).child(self.render_terminal_panel(cx)));
        v_flex()
            .size_full()
            .key_context("Workspace")
            .track_focus(&self.focus)
            .bg(background)
            .text_color(foreground)
            .on_action(cx.listener(Self::on_open_solution))
            .on_action(cx.listener(Self::on_open_file))
            .on_action(cx.listener(Self::on_close_solution))
            .on_action(cx.listener(Self::on_save))
            .on_action(cx.listener(Self::on_save_all))
            .on_action(cx.listener(Self::on_close_tab))
            .on_action(cx.listener(Self::on_next_tab))
            .on_action(cx.listener(Self::on_previous_tab))
            .on_action(cx.listener(Self::on_start))
            .on_action(cx.listener(Self::on_start_without_debugging))
            .on_action(cx.listener(Self::on_stop))
            .on_action(cx.listener(Self::on_restart))
            .on_action(cx.listener(Self::on_build_solution))
            .on_action(cx.listener(Self::on_rebuild_solution))
            .on_action(cx.listener(Self::on_build_startup))
            .on_action(cx.listener(Self::on_toggle_terminal))
            .on_action(cx.listener(Self::on_new_terminal))
            .on_action(cx.listener(Self::on_reveal))
            .child(self.render_title_bar(cx))
            .child(
                h_flex()
                    .flex_1()
                    .min_h_0()
                    .child(self.projects_panel.clone())
                    .child(
                        div().flex_1().min_w_0().h_full().child(
                            h_resizable("main")
                                .child(resizable_panel().child(center))
                                .child(resizable_panel().size(px(340.)).size_range(px(180.)..px(900.)).child(self.render_explorer(cx))),
                        ),
                    ),
            )
            .child(self.render_status_bar(cx))
    }
}
