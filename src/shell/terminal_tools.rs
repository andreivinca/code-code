//! MCP access to the existing terminal processes and bottom-panel tabs.

use std::path::Path;

use gpui_kit::*;
use serde_json::{Value, json};

use super::Shell;
use super::tools::ToolResult;
use crate::mcp::{Tool, ToolArgs};
use crate::paths;

fn terminal(args: &ToolArgs) -> anyhow::Result<&Value> {
    args.value("terminal").filter(|value| !value.is_null()).ok_or_else(|| anyhow::anyhow!("`terminal` is required; use an id from list_terminals"))
}

impl Shell {
    pub(super) fn terminal_tool(&mut self, tool: Tool, args: &ToolArgs, window: &mut Window, cx: &mut Context<Self>) -> anyhow::Result<ToolResult> {
        let index = self.project_index(args.text("project"))?;
        let workspace = self.loaded_workspace(index, window, cx)?;
        let mut result = match tool {
            Tool::ListTerminals => workspace.read(cx).list_terminals(cx),
            Tool::OpenTerminal => {
                let select = args.boolean("select", true)?;
                let title = args.string("title")?;
                let cwd = args.string("cwd")?.map(|path| paths::normalize(Path::new(path)));
                let command = args.string("command")?;
                anyhow::ensure!(command.is_none_or(|command| !command.trim().is_empty()), "The command cannot be empty");
                let mut opened = workspace.update(cx, |workspace, cx| workspace.open_terminal(title, cwd.as_deref(), select, cx))?;
                let id = opened["id"].clone();
                if let Some(command) = command {
                    opened = workspace.update(cx, |workspace, cx| workspace.terminal_input(&id, command, true, true, cx))?;
                }
                if select {
                    self.activate(index, window, cx);
                    workspace.update(cx, |workspace, cx| workspace.select_terminal(&id, None, window, cx))?;
                }
                opened
            }
            Tool::SelectTerminal => {
                let which = terminal(args)?;
                let section = args.string("section")?;
                let selected = workspace.update(cx, |workspace, cx| workspace.select_terminal(which, section, window, cx))?;
                self.activate(index, window, cx);
                workspace.update(cx, |workspace, cx| workspace.select_terminal(&selected["id"], None, window, cx))?
            }
            Tool::CloseTerminal => workspace.update(cx, |workspace, cx| workspace.close_terminal_named(terminal(args)?, cx))?,
            Tool::RenameTerminal => {
                let title = args.required_text("title")?;
                workspace.update(cx, |workspace, cx| workspace.rename_terminal(terminal(args)?, title, cx))?
            }
            Tool::ExecuteTerminalCommand => {
                let command = args.required_text("command")?;
                workspace.update(cx, |workspace, cx| workspace.terminal_input(terminal(args)?, command, true, true, cx))?
            }
            Tool::SendTerminalInput => {
                let text = args.string("text")?.unwrap_or_default();
                let press_enter = args.boolean("press_enter", false)?;
                workspace.update(cx, |workspace, cx| workspace.terminal_input(terminal(args)?, text, false, press_enter, cx))?
            }
            Tool::SetBottomPanelVisibility => {
                let visible = args.required_boolean("visible")?;
                workspace.update(cx, |workspace, cx| workspace.set_bottom_panel_visible(visible, cx))
            }
            _ => anyhow::bail!("Not a terminal tool: {}", tool.name()),
        };
        result["project"] = json!(self.projects[index].path);
        Ok(ToolResult::Done(result))
    }
}
