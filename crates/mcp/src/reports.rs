//! A workspace as agents see it: the JSON the MCP tools return, read from the
//! engine's state.

use code_code_core::Ide;
use code_code_core::terminal::{Exit, TerminalKind};
use code_code_core::workspace::{
    BuildReport, BuildState, DEBUG_TAB_ID, DebugSection, DebugStatus, Definition, FrameValues, NavigationStatus, PanelTab,
    VariableTree, WatchesReport, Workspace, terminal_tab_id,
};
use serde_json::{Value, json};

pub fn status_json(workspace: &Workspace) -> Value {
    let Some(project) = workspace.project() else {
        return json!({ "project": null });
    };
    let mut status = json!({
        "project": project.path(),
        "kind": project.kind().as_str(),
        "status": workspace.status(),
        "open_files": workspace.docs().iter().map(|d| json!({ "path": d.path, "unsaved": d.is_dirty() })).collect::<Vec<_>>(),
        "active_file": workspace.docs().active().map(|d| d.path.clone()),
        "navigation": navigation_json(&workspace.navigation_status()),
        "terminals": terminal_tabs_json(workspace),
        "bottom_panel": list_terminals(workspace),
    });
    if let Some(solution) = project.solution() {
        let profiles: Vec<_> = solution.launch_profiles.iter().map(|l| l.name.clone()).collect();
        let projects: Vec<_> = solution.startable_projects().map(|(_, p)| p.name.clone()).collect();
        let (errors, warnings) = workspace.last_build_counts();
        status["solution"] = json!(solution.path);
        status["state"] = json!(workspace.run_state().as_str());
        status["configuration"] = json!(workspace.configuration());
        status["configurations"] = json!(solution.configurations);
        status["startup"] = json!(workspace.startup_label());
        status["startup_projects"] = json!(workspace.startup_projects().iter().map(|&ix| solution.projects[ix].name.clone()).collect::<Vec<_>>());
        let project_details: Vec<_> = solution.startable_projects().map(|(_, project)| json!({ "name": project.name, "path": project.path })).collect();
        let profile_details: Vec<_> = solution.launch_profiles.iter().map(|profile| json!({ "name": profile.name, "projects": profile.projects })).collect();
        status["startup_options"] = json!({
            "launch_profiles": profiles,
            "projects": projects,
            "project_details": project_details,
            "launch_profile_details": profile_details,
        });
        status["last_build"] = json!({ "errors": errors, "warnings": warnings });
    }
    status
}

/// The outcome of the last build.
pub fn build_report(workspace: &Workspace) -> Value {
    let BuildReport { build, diagnostics, running_apps } = workspace.build_report();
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
    json!({
        "state": workspace.run_state().as_str(),
        "status": workspace.status(),
        "build": match build {
            BuildState::None => "none",
            BuildState::InProgress => "in progress",
            BuildState::Succeeded => "succeeded",
            BuildState::Failed => "failed",
            BuildState::Stopped => "stopped",
        },
        "errors": errors,
        "warnings": diagnostics.len() - errors,
        "diagnostics": list,
        "running_apps": running_apps,
    })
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
            let workspace = p.workspace().map(|w| w.read());
            json!({
                "name": p.name(),
                "path": p.path(),
                "kind": p.kind().as_str(),
                "branch": p.detail(),
                "active": ide.active() == Some(ix),
                "loaded": workspace.is_some(),
                "state": workspace.map_or("not loaded", |w| w.run_state().as_str()),
            })
        })
        .collect();
    json!({ "projects": projects })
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
            let kind = match &terminal.kind {
                TerminalKind::Shell => "shell",
                TerminalKind::Build => "build",
                TerminalKind::Run(_) => "app",
            };
            json!({
                "id": terminal_tab_id(terminal.id()), "index": index, "title": terminal.title, "kind": kind, "selected": selected,
                "running": terminal.is_running(), "exit_code": terminal.exit().and_then(Exit::code),
                "accepts_input": terminal.accepts_input(), "closable": true, "initial_cwd": terminal.initial_cwd(),
            })
        }
    }
}

fn terminal_tabs_json(workspace: &Workspace) -> Vec<Value> {
    (0..workspace.terminals().len()).map(|index| panel_tab_json(workspace, PanelTab::Terminal(index))).collect()
}

pub fn list_terminals(workspace: &Workspace) -> Value {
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

pub fn terminal_output(workspace: &Workspace, tab: PanelTab, tail: usize) -> Value {
    let mut result = panel_tab_json(workspace, tab);
    if tab == PanelTab::Debug {
        result["debug"] = debug_snapshot(workspace);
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
fn debug_snapshot(workspace: &Workspace) -> Value {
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

/// What the debugger shows: the apps under it and, when one is paused, why, its
/// call stack and the values of frame `frame`.
pub fn debug_state(status: &DebugStatus, watches: &[String], frame: usize, values: Option<FrameValues>) -> Value {
    let apps: Vec<Value> = status.apps.iter().map(|app| json!({ "name": app.name, "state": if app.paused { "paused" } else { "running" } })).collect();
    let mut report = json!({ "state": status.state, "apps": apps, "watches": watches });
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

pub fn definitions_json(definitions: &[Definition]) -> Value {
    let definitions: Vec<Value> = definitions
        .iter()
        .map(|d| json!({ "path": d.path, "line": d.line, "column": d.column, "text": d.text }))
        .collect();
    json!({ "definitions": definitions })
}

#[cfg(test)]
mod tests {
    use super::output_tail;

    #[test]
    fn output_reading_returns_the_requested_tail_and_full_line_count() {
        let lines = vec!["first".into(), "second".into(), "third".into(), "  ".into()];
        assert_eq!(output_tail(lines.clone(), 2), (3, "second\nthird".into()));
        assert_eq!(output_tail(lines, 0), (3, "first\nsecond\nthird".into()));
    }
}
