//! MCP access to the existing terminal processes and bottom-panel tabs.

use std::path::Path;

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD as BASE64;
use code_code_core::runtime::Model;
use code_code_core::workspace::{PanelTab, TabSelector, Workspace};
use code_code_core::{Ide, paths};
use serde_json::{Value, json};

use super::{Target, resolve};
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
        Some(_) => args.count("tail_lines").ok_or_else(|| anyhow::anyhow!("tail_lines must be a non-negative integer"))?,
    };
    let workspace = workspace.read();
    let tab = workspace.resolve_panel_tab(selector(args.value("terminal"))?)?;
    Ok(reports::terminal_output_json(&workspace, tab, tail))
}

/// The panel a terminal tool acts on: a project's bottom panel, or the Lead's one terminal.
struct Panel {
    /// Whose panel it is.
    target: Target,
    /// The workspace the panel is of.
    workspace: Model<Workspace>,
}

impl Panel {
    /// The panel of the project a call names, or of the Lead.
    fn of(ide: &Model<Ide>, args: &ToolArgs) -> anyhow::Result<Panel> {
        ide.update(|ide| {
            let target = Target::named(ide, args)?;
            Ok(Panel { target, workspace: target.workspace(ide)? })
        })
    }

    /// The panel of the project a call names, for `tool`, which is not for the Lead:
    /// it has one terminal, in its own panel.
    fn of_project(ide: &Model<Ide>, args: &ToolArgs, tool: Tool) -> anyhow::Result<Panel> {
        ide.update(|ide| {
            let target = Target::named(ide, args)?;
            anyhow::ensure!(!matches!(target, Target::Lead), "The Lead has one terminal, in its own panel; {} is for a project's terminals", tool.name());
            Ok(Panel { target, workspace: target.workspace(ide)? })
        })
    }

    /// Show the panel's project, with `tab` selected in the panel. Showing a project gives
    /// the keyboard to its default place, so the tab is selected after that, to have it.
    fn show_with(&self, ide: &Model<Ide>, tab: PanelTab) -> anyhow::Result<()> {
        ide.update(|ide| self.target.show(ide))?;
        self.workspace.update(|w| w.select_panel_tab(tab, None))
    }

    /// Select `tab`, with the Debug tab's `section` when one is named, and show the
    /// panel's project. The tab is selected before the project shows, so that a wrong
    /// `section` fails with nothing shown, and once more after it (see [`Self::show_with`]).
    fn select_and_show(&self, ide: &Model<Ide>, tab: PanelTab, section: Option<&str>) -> anyhow::Result<()> {
        self.workspace.update(|w| w.select_panel_tab(tab, section))?;
        self.show_with(ide, tab)
    }

    /// What a call answers: `result`, then the `project` it acted on.
    fn answer(&self, ide: &Model<Ide>, mut result: Value) -> Value {
        result["project"] = self.target.label(&ide.read());
        result
    }
}

/// Every tab of the bottom panel.
pub(super) fn list_terminals(ide: &Model<Ide>, args: &ToolArgs) -> anyhow::Result<Value> {
    let panel = Panel::of(ide, args)?;
    let listing = reports::bottom_panel_json(&panel.workspace.read());
    Ok(panel.answer(ide, listing))
}

/// Open a shell in a project's bottom panel, and submit a command to it when the call gives one.
pub(super) fn open_terminal(ide: &Model<Ide>, args: &ToolArgs) -> anyhow::Result<Value> {
    let panel = Panel::of_project(ide, args, Tool::OpenTerminal)?;
    let select = args.boolean("select", true)?;
    let title = args.string("title")?;
    let cwd = args.string("cwd")?.map(|path| paths::normalize(Path::new(path)));
    let command = args.string("command")?;
    anyhow::ensure!(command.is_none_or(|command| !command.trim().is_empty()), "The command cannot be empty");
    let tab = PanelTab::Terminal(panel.workspace.update(|w| w.open_terminal(title, cwd.as_deref(), select))?);
    let mut opened = reports::panel_tab_json(&panel.workspace.read(), tab);
    if let Some(command) = command {
        let length = panel.workspace.update(|w| w.execute_terminal_command(tab, command))?;
        opened = submitted(&panel.workspace, tab, length);
    }
    if select {
        panel.show_with(ide, tab)?;
    }
    Ok(panel.answer(ide, opened))
}

/// Show a tab of the bottom panel, and its project.
pub(super) fn select_terminal(ide: &Model<Ide>, args: &ToolArgs) -> anyhow::Result<Value> {
    let panel = Panel::of(ide, args)?;
    let tab = terminal(&panel.workspace.read(), args)?;
    let section = args.string("section")?;
    panel.select_and_show(ide, tab, section)?;
    let selected = reports::panel_tab_json(&panel.workspace.read(), tab);
    Ok(panel.answer(ide, selected))
}

/// Close a tab, as its close button does.
pub(super) fn close_terminal(ide: &Model<Ide>, args: &ToolArgs) -> anyhow::Result<Value> {
    let panel = Panel::of(ide, args)?;
    let tab = terminal(&panel.workspace.read(), args)?;
    let closed = reports::panel_tab_json(&panel.workspace.read(), tab);
    panel.workspace.update(|w| w.close_panel_tab(tab))?;
    let result = json!({ "closed": closed, "bottom_panel": reports::bottom_panel_json(&panel.workspace.read()) });
    Ok(panel.answer(ide, result))
}

/// Give a terminal's tab another title.
pub(super) fn rename_terminal(ide: &Model<Ide>, args: &ToolArgs) -> anyhow::Result<Value> {
    let panel = Panel::of(ide, args)?;
    let title = args.required_text("title")?;
    let tab = terminal(&panel.workspace.read(), args)?;
    panel.workspace.update(|w| w.rename_panel_tab(tab, title))?;
    let renamed = reports::panel_tab_json(&panel.workspace.read(), tab);
    Ok(panel.answer(ide, renamed))
}

/// Submit a command, followed by Enter, to a terminal.
pub(super) fn execute_terminal_command(ide: &Model<Ide>, args: &ToolArgs) -> anyhow::Result<Value> {
    let panel = Panel::of(ide, args)?;
    let command = args.required_text("command")?;
    let tab = terminal(&panel.workspace.read(), args)?;
    let length = panel.workspace.update(|w| w.execute_terminal_command(tab, command))?;
    Ok(panel.answer(ide, submitted(&panel.workspace, tab, length)))
}

/// Send text to a terminal as typed, followed by Enter when the call says so.
pub(super) fn send_terminal_input(ide: &Model<Ide>, args: &ToolArgs) -> anyhow::Result<Value> {
    let panel = Panel::of(ide, args)?;
    let text = args.string("text")?.unwrap_or_default();
    let press_enter = args.boolean("press_enter", false)?;
    let tab = terminal(&panel.workspace.read(), args)?;
    let length = panel.workspace.update(|w| w.send_terminal_input(tab, text, press_enter))?;
    Ok(panel.answer(ide, submitted(&panel.workspace, tab, length)))
}

/// Paste an image into a terminal: it is saved as a file, whose path is pasted.
pub(super) fn paste_terminal_image(ide: &Model<Ide>, args: &ToolArgs) -> anyhow::Result<Value> {
    let panel = Panel::of(ide, args)?;
    let bytes = BASE64.decode(args.required_text("image_base64")?).map_err(|error| anyhow::anyhow!("`image_base64` is not base64: {error}"))?;
    let extension = args.string("extension")?.unwrap_or("png");
    let tab = terminal(&panel.workspace.read(), args)?;
    let path = panel.workspace.update(|w| w.paste_terminal_image(tab, &bytes, extension))?;
    let mut pasted = reports::panel_tab_json(&panel.workspace.read(), tab);
    pasted["path"] = json!(path);
    Ok(panel.answer(ide, pasted))
}

/// Select whole lines of a terminal's output, copying them when the call says so.
pub(super) fn select_terminal_text(ide: &Model<Ide>, args: &ToolArgs) -> anyhow::Result<Value> {
    let panel = Panel::of(ide, args)?;
    let first = line_number(args, "first_line")?.ok_or_else(|| anyhow::anyhow!("`first_line` is required"))?;
    let last = line_number(args, "last_line")?.unwrap_or(first);
    let copy = args.boolean("copy", false)?;
    let tab = terminal(&panel.workspace.read(), args)?;
    let text = panel.workspace.update(|w| w.select_terminal_lines(tab, first, last, copy))?;
    let mut selected = reports::panel_tab_json(&panel.workspace.read(), tab);
    selected["selection"] = json!(text);
    Ok(panel.answer(ide, selected))
}

/// The text selected in a terminal: the tab shown, when the call names none.
pub(super) fn get_terminal_selection(ide: &Model<Ide>, args: &ToolArgs) -> anyhow::Result<Value> {
    let panel = Panel::of(ide, args)?;
    let workspace = panel.workspace.read();
    let tab = workspace.resolve_panel_tab(selector(args.value("terminal"))?)?;
    let mut selected = reports::panel_tab_json(&workspace, tab);
    selected["selection"] = json!(workspace.terminal_selection(tab)?);
    Ok(panel.answer(ide, selected))
}

/// Move a terminal's tab to another place among its project's terminals.
pub(super) fn move_terminal(ide: &Model<Ide>, args: &ToolArgs) -> anyhow::Result<Value> {
    let panel = Panel::of_project(ide, args, Tool::MoveTerminal)?;
    let tab = terminal(&panel.workspace.read(), args)?;
    let to = args.required_index("to", "terminal index")?;
    panel.workspace.update(|w| w.move_panel_tab(tab, to))?;
    let listing = reports::bottom_panel_json(&panel.workspace.read());
    Ok(panel.answer(ide, listing))
}

/// Show or hide a project's bottom panel.
pub(super) fn set_bottom_panel_visibility(ide: &Model<Ide>, args: &ToolArgs) -> anyhow::Result<Value> {
    let panel = Panel::of_project(ide, args, Tool::SetBottomPanelVisibility)?;
    let visible = args.required_boolean("visible")?;
    panel.workspace.update(|w| w.set_bottom_panel_visible(visible));
    let listing = reports::bottom_panel_json(&panel.workspace.read());
    Ok(panel.answer(ide, listing))
}

/// The 1-based line number argument `key`, when given.
fn line_number(args: &ToolArgs, key: &str) -> anyhow::Result<Option<usize>> {
    match args.value(key) {
        None | Some(Value::Null) => Ok(None),
        Some(_) => args.count(key).filter(|line| *line >= 1).map(Some).ok_or_else(|| anyhow::anyhow!("`{key}` must be a line number from 1")),
    }
}

/// What a call answers that sent `length` bytes to the terminal `tab`.
fn submitted(workspace: &Model<Workspace>, tab: PanelTab, length: usize) -> Value {
    let mut result = reports::panel_tab_json(&workspace.read(), tab);
    result["submitted"] = json!(true);
    result["bytes_written"] = json!(length);
    result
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
