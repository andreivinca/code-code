//! A workspace as agents see it: the JSON the MCP tools return, read from the
//! engine's state.

use std::path::Path;

use code_code_chat::test_runs::state_of;
use code_code_core::Ide;
use code_code_core::explorer::NodeKind;
use code_code_core::ide::{Happening, What};
use code_code_core::machine_name::reached_through;
use code_code_core::plugin::remote::{Callers, Connected, Connection, Opening, this_computer};
use code_code_core::terminal::{Exit, TerminalKind};
use code_code_core::workspace::{
    BuildReport, BuildState, DEBUG_TAB_ID, DebugApp, DebugSection, DebugStatus, EditedFile, FoundSymbol, FrameValues, LiveDiagnostic, LiveDiagnostics,
    LiveSeverity, NavigationStatus, OutlineSymbol, PanelTab, ServerWork, SymbolSpan, VariableTree, WatchesReport, Workspace, WorkspaceState as _, terminal_tab_id,
};
use lsp_types::{CodeAction, NumberOrString, SymbolKind};
use serde_json::{Value, json};

pub fn status_json(workspace: &Workspace) -> Value {
    let Some(project) = workspace.project() else {
        return json!({ "project": null });
    };
    let mut status = json!({
        "project": project.path(),
        "kind": project.kind(),
        "status": workspace.status(),
        "open_files": workspace.docs().iter().map(|d| json!({ "path": d.path, "unsaved": d.is_dirty() })).collect::<Vec<_>>(),
        "active_file": workspace.docs().active().map(|d| d.path.clone()),
        "navigation": navigation_json(&workspace.navigation_status()),
        "terminals": terminal_tabs_json(workspace),
        "bottom_panel": bottom_panel_json(workspace),
    });
    if let Some(work) = workspace.server_work() {
        status["language_server"] = server_work_json(&work);
    }
    if let Some(menu) = workspace.run_menu() {
        let options: Vec<Value> = menu
            .sections
            .iter()
            .map(|section| {
                let choices: Vec<Value> = section.choices().map(|c| json!({ "id": c.id, "label": c.label, "selected": c.checked })).collect();
                json!({ "section": section.title, "choices": choices })
            })
            .collect();
        status["run"] = json!({
            "state": workspace.run_state().as_str(),
            "starts": menu.label,
            "how": menu.detail,
            "options": options,
            "details": project.model().agent_status(),
            "last_build": last_build_json(workspace),
        });
    }
    status
}

/// What a language server is doing before its answers are complete.
fn server_work_json(ServerWork { language, work }: &ServerWork) -> Value {
    json!({ "language": language, "work": work.title, "message": work.message, "percentage": work.percentage })
}

/// The error and warning counts of the last build.
fn last_build_json(workspace: &Workspace) -> Value {
    let (errors, warnings) = workspace.last_build_counts();
    json!({ "errors": errors, "warnings": warnings })
}

/// Which diagnostics a build report lists; the others are only counted.
#[derive(Clone, Copy)]
pub enum Severity {
    All,
    Errors,
    Warnings,
}

impl Severity {
    /// The severity a call names: `all`, `error` or `warning`.
    pub fn named(name: &str) -> anyhow::Result<Severity> {
        match name {
            "all" => Ok(Severity::All),
            "error" => Ok(Severity::Errors),
            "warning" => Ok(Severity::Warnings),
            _ => anyhow::bail!("`severity` is all, error or warning, not {name}"),
        }
    }

    fn includes(self, is_error: bool) -> bool {
        match self {
            Severity::All => true,
            Severity::Errors => is_error,
            Severity::Warnings => !is_error,
        }
    }
}

/// The outcome of the last build, listing the diagnostics of `severity`, errors
/// first, `max_diagnostics` of them at most.
pub fn build_json(workspace: &Workspace, severity: Severity, max_diagnostics: usize) -> Value {
    let BuildReport { build, diagnostics, running_apps } = workspace.build_report();
    let errors = diagnostics.iter().filter(|d| d.is_error).count();
    let matching = diagnostics.iter().filter(|d| severity.includes(d.is_error)).count();
    let list: Vec<_> = diagnostics
        .iter()
        .filter(|d| severity.includes(d.is_error))
        .take(max_diagnostics)
        .map(|d| {
            let severity = if d.is_error {
                "error"
            } else {
                "warning"
            };
            json!({
                "severity": severity,
                "file": d.file,
                "line": d.line,
                "column": d.column,
                "code": d.code,
                "message": d.message,
            })
        })
        .collect();
    json!({
        "state": workspace.run_state().as_str(),
        "status": workspace.status(),
        "build": build_state_name(build),
        "errors": errors,
        "warnings": diagnostics.len() - errors,
        "truncated": matching > list.len(),
        "diagnostics": list,
        "running_apps": running_apps,
    })
}

/// How a build went, as the build report names it.
fn build_state_name(build: BuildState) -> &'static str {
    match build {
        BuildState::None => "none",
        BuildState::InProgress => "in progress",
        BuildState::Succeeded => "succeeded",
        BuildState::Failed => "failed",
        BuildState::Stopped => "stopped",
    }
}

pub fn breakpoints_json(workspace: &Workspace) -> Value {
    let files: Vec<_> = workspace
        .breakpoints()
        .files()
        .map(|(path, rows)| json!({ "file": path, "lines": rows.iter().map(|row| row + 1).collect::<Vec<_>>() }))
        .collect();
    json!({ "breakpoints": files })
}

pub fn navigation_json(status: &NavigationStatus) -> Value {
    json!({
        "location": status.location.as_ref().map(|(path, line, column)| json!({
            "path": path,
            "line": line,
            "column": column,
        })),
        "can_go_back": status.can_go_back,
        "can_go_forward": status.can_go_forward,
    })
}

pub fn projects_json(ide: &Ide) -> Value {
    let projects: Vec<_> = ide
        .projects()
        .iter()
        .enumerate()
        .map(|(ix, p)| {
            let handle = p.handle(ide.frontend());
            let workspace = handle.as_ref().map(|w| w.read());
            json!({
                "name": p.name(),
                "path": p.path(),
                "kind": p.kind(),
                "branch": p.detail(),
                "host": p.remote().map(|remote| remote.location()),
                "tests_of": p.tests_of(),
                "active": ide.active() == Some(ix),
                "loaded": workspace.is_some(),
                "state": workspace.map_or("not loaded", |w| w.run_state().as_str()),
            })
        })
        .collect();
    json!({ "projects": projects })
}

/// The other machines added, and the clients connected to this one, as list_machines reports them.
pub fn machines_json(ide: &Ide) -> Value {
    let lead = ide.lead_machine().map(|machine| machine.name());
    let view = ide.projects_view();
    let machines: Vec<_> = ide
        .machines()
        .iter()
        .map(|entry| {
            let name = entry.name();
            let (connection, reason) = match entry.machine().connection() {
                Connection::Idle => ("idle", None),
                Connection::Connecting => ("connecting", None),
                Connection::Online => ("online", None),
                Connection::Offline(reason) => ("offline", Some(reason)),
            };
            let projects = ide.projects().iter().filter(|p| p.remote().is_some_and(|remote| remote.location() == name)).count();
            let opens: Vec<_> = entry
                .machine()
                .project_file_openings()
                .into_iter()
                .filter_map(|opening| match opening {
                    Opening::ProjectFile { kind, label } => Some(json!({ "kind": kind, "label": label })),
                    Opening::Folder | Opening::ChooseFolder => None,
                })
                .collect();
            json!({
                "host": name,
                "added_by": reached_through(&name),
                "computer": entry.machine().computer(),
                "connection": connection,
                "offline_reason": reason,
                "load": entry.machine().load(),
                "test_machine": entry.machine().is_test_machine(),
                "expanded": view.expanded.contains(&name),
                "lead_shown": lead.as_ref() == Some(&name),
                "projects": projects,
                "opens": opens,
            })
        })
        .collect();
    let callers = ide.callers();
    json!({
        "this_computer": this_computer(),
        "test_machine_here": ide.is_test_machine(None),
        "lead_shown_here": lead.is_none(),
        "machines": machines,
        "clients": callers.as_ref().map(clients_json),
        "blocked": callers.map(|callers| callers.blocked),
    })
}

/// The connections to this machine, as list_machines reports them.
fn clients_json(callers: &Callers) -> Vec<Value> {
    let parents = callers.parents();
    let is_parent = |connected: &Connected| connected.through.is_none() && parents.iter().any(|parent| parent.caller.is(&connected.caller));
    callers
        .connected
        .iter()
        .map(|connected| {
            let Connected { caller, through, since_ms } = connected;
            json!({
                "computer": Some(&caller.computer).filter(|computer| !computer.is_empty()),
                "identity": caller.identity,
                "phone": caller.phone,
                "parent": is_parent(connected),
                "through": through,
                "since_ms": since_ms,
            })
        })
        .collect()
}

pub fn panel_tab_json(workspace: &Workspace, tab: PanelTab) -> Value {
    let selected = workspace.active_panel_tab() == Some(tab);
    match tab {
        PanelTab::Debug => json!({
            "id": DEBUG_TAB_ID, "index": null, "title": "Debug", "kind": "debug", "selected": selected,
            "running": workspace.is_debugging(), "exit_code": null, "accepts_input": false, "closable": false,
            "sections": section_names(), "active_section": workspace.debug_view().section().name(),
        }),
        PanelTab::Terminal(index) => {
            let terminal = &workspace.terminals()[index];
            json!({
                "id": terminal_tab_id(terminal.id()), "index": index, "title": terminal.title, "kind": terminal_kind_name(&terminal.kind), "selected": selected,
                "running": terminal.is_running(), "exit_code": terminal.exit().and_then(Exit::code),
                "accepts_input": terminal.accepts_input(), "closable": true, "initial_cwd": terminal.initial_cwd(),
            })
        }
    }
}

/// What a terminal runs, as its tab names it.
fn terminal_kind_name(kind: &TerminalKind) -> &'static str {
    match kind {
        TerminalKind::Shell => "shell",
        TerminalKind::Build => "build",
        TerminalKind::Run(_) => "app",
    }
}

fn terminal_tabs_json(workspace: &Workspace) -> Vec<Value> {
    (0..workspace.terminals().len()).map(|index| panel_tab_json(workspace, PanelTab::Terminal(index))).collect()
}

pub fn bottom_panel_json(workspace: &Workspace) -> Value {
    let tabs: Vec<_> = workspace.panel_tabs().iter().map(|tab| panel_tab_json(workspace, tab.tab)).collect();
    let active = tabs.iter().find(|tab| tab["selected"] == true).map(|tab| tab["id"].clone());
    json!({ "visible": workspace.bottom_panel_visible(), "active_tab": active, "tabs": tabs })
}

/// The last `tail` lines of a tab's text (all of them when `tail` is 0), without the
/// blank lines at its end, and how many lines that text has.
pub fn output_tail(mut lines: Vec<String>, tail: usize) -> (usize, String) {
    while lines.last().is_some_and(|line| line.trim().is_empty()) {
        lines.pop();
    }
    let total = lines.len();
    if tail > 0 && total > tail {
        lines.drain(..total - tail);
    }
    (total, lines.join("\n"))
}

pub fn terminal_output_json(workspace: &Workspace, tab: PanelTab, tail: usize) -> Value {
    let mut result = panel_tab_json(workspace, tab);
    if tab == PanelTab::Debug {
        result["debug"] = debug_snapshot_json(workspace);
    }
    let (total, text) = output_tail(workspace.panel_tab_lines(tab), tail);
    result["total_lines"] = json!(total);
    result["text"] = json!(text);
    result
}

fn section_names() -> Vec<&'static str> {
    DebugSection::ALL.iter().map(|section| section.name()).collect()
}

/// A snapshot of the debugger rows the Debug tab shows, without debugger requests.
fn debug_snapshot_json(workspace: &Workspace) -> Value {
    let view = workspace.debug_view();
    let rows = |tree| {
        view.rows(tree)
            .iter()
            .map(|row| json!({
                "name": row.variable.name, "value": row.variable.value, "type": row.variable.type_name,
                "depth": row.depth, "expanded": row.expanded, "has_children": row.variable.variables_reference != 0,
            }))
            .collect::<Vec<_>>()
    };
    json!({
        "section": view.section().name(),
        "sections": section_names(),
        "message": view.message(),
        "selected_frame": view.selected_frame(),
        "frames": view.frames().iter().enumerate().map(|(ix, frame)| json!({
            "index": ix, "name": frame.name, "path": frame.path(), "line": frame.line, "column": frame.column,
            "selected": view.selected_frame() == Some(ix),
        })).collect::<Vec<_>>(),
        "locals": rows(VariableTree::Locals),
        "watches": rows(VariableTree::Watch),
    })
}

/// One app under the debugger, and whether it is paused.
fn app_json(app: &DebugApp) -> Value {
    let state = if app.paused {
        "paused"
    } else {
        "running"
    };
    json!({ "name": app.name, "state": state })
}

/// What the debugger shows: the apps under it and, when one is paused, why, its
/// call stack and the values of frame `frame`.
pub fn debug_state_json(status: &DebugStatus, watches: &[String], frame: usize, values: Option<FrameValues>) -> Value {
    let apps: Vec<Value> = status.apps.iter().map(app_json).collect();
    let mut report = json!({ "state": status.state.as_str(), "apps": apps, "watches": watches });
    if let Some(paused) = &status.paused {
        let stack: Vec<Value> = paused
            .frames
            .iter()
            .enumerate()
            .map(|(index, f)| json!({ "index": index, "name": f.name, "file": f.path(), "line": f.line, "column": f.column }))
            .collect();
        report["paused"] = json!({ "app": paused.app, "reason": paused.reason, "thread": paused.thread, "frames": stack, "frame": frame });
    }
    if let Some(values) = values {
        report["paused"]["locals"] = json!(values.locals);
        report["paused"]["watches"] = json!(values.watches);
    }
    report
}

pub fn watches_json(report: &WatchesReport) -> Value {
    json!({ "paused": report.paused, "frame": report.frame, "watches": report.watches })
}

/// The kind of an explorer row, as `list_files` names it.
pub fn node_kind_name(kind: NodeKind) -> &'static str {
    match kind {
        NodeKind::Root => "root",
        NodeKind::Group => "group",
        NodeKind::Project => "project",
        NodeKind::Folder => "folder",
        NodeKind::File => "file",
    }
}

/// A file's outline, `max_depth` levels of it at most.
pub fn outline_json(symbols: &[OutlineSymbol], max_depth: Option<usize>) -> Value {
    json!({ "symbols": outline_symbols_json(symbols, max_depth.unwrap_or(usize::MAX)) })
}

/// Symbols of an outline and, while `depth` allows, the symbols inside them; what an
/// agent does not need (no detail, no children) is left out.
fn outline_symbols_json(symbols: &[OutlineSymbol], depth: usize) -> Vec<Value> {
    symbols
        .iter()
        .map(|symbol| {
            let mut json = json!({
                "name": symbol.name,
                "kind": symbol_kind_name(symbol.kind),
                "line": symbol.line,
                "column": symbol.column,
                "end_line": symbol.end_line,
            });
            if let Some(detail) = &symbol.detail {
                json["detail"] = json!(detail);
            }
            if depth > 1 && !symbol.children.is_empty() {
                json["children"] = json!(outline_symbols_json(&symbol.children, depth - 1));
            }
            json
        })
        .collect()
}

/// Symbols found by name; `total` counts those the server found, also the ones left
/// out, and `truncated` says whether some were left out for the limit.
pub fn found_symbols_json(symbols: &[FoundSymbol], total: usize, truncated: bool) -> Value {
    let symbols: Vec<Value> = symbols
        .iter()
        .map(|s| {
            json!({
                "name": s.name,
                "kind": symbol_kind_name(s.kind),
                "container": s.container,
                "path": s.path,
                "line": s.line,
                "column": s.column,
            })
        })
        .collect();
    json!({ "symbols": symbols, "total": total, "truncated": truncated })
}

/// Which of the language server's diagnostics an answer lists; the others are only counted.
#[derive(Clone, Copy)]
pub enum LiveFilter {
    /// Errors and warnings.
    Problems,
    All,
    Only(LiveSeverity),
}

impl LiveFilter {
    /// The filter a call names: `problems`, `all`, or one severity.
    pub fn named(name: &str) -> anyhow::Result<LiveFilter> {
        match name {
            "problems" => Ok(LiveFilter::Problems),
            "all" => Ok(LiveFilter::All),
            "error" => Ok(LiveFilter::Only(LiveSeverity::Error)),
            "warning" => Ok(LiveFilter::Only(LiveSeverity::Warning)),
            "information" => Ok(LiveFilter::Only(LiveSeverity::Information)),
            "hint" => Ok(LiveFilter::Only(LiveSeverity::Hint)),
            _ => anyhow::bail!("`severity` is problems, all, error, warning, information or hint, not {name}"),
        }
    }

    fn includes(self, severity: LiveSeverity) -> bool {
        match self {
            LiveFilter::Problems => severity <= LiveSeverity::Warning,
            LiveFilter::All => true,
            LiveFilter::Only(only) => severity == only,
        }
    }
}

fn live_severity_name(severity: LiveSeverity) -> &'static str {
    match severity {
        LiveSeverity::Error => "error",
        LiveSeverity::Warning => "warning",
        LiveSeverity::Information => "information",
        LiveSeverity::Hint => "hint",
    }
}

/// The problems the language server finds now: the counts of all of them, then
/// those `filter` includes, the worst first, `max_diagnostics` at most, under
/// their files. `complete` says the server had caught up; `work` is what it
/// was doing when it had not.
pub fn live_diagnostics_json(found: &LiveDiagnostics, filter: LiveFilter, max_diagnostics: usize, complete: bool, work: Option<ServerWork>) -> Value {
    let count = |severity: LiveSeverity| found.diagnostics.iter().filter(|d| d.severity == severity).count();
    let matching = || found.diagnostics.iter().filter(|d| filter.includes(d.severity));
    let mut listed: Vec<&LiveDiagnostic> = matching().take(max_diagnostics).collect();
    let truncated = matching().count() > listed.len();
    listed.sort_by(|a, b| (&a.path, a.line, a.column).cmp(&(&b.path, b.line, b.column)));
    let files: Vec<Value> = listed
        .chunk_by(|a, b| a.path == b.path)
        .map(|file| json!({ "path": file[0].path, "diagnostics": file.iter().map(|d| live_diagnostic_json(d)).collect::<Vec<_>>() }))
        .collect();
    let mut report = json!({
        "errors": count(LiveSeverity::Error),
        "warnings": count(LiveSeverity::Warning),
        "information": count(LiveSeverity::Information),
        "hints": count(LiveSeverity::Hint),
        "complete": complete,
        "truncated": truncated,
        "files": files,
    });
    if !found.unconfirmed.is_empty() {
        report["unconfirmed"] = json!(found.unconfirmed);
    }
    if let Some(work) = work.filter(|_| !complete) {
        report["language_server"] = server_work_json(&work);
    }
    report
}

/// A problem under its file; a code the server did not give is left out.
fn live_diagnostic_json(diagnostic: &LiveDiagnostic) -> Value {
    let mut json = json!({
        "line": diagnostic.line,
        "column": diagnostic.column,
        "severity": live_severity_name(diagnostic.severity),
        "message": diagnostic.message,
    });
    if let Some(code) = &diagnostic.code {
        json["code"] = json!(code);
    }
    json
}

/// A symbol's kind as agents read it.
pub fn symbol_kind_name(kind: SymbolKind) -> &'static str {
    match kind {
        SymbolKind::FILE => "file",
        SymbolKind::MODULE => "module",
        SymbolKind::NAMESPACE => "namespace",
        SymbolKind::PACKAGE => "package",
        SymbolKind::CLASS => "class",
        SymbolKind::METHOD => "method",
        SymbolKind::PROPERTY => "property",
        SymbolKind::FIELD => "field",
        SymbolKind::CONSTRUCTOR => "constructor",
        SymbolKind::ENUM => "enum",
        SymbolKind::INTERFACE => "interface",
        SymbolKind::FUNCTION => "function",
        SymbolKind::VARIABLE => "variable",
        SymbolKind::CONSTANT => "constant",
        SymbolKind::STRING => "string",
        SymbolKind::NUMBER => "number",
        SymbolKind::BOOLEAN => "boolean",
        SymbolKind::ARRAY => "array",
        SymbolKind::OBJECT => "object",
        SymbolKind::KEY => "key",
        SymbolKind::NULL => "null",
        SymbolKind::ENUM_MEMBER => "enum member",
        SymbolKind::STRUCT => "struct",
        SymbolKind::EVENT => "event",
        SymbolKind::OPERATOR => "operator",
        SymbolKind::TYPE_PARAMETER => "type parameter",
        _ => "other",
    }
}

/// A declaration found by its name in `path`: where it is and the `text` of its lines.
pub fn symbol_json(path: &Path, span: &SymbolSpan, text: &str) -> Value {
    json!({
        "path": path,
        "name": span.name,
        "kind": symbol_kind_name(span.kind),
        "start_line": span.start_line,
        "end_line": span.end_line,
        "text": text,
    })
}

/// The files a change of the language server changed, each with its number of edits.
pub fn edited_files_json(edited: &[EditedFile], saved: bool) -> Value {
    let files: Vec<Value> = edited.iter().map(|file| json!({ "path": file.path, "edits": file.edits })).collect();
    json!({ "files": files, "edits": edited.iter().map(|file| file.edits).sum::<usize>(), "saved": saved })
}

/// The code actions offered at a place: each one's title, kind, whether the server
/// prefers it, and the problems it fixes.
pub fn code_actions_json(actions: &[CodeAction]) -> Value {
    let actions: Vec<Value> = actions
        .iter()
        .map(|action| {
            let fixes: Vec<Value> = action.diagnostics.iter().flatten().map(|d| json!({ "message": d.message.trim(), "code": d.code.as_ref().map(code_name) })).collect();
            json!({
                "title": action.title,
                "kind": action.kind.as_ref().map(|kind| kind.as_str()),
                "preferred": action.is_preferred.unwrap_or(false),
                "fixes": fixes,
            })
        })
        .collect();
    json!({ "count": actions.len(), "actions": actions })
}

fn code_name(code: &NumberOrString) -> String {
    match code {
        NumberOrString::Number(number) => number.to_string(),
        NumberOrString::String(text) => text.clone(),
    }
}

/// What the user has in front of them in a project: the file, the caret and the
/// selection, the unsaved files, the last build and the debugger.
pub fn editor_context_json(workspace: &Workspace) -> Value {
    let active = workspace.docs().active().filter(|doc| !doc.is_diff()).map(|doc| {
        let cursor = doc.cursor();
        let selection = doc.selection().map(|range| {
            json!({
                "start": { "line": range.start.line + 1, "column": range.start.character + 1 },
                "end": { "line": range.end.line + 1, "column": range.end.character + 1 },
                "text": doc.selected_text(),
            })
        });
        json!({
            "path": doc.path,
            "line": cursor.line + 1,
            "column": cursor.character + 1,
            "selection": selection,
            "unsaved": doc.is_dirty(),
        })
    });
    let status = workspace.debug_status();
    let paused = status.paused.as_ref().map(|paused| {
        let top = paused.frames.first();
        json!({ "app": paused.app, "reason": paused.reason, "file": top.and_then(|f| f.path()), "line": top.map(|f| f.line) })
    });
    json!({
        "project": workspace.project_info().map(|project| project.path.clone()),
        "branch": workspace.branch(),
        "status": workspace.status(),
        "active_file": active,
        "unsaved_files": workspace.docs().iter().filter(|doc| doc.is_dirty()).map(|doc| doc.path.clone()).collect::<Vec<_>>(),
        "run": { "state": workspace.run_state().as_str(), "last_build": last_build_json(workspace) },
        "debugger": { "state": status.state.as_str(), "paused": paused },
    })
}

const THREAD_FINISHED: &str = "thread_finished";
const THREAD_FAILED: &str = "thread_failed";
const THREAD_NEEDS_ANSWER: &str = "thread_needs_answer";

/// The happenings of the chat's threads, by the names agents ask for them with: they are
/// told to those that ask only, as nobody hears of them until someone does.
pub const THREAD_HAPPENINGS: [&str; 3] = [THREAD_FINISHED, THREAD_FAILED, THREAD_NEEDS_ANSWER];

/// The name agents filter happenings by, as `happening_json` reports it.
pub fn happening_name(what: &What) -> &'static str {
    match what {
        What::BuildStarted { .. } => "build_started",
        What::BuildFinished { .. } => "build_finished",
        What::AppStarted { .. } => "app_started",
        What::AppExited { .. } => "app_exited",
        What::AppReady { .. } => "app_ready",
        What::DebuggerPaused { .. } => "debugger_paused",
        What::DebuggerResumed => "debugger_resumed",
        What::TerminalClosed { .. } => "terminal_closed",
        What::FileEdited { .. } => "file_edited",
        What::FileSaved { .. } => "file_saved",
        What::BranchSwitched { .. } => "branch_switched",
        What::DiagnosticsChanged { .. } => "diagnostics_changed",
        What::Error { .. } => "error",
        What::TestRunEnded { .. } => "test_run_ended",
        What::ThreadFinished { .. } => THREAD_FINISHED,
        What::ThreadFailed { .. } => THREAD_FAILED,
        What::ThreadNeedsAnswer { .. } => THREAD_NEEDS_ANSWER,
    }
}

pub fn happening_json(happening: &Happening) -> Value {
    let mut report = match &happening.what {
        What::BuildStarted { terminal } => json!({ "terminal": terminal_tab_id(*terminal) }),
        What::BuildFinished { terminal, exit, errors, warnings } => json!({
            "terminal": terminal_tab_id(*terminal),
            "result": match exit {
                Exit::Code(0) => "succeeded",
                Exit::Code(_) => "failed",
                Exit::Killed => "stopped",
            },
            "errors": errors,
            "warnings": warnings,
        }),
        What::AppStarted { terminal, app } => json!({ "terminal": terminal_tab_id(*terminal), "app": app }),
        What::AppExited { terminal, app, exit } => json!({ "terminal": terminal_tab_id(*terminal), "app": app, "exit_code": exit.code() }),
        What::AppReady { url } => json!({ "url": url }),
        What::DebuggerPaused { app, reason, file, line } => json!({ "app": app, "reason": reason, "file": file, "line": line }),
        What::DebuggerResumed => json!({}),
        What::TerminalClosed { terminal, title } => json!({ "terminal": terminal_tab_id(*terminal), "title": title }),
        What::FileEdited { path } | What::FileSaved { path } => json!({ "path": path }),
        What::BranchSwitched { branch } => json!({ "branch": branch }),
        What::DiagnosticsChanged { errors, warnings } => json!({ "errors": errors, "warnings": warnings }),
        What::Error { title, message } => json!({ "title": title, "message": message }),
        What::TestRunEnded { run, command, end, counts } => json!({
            "run_id": run.to_string(),
            "command": command,
            "state": state_of(end),
            "passed": counts.passed,
            "failed": counts.failed,
            "ignored": counts.ignored,
        }),
        What::ThreadFinished { thread, outcome, stopped } => json!({ "thread_id": thread.id, "title": thread.title, "spawned_by": thread.spawned_by, "outcome": outcome, "stopped": stopped }),
        What::ThreadFailed { thread, error } => json!({ "thread_id": thread.id, "title": thread.title, "spawned_by": thread.spawned_by, "error": error }),
        What::ThreadNeedsAnswer { thread, requests } => json!({ "thread_id": thread.id, "title": thread.title, "spawned_by": thread.spawned_by, "requests": requests }),
    };
    report["seq"] = json!(happening.seq);
    report["event"] = json!(happening_name(&happening.what));
    report["project"] = json!(happening.project);
    report
}

#[cfg(test)]
mod tests {
    use code_code_core::workspace::{LiveDiagnostic, LiveDiagnostics, LiveSeverity};
    use serde_json::json;

    use super::{LiveFilter, Severity, live_diagnostics_json, output_tail};

    #[test]
    fn the_language_servers_diagnostics_are_listed_by_severity_under_their_files() {
        let diagnostic = |path: &str, line: u32, severity: LiveSeverity, code: Option<&str>| LiveDiagnostic {
            path: path.into(),
            line,
            column: 1,
            severity,
            code: code.map(str::to_string),
            message: format!("{severity:?} at {line}"),
        };
        let found = LiveDiagnostics {
            diagnostics: vec![
                diagnostic("/src/a.rs", 9, LiveSeverity::Error, Some("E0308")),
                diagnostic("/src/b.rs", 2, LiveSeverity::Error, None),
                diagnostic("/src/a.rs", 3, LiveSeverity::Warning, None),
                diagnostic("/src/a.rs", 5, LiveSeverity::Hint, None),
            ],
            unconfirmed: vec!["/src/c.rs".into()],
        };
        let problems = live_diagnostics_json(&found, LiveFilter::named("problems").unwrap(), 100, true, None);
        assert_eq!((&problems["errors"], &problems["warnings"], &problems["information"], &problems["hints"]), (&json!(2), &json!(1), &json!(0), &json!(1)));
        assert_eq!(problems["truncated"], false);
        assert_eq!(problems["unconfirmed"], json!(["/src/c.rs"]));
        assert_eq!(problems["files"][0]["path"], "/src/a.rs");
        assert_eq!(problems["files"][0]["diagnostics"], json!([
            { "line": 3, "column": 1, "severity": "warning", "message": "Warning at 3" },
            { "line": 9, "column": 1, "severity": "error", "message": "Error at 9", "code": "E0308" },
        ]));
        assert_eq!(problems["files"][1]["diagnostics"][0]["line"], 2);
        let worst = live_diagnostics_json(&found, LiveFilter::named("all").unwrap(), 2, false, None);
        assert_eq!(worst["truncated"], true);
        assert_eq!(worst["complete"], false);
        assert_eq!(worst["files"].as_array().unwrap().iter().map(|file| file["diagnostics"][0]["severity"].clone()).collect::<Vec<_>>(), ["error", "error"]);
        let hints = live_diagnostics_json(&found, LiveFilter::named("hint").unwrap(), 100, true, None);
        assert_eq!(hints["files"][0]["diagnostics"][0]["line"], 5);
        assert!(hints["files"].as_array().unwrap().len() == 1);
        assert!(LiveFilter::named("fatal").is_err());
    }

    #[test]
    fn each_severity_lists_its_diagnostics() {
        let all = Severity::named("all").unwrap();
        let errors = Severity::named("error").unwrap();
        let warnings = Severity::named("warning").unwrap();
        assert!(all.includes(true) && all.includes(false));
        assert!(errors.includes(true) && !errors.includes(false));
        assert!(!warnings.includes(true) && warnings.includes(false));
        assert!(Severity::named("info").is_err());
    }

    #[test]
    fn output_reading_returns_the_requested_tail_and_full_line_count() {
        let lines = vec!["first".into(), "second".into(), "third".into(), "  ".into()];
        assert_eq!(output_tail(lines.clone(), 2), (3, "second\nthird".into()));
        assert_eq!(output_tail(lines, 0), (3, "first\nsecond\nthird".into()));
    }
}
