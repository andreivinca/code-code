//! A workspace as agents see it: the JSON the MCP tools return.

use gpui_kit::*;
use serde_json::json;

use super::Workspace;
use super::run::build_diagnostics;
use crate::terminal::{Exit, TerminalKind};

impl Workspace {
    pub fn status_json(&self, cx: &App) -> serde_json::Value {
        let Some(project) = &self.project else { return json!({ "project": null }) };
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
                    "selected": Some(ix) == self.terminals.active_index(),
                    "running": v.is_running(),
                    "exit_code": v.exit().and_then(Exit::code),
                })
            })
            .collect();
        let mut status = json!({
            "project": project.path(),
            "kind": project.kind().as_str(),
            "status": self.status.to_string(),
            "open_files": self.docs.iter().map(|d| json!({ "path": d.path, "unsaved": d.dirty })).collect::<Vec<_>>(),
            "active_file": self.docs.active().map(|d| d.path.clone()),
            "navigation": self.navigation_status(cx),
            "terminals": terminals,
        });
        if let Some(solution) = project.solution() {
            let profiles: Vec<_> = solution.launch_profiles.iter().map(|l| l.name.clone()).collect();
            let projects: Vec<_> = solution.startable_projects().map(|(_, p)| p.name.clone()).collect();
            status["solution"] = json!(solution.path);
            status["state"] = json!(self.run.state.as_str());
            status["configuration"] = json!(self.configuration);
            status["configurations"] = json!(solution.configurations);
            status["startup"] = json!(self.startup_label());
            status["startup_projects"] = json!(self.startup_projects().iter().map(|&ix| solution.projects[ix].name.clone()).collect::<Vec<_>>());
            status["startup_options"] = json!({ "launch_profiles": profiles, "projects": projects });
            status["startup_options"]["project_details"] = json!(solution.startable_projects().map(|(_, project)| json!({ "name": project.name, "path": project.path })).collect::<Vec<_>>());
            status["startup_options"]["launch_profile_details"] = json!(solution.launch_profiles.iter().map(|profile| json!({ "name": profile.name, "projects": profile.projects })).collect::<Vec<_>>());
            status["last_build"] = json!({ "errors": self.run.errors, "warnings": self.run.warnings });
        }
        status
    }

    /// The outcome of the last build, for MCP clients.
    pub fn build_report(&self, cx: &App) -> serde_json::Value {
        let build = self.build_terminal(cx);
        let exit = build.and_then(|v| v.exit());
        let diagnostics = build.map(build_diagnostics).unwrap_or_default();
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
            "state": self.run.state.as_str(),
            "status": self.status.to_string(),
            "build": match (build, exit) {
                (None, _) => "none",
                (Some(_), None) => "in progress",
                (Some(_), Some(Exit::Code(0))) => "succeeded",
                (Some(_), Some(Exit::Code(_))) => "failed",
                (Some(_), Some(Exit::Killed)) => "stopped",
            },
            "errors": errors,
            "warnings": diagnostics.len() - errors,
            "diagnostics": list,
            "running_apps": running,
        })
    }

    pub fn breakpoints_json(&self) -> serde_json::Value {
        let marks = self.marks.borrow();
        let files: Vec<_> = marks
            .breakpoints
            .files()
            .map(|(path, rows)| json!({ "file": path, "lines": rows.iter().map(|row| row + 1).collect::<Vec<_>>() }))
            .collect();
        json!({ "breakpoints": files })
    }

    pub fn terminal_output(&self, which: Option<&serde_json::Value>, tail: usize, cx: &App) -> anyhow::Result<serde_json::Value> {
        let ix = match which {
            None | Some(serde_json::Value::Null) => self.terminals.active_index().unwrap_or_default(),
            Some(serde_json::Value::Number(n)) => n.as_u64().unwrap_or(u64::MAX) as usize,
            Some(serde_json::Value::String(title)) => self
                .terminals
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
            "exit_code": view.exit().and_then(Exit::code),
            "total_lines": total,
            "text": lines.join("\n"),
        }))
    }
}
