//! MCP access to the existing terminal processes and bottom-panel tabs.

use std::path::Path;

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD as BASE64;
use code_code_core::runtime::Model;
use code_code_core::workspace::{PanelTab, TabSelector, Workspace};
use code_code_core::{Ide, paths};
use serde_json::{Value, json};

use super::{LEAD, resolve};
use crate::reports;
use crate::{Tool, ToolArgs};

/// How a call names a tab: nothing (the tab shown), a terminal's index, or a tab's id or title.
fn selector(which: Option<&Value>) -> anyhow::Result<TabSelector<'_>> {
    match which {
        None | Some(Value::Null) => Ok(TabSelector::Selected),
        Some(Value::Number(number)) => number
            .as_u64()
            .and_then(|index| usize::try_from(index).ok())
            .map(TabSelector::Index)
            .ok_or_else(|| anyhow::anyhow!("A terminal index must be a non-negative integer")),
        Some(Value::String(query)) => Ok(TabSelector::Name(query)),
        Some(other) => anyhow::bail!("Invalid terminal selector: {other}; use a tab id, title or numeric index"),
    }
}

/// The tab the required `terminal` argument names.
fn terminal(workspace: &Workspace, args: &ToolArgs) -> anyhow::Result<PanelTab> {
    let which = args.value("terminal").filter(|value| !value.is_null()).ok_or_else(|| anyhow::anyhow!("`terminal` is required; use an id from list_terminals"))?;
    workspace.resolve_panel_tab(selector(Some(which))?)
}

pub(super) fn get_terminal_output(ide: &Model<Ide>, args: &ToolArgs) -> anyhow::Result<Value> {
    let workspace = resolve(ide, args)?;
    let tail = match args.value("tail_lines") {
        None => 200,
        Some(value) => value.as_u64().and_then(|tail| usize::try_from(tail).ok())
            .ok_or_else(|| anyhow::anyhow!("tail_lines must be a non-negative integer"))?,
    };
    let workspace = workspace.read();
    let tab = workspace.resolve_panel_tab(selector(args.value("terminal"))?)?;
    Ok(reports::terminal_output(&workspace, tab, tail))
}

pub(super) fn terminal_tool(tool: Tool, ide: &Model<Ide>, args: &ToolArgs) -> anyhow::Result<Value> {
    let (index, workspace) = ide.update(|ide| match args.text("project") {
        Some(LEAD) => {
            let alone = !matches!(tool, Tool::OpenTerminal | Tool::MoveTerminal | Tool::SetBottomPanelVisibility);
            anyhow::ensure!(alone, "The Lead has one terminal, in its own panel; {} is for a project's terminals", tool.name());
            anyhow::Ok((None, ide.lead_workspace()))
        }
        project => {
            let index = ide.project_index(project)?;
            anyhow::Ok((Some(index), ide.loaded_workspace(index)?))
        }
    })?;
    let show_project = |ide: &mut Ide| index.map_or(Ok(()), |index| ide.activate(index));
    let mut result = match tool {
        Tool::ListTerminals => reports::list_terminals(&workspace.read()),
        Tool::OpenTerminal => {
            let select = args.boolean("select", true)?;
            let title = args.string("title")?;
            let cwd = args.string("cwd")?.map(|path| paths::normalize(Path::new(path)));
            let command = args.string("command")?;
            anyhow::ensure!(command.is_none_or(|command| !command.trim().is_empty()), "The command cannot be empty");
            let tab = PanelTab::Terminal(workspace.update(|w| w.open_terminal(title, cwd.as_deref(), select))?);
            let mut opened = reports::panel_tab_json(&workspace.read(), tab);
            if let Some(command) = command {
                opened = submit(&workspace, tab, command, true, true)?;
            }
            if select {
                ide.update(show_project)?;
                workspace.update(|w| w.select_panel_tab(tab, None))?;
            }
            opened
        }
        Tool::SelectTerminal => {
            let tab = terminal(&workspace.read(), args)?;
            let section = args.string("section")?;
            workspace.update(|w| w.select_panel_tab(tab, section))?;
            ide.update(show_project)?;
            workspace.update(|w| w.select_panel_tab(tab, None))?;
            reports::panel_tab_json(&workspace.read(), tab)
        }
        Tool::CloseTerminal => {
            let tab = terminal(&workspace.read(), args)?;
            let closed = reports::panel_tab_json(&workspace.read(), tab);
            workspace.update(|w| w.close_panel_tab(tab))?;
            json!({ "closed": closed, "bottom_panel": reports::list_terminals(&workspace.read()) })
        }
        Tool::RenameTerminal => {
            let title = args.required_text("title")?;
            let tab = terminal(&workspace.read(), args)?;
            workspace.update(|w| w.rename_panel_tab(tab, title))?;
            reports::panel_tab_json(&workspace.read(), tab)
        }
        Tool::ExecuteTerminalCommand => {
            let command = args.required_text("command")?;
            let tab = terminal(&workspace.read(), args)?;
            submit(&workspace, tab, command, true, true)?
        }
        Tool::SendTerminalInput => {
            let text = args.string("text")?.unwrap_or_default();
            let press_enter = args.boolean("press_enter", false)?;
            let tab = terminal(&workspace.read(), args)?;
            submit(&workspace, tab, text, false, press_enter)?
        }
        Tool::PasteTerminalImage => {
            let bytes = BASE64.decode(args.required_text("image_base64")?).map_err(|error| anyhow::anyhow!("`image_base64` is not base64: {error}"))?;
            let extension = args.string("extension")?.unwrap_or("png");
            let tab = terminal(&workspace.read(), args)?;
            let path = workspace.update(|w| w.paste_terminal_image(tab, &bytes, extension))?;
            let mut pasted = reports::panel_tab_json(&workspace.read(), tab);
            pasted["path"] = json!(path);
            pasted
        }
        Tool::SelectTerminalText => {
            let first = line_number(args, "first_line")?.ok_or_else(|| anyhow::anyhow!("`first_line` is required"))?;
            let last = line_number(args, "last_line")?.unwrap_or(first);
            let copy = args.boolean("copy", false)?;
            let tab = terminal(&workspace.read(), args)?;
            let text = workspace.update(|w| w.select_terminal_lines(tab, first, last, copy))?;
            let mut selected = reports::panel_tab_json(&workspace.read(), tab);
            selected["selection"] = json!(text);
            selected
        }
        Tool::GetTerminalSelection => {
            let workspace = workspace.read();
            let tab = workspace.resolve_panel_tab(selector(args.value("terminal"))?)?;
            let mut selected = reports::panel_tab_json(&workspace, tab);
            selected["selection"] = json!(workspace.terminal_selection(tab)?);
            selected
        }
        Tool::MoveTerminal => {
            let tab = terminal(&workspace.read(), args)?;
            let to = args.number("to").and_then(|to| usize::try_from(to).ok()).ok_or_else(|| anyhow::anyhow!("`to` is required: a zero-based terminal index"))?;
            workspace.update(|w| w.move_panel_tab(tab, to))?;
            reports::list_terminals(&workspace.read())
        }
        Tool::SetBottomPanelVisibility => {
            let visible = args.required_boolean("visible")?;
            workspace.update(|w| w.set_bottom_panel_visible(visible));
            reports::list_terminals(&workspace.read())
        }
        _ => anyhow::bail!("Not a terminal tool: {}", tool.name()),
    };
    result["project"] = match index {
        Some(index) => json!(ide.read().projects()[index].path()),
        None => json!(LEAD),
    };
    Ok(result)
}

/// The 1-based line number argument `key`, when given.
fn line_number(args: &ToolArgs, key: &str) -> anyhow::Result<Option<usize>> {
    match args.value(key) {
        None | Some(Value::Null) => Ok(None),
        Some(value) => value
            .as_u64()
            .and_then(|line| usize::try_from(line).ok())
            .filter(|line| *line >= 1)
            .map(Some)
            .ok_or_else(|| anyhow::anyhow!("`{key}` must be a line number from 1")),
    }
}

/// Send `text` to the terminal `tab`, as a command or as raw input.
fn submit(workspace: &Model<Workspace>, tab: PanelTab, text: &str, command: bool, press_enter: bool) -> anyhow::Result<Value> {
    let length = workspace.update(|w| w.terminal_input(tab, text, command, press_enter))?;
    let mut result = reports::panel_tab_json(&workspace.read(), tab);
    result["submitted"] = json!(true);
    result["bytes_written"] = json!(length);
    Ok(result)
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::selector;
    use code_code_core::workspace::TabSelector;

    #[test]
    fn selectors_are_the_shown_tab_an_index_or_a_name() {
        assert!(matches!(selector(None).unwrap(), TabSelector::Selected));
        assert!(matches!(selector(Some(&json!(null))).unwrap(), TabSelector::Selected));
        assert!(matches!(selector(Some(&json!(0))).unwrap(), TabSelector::Index(0)));
        assert!(matches!(selector(Some(&json!("build"))).unwrap(), TabSelector::Name("build")));
        assert!(selector(Some(&json!(-1))).is_err());
        assert!(selector(Some(&json!(1.5))).is_err());
        assert!(selector(Some(&json!(true))).is_err());
    }
}
