//! Bottom-panel discovery and terminal operations shared by MCP tools.

use std::path::{Path, PathBuf};

use gpui_kit::*;
use serde_json::{Value, json};

use super::Workspace;
use crate::paths;
use crate::terminal::TerminalKind;

const DEBUG_ID: &str = "panel:debug";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum PanelTab {
    Terminal(usize),
    Debug,
}

struct TabIdentity {
    target: PanelTab,
    id: String,
    title: String,
}

fn resolve_tab(which: Option<&Value>, active: Option<PanelTab>, tabs: &[TabIdentity]) -> anyhow::Result<PanelTab> {
    match which {
        None | Some(Value::Null) => active.ok_or_else(|| anyhow::anyhow!("No bottom-panel tab is selected; use list_terminals")),
        Some(Value::Number(number)) => {
            let index = number.as_u64().and_then(|index| usize::try_from(index).ok())
                .ok_or_else(|| anyhow::anyhow!("A terminal index must be a non-negative integer"))?;
            tabs.iter().find(|tab| tab.target == PanelTab::Terminal(index)).map(|tab| tab.target)
                .ok_or_else(|| anyhow::anyhow!("No terminal tab {index}; use list_terminals"))
        }
        Some(Value::String(query)) => {
            if let Some(tab) = tabs.iter().find(|tab| tab.id == *query) {
                return Ok(tab.target);
            }
            anyhow::ensure!(!query.starts_with("terminal:") && query != DEBUG_ID, "No tab with id '{query}' in this project; use list_terminals");
            let matches: Vec<_> = tabs.iter().filter(|tab| tab.title.eq_ignore_ascii_case(query)).collect();
            match matches.as_slice() {
                [tab] => Ok(tab.target),
                [] => anyhow::bail!("No bottom-panel tab '{query}'; use list_terminals"),
                _ => anyhow::bail!("Several tabs are named '{query}'; use an id from list_terminals"),
            }
        }
        Some(other) => anyhow::bail!("Invalid terminal selector: {other}; use a tab id, title or numeric index"),
    }
}

fn output_tail(mut lines: Vec<String>, tail: usize) -> (usize, String) {
    while lines.last().is_some_and(|line| line.trim().is_empty()) {
        lines.pop();
    }
    let total = lines.len();
    if tail > 0 && total > tail {
        lines.drain(..total - tail);
    }
    (total, lines.join("\n"))
}

fn validate_title(title: &str) -> anyhow::Result<()> {
    anyhow::ensure!(!title.trim().is_empty(), "The terminal title cannot be blank");
    anyhow::ensure!(!title.chars().any(char::is_control), "Terminal titles must be a single line without control characters");
    Ok(())
}

impl Workspace {
    fn active_panel_tab(&self) -> Option<PanelTab> {
        if self.debug.is_active() && self.debug_tab_active {
            Some(PanelTab::Debug)
        } else {
            self.terminals.active_index().map(PanelTab::Terminal)
        }
    }

    fn tab_identities(&self, cx: &App) -> Vec<TabIdentity> {
        let mut tabs = Vec::new();
        if self.debug.is_active() {
            tabs.push(TabIdentity { target: PanelTab::Debug, id: DEBUG_ID.into(), title: "Debug".into() });
        }
        tabs.extend(self.terminals.iter().enumerate().map(|(index, tab)| TabIdentity {
            target: PanelTab::Terminal(index), id: tab.id(), title: tab.view.read(cx).title.to_string(),
        }));
        tabs
    }

    fn resolve_panel_tab(&self, which: Option<&Value>, cx: &App) -> anyhow::Result<PanelTab> {
        resolve_tab(which, self.active_panel_tab(), &self.tab_identities(cx))
    }

    fn panel_tab_json(&self, target: PanelTab, cx: &App) -> Value {
        let selected = self.active_panel_tab() == Some(target);
        match target {
            PanelTab::Debug => json!({
                "id": DEBUG_ID, "index": null, "title": "Debug", "kind": "debug", "selected": selected,
                "running": self.debug.is_active(), "exit_code": null, "accepts_input": false, "closable": false,
                "sections": ["call_stack", "locals", "watch"], "active_section": self.debug_panel.read(cx).section_name(),
            }),
            PanelTab::Terminal(index) => {
                let tab = &self.terminals[index];
                let view = tab.view.read(cx);
                let kind = match &view.kind {
                    TerminalKind::Shell => "shell",
                    TerminalKind::Build => "build",
                    TerminalKind::Run(_) => "app",
                };
                json!({
                    "id": tab.id(), "index": index, "title": view.title.to_string(), "kind": kind, "selected": selected,
                    "running": view.is_running(), "exit_code": view.exit().and_then(crate::terminal::Exit::code),
                    "accepts_input": view.accepts_input(), "closable": true, "initial_cwd": view.initial_cwd(),
                })
            }
        }
    }

    pub(super) fn terminal_tabs_json(&self, cx: &App) -> Vec<Value> {
        self.terminals.iter().enumerate().map(|(index, _)| self.panel_tab_json(PanelTab::Terminal(index), cx)).collect()
    }

    pub fn list_terminals(&self, cx: &App) -> Value {
        let tabs: Vec<_> = self.tab_identities(cx).iter().map(|tab| self.panel_tab_json(tab.target, cx)).collect();
        let active = tabs.iter().find(|tab| tab["selected"] == true).map(|tab| tab["id"].clone());
        json!({ "visible": self.show_terminal, "active_tab": active, "tabs": tabs })
    }

    pub fn terminal_output(&self, which: Option<&Value>, tail: usize, cx: &App) -> anyhow::Result<Value> {
        let target = self.resolve_panel_tab(which, cx)?;
        let mut result = self.panel_tab_json(target, cx);
        let lines = match target {
            PanelTab::Terminal(index) => self.terminals[index].view.read(cx).text_lines(),
            PanelTab::Debug => {
                let debug = self.debug_panel.read(cx);
                result["debug"] = debug.snapshot();
                debug.text_lines()
            }
        };
        let (total, text) = output_tail(lines, tail);
        result["total_lines"] = json!(total);
        result["text"] = json!(text);
        Ok(result)
    }

    pub fn select_terminal(&mut self, which: &Value, section: Option<&str>, window: &mut Window, cx: &mut Context<Self>) -> anyhow::Result<Value> {
        let target = self.resolve_panel_tab(Some(which), cx)?;
        match target {
            PanelTab::Debug => {
                if let Some(section) = section {
                    self.debug_panel.update(cx, |panel, cx| panel.select_section(section, cx))?;
                }
                self.show_debug_tab(cx);
                self.focus.focus(window, cx);
            }
            PanelTab::Terminal(index) => {
                anyhow::ensure!(section.is_none(), "section is only available for the Debug tab");
                self.terminals.activate(index);
                self.debug_tab_active = false;
                self.show_terminal = true;
                self.focus_terminal(window, cx);
            }
        }
        cx.notify();
        Ok(self.panel_tab_json(target, cx))
    }

    pub fn open_terminal(&mut self, title: Option<&str>, cwd: Option<&Path>, select: bool, cx: &mut Context<Self>) -> anyhow::Result<Value> {
        let base = self.project.as_ref().map(|project| project.dir().to_path_buf()).or_else(dirs::home_dir).unwrap_or_else(|| PathBuf::from("."));
        let cwd = cwd.map(|cwd| base.join(cwd)).unwrap_or(base);
        let cwd = paths::canonical(&cwd).filter(|path| path.is_dir()).ok_or_else(|| anyhow::anyhow!("No terminal working directory: {}", cwd.display()))?;
        let title = if let Some(title) = title {
            validate_title(title)?;
            title.to_string()
        } else {
            self.next_shell_title(cx)
        };
        let (previous, debug, visible) = (self.terminals.active_index(), self.debug_tab_active, self.show_terminal);
        let view = self.add_terminal(TerminalKind::Shell, &title, None, cwd, cx).ok_or_else(|| anyhow::anyhow!(self.status.to_string()))?;
        let index = self.terminals.position(|tab| tab.view == view).ok_or_else(|| anyhow::anyhow!("The terminal closed before it was listed"))?;
        if !select {
            if let Some(previous) = previous {
                self.terminals.activate(previous);
            }
            self.debug_tab_active = debug;
            self.show_terminal = visible;
        }
        Ok(self.panel_tab_json(PanelTab::Terminal(index), cx))
    }

    pub(super) fn next_shell_title(&self, cx: &App) -> String {
        let base = if cfg!(windows) { "PowerShell" } else { "Terminal" };
        for suffix in 1.. {
            let title = if suffix == 1 { base.to_string() } else { format!("{base} {suffix}") };
            if !self.terminals.iter().any(|tab| tab.view.read(cx).title.eq_ignore_ascii_case(&title)) {
                return title;
            }
        }
        unreachable!()
    }

    pub fn close_terminal_named(&mut self, which: &Value, cx: &mut Context<Self>) -> anyhow::Result<Value> {
        let target = self.resolve_panel_tab(Some(which), cx)?;
        let PanelTab::Terminal(index) = target else {
            anyhow::bail!("The Debug tab is not a terminal; use stop to end the debugging session");
        };
        let closed = self.panel_tab_json(target, cx);
        self.close_terminal(index, cx);
        Ok(json!({ "closed": closed, "bottom_panel": self.list_terminals(cx) }))
    }

    pub fn rename_terminal(&mut self, which: &Value, title: &str, cx: &mut Context<Self>) -> anyhow::Result<Value> {
        validate_title(title)?;
        let target = self.resolve_panel_tab(Some(which), cx)?;
        let PanelTab::Terminal(index) = target else {
            anyhow::bail!("The Debug tab has a fixed title");
        };
        self.terminals[index].view.update(cx, |view, cx| {
            view.title = title.to_string().into();
            cx.notify();
        });
        cx.notify();
        Ok(self.panel_tab_json(target, cx))
    }

    pub fn terminal_input(&mut self, which: &Value, text: &str, command: bool, press_enter: bool, cx: &mut Context<Self>) -> anyhow::Result<Value> {
        let target = self.resolve_panel_tab(Some(which), cx)?;
        let PanelTab::Terminal(index) = target else {
            anyhow::bail!("The Debug tab cannot receive terminal input; use the debugger tools");
        };
        let length = self.terminals[index].view.update(cx, |view, cx| {
            let result = if command { view.execute_command(text) } else { view.send_input(text, press_enter) };
            cx.notify();
            result
        })?;
        let mut result = self.panel_tab_json(target, cx);
        result["submitted"] = json!(true);
        result["bytes_written"] = json!(length);
        Ok(result)
    }

    pub fn set_bottom_panel_visible(&mut self, visible: bool, cx: &mut Context<Self>) -> Value {
        self.show_terminal = visible;
        cx.notify();
        self.list_terminals(cx)
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::{PanelTab, TabIdentity, output_tail, resolve_tab, validate_title};

    fn tab(index: usize, id: &str, title: &str) -> TabIdentity {
        TabIdentity { target: PanelTab::Terminal(index), id: id.into(), title: title.into() }
    }

    #[test]
    fn stable_ids_survive_tab_removal_and_ambiguous_titles_are_rejected() {
        let before = [tab(0, "terminal:one", "Shell"), tab(1, "terminal:two", "Shell")];
        assert!(resolve_tab(Some(&json!("Shell")), None, &before).is_err());
        assert_eq!(resolve_tab(Some(&json!("terminal:two")), None, &before).unwrap(), PanelTab::Terminal(1));
        let after = [tab(0, "terminal:two", "Shell")];
        assert_eq!(resolve_tab(Some(&json!("terminal:two")), None, &after).unwrap(), PanelTab::Terminal(0));
        assert!(resolve_tab(Some(&json!("terminal:one")), None, &after).is_err());
        let misleading_title = [tab(0, "terminal:three", "terminal:one")];
        assert!(resolve_tab(Some(&json!("terminal:one")), None, &misleading_title).is_err());
    }

    #[test]
    fn reads_the_actual_selected_panel_and_preserves_legacy_terminal_indexes() {
        let tabs = [TabIdentity { target: PanelTab::Debug, id: "panel:debug".into(), title: "Debug".into() }, tab(0, "terminal:one", "Build")];
        assert_eq!(resolve_tab(None, Some(PanelTab::Debug), &tabs).unwrap(), PanelTab::Debug);
        assert_eq!(resolve_tab(Some(&json!(0)), Some(PanelTab::Debug), &tabs).unwrap(), PanelTab::Terminal(0));
        assert_eq!(resolve_tab(Some(&json!("build")), None, &tabs).unwrap(), PanelTab::Terminal(0));
        assert!(resolve_tab(Some(&json!(-1)), None, &tabs).is_err());
        assert!(resolve_tab(Some(&json!(1.5)), None, &tabs).is_err());
        assert!(resolve_tab(None, None, &[]).is_err());
    }

    #[test]
    fn output_reading_returns_the_requested_tail_and_full_line_count() {
        let lines = vec!["first".into(), "second".into(), "third".into(), "  ".into()];
        assert_eq!(output_tail(lines.clone(), 2), (3, "second\nthird".into()));
        assert_eq!(output_tail(lines, 0), (3, "first\nsecond\nthird".into()));
    }

    #[test]
    fn tab_titles_cannot_inject_multiline_or_terminal_control_text() {
        assert!(validate_title("Build logs").is_ok());
        for title in ["", "  ", "Build\nlogs", "\x1b[31mBuild"] {
            assert!(validate_title(title).is_err());
        }
    }
}
