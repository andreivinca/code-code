//! This window's MCP tools: its layout as agents change it, to show the user what is
//! happening. Which panels show, the tab of the right panel and how the Projects and
//! Changes panels list things are the window's own; the server lists them as UI tools.

use code_code_core::Ide;
use code_code_core::runtime::WeakModel;
use code_code_core::state::{ChangesLayout, ProjectsFilter, RightPanelTab};
use code_code_mcp::{ToolArgs, WindowTools};
use serde_json::{Value, json};

const SET_LEAD_PANEL_VISIBILITY: &str = "set_lead_panel_visibility";
const SET_PROJECTS_PANEL_VISIBILITY: &str = "set_projects_panel_visibility";
const SET_RIGHT_PANEL_VISIBILITY: &str = "set_right_panel_visibility";
const SELECT_RIGHT_PANEL_TAB: &str = "select_right_panel_tab";
const SET_CHANGES_LAYOUT: &str = "set_changes_layout";
const SET_PROJECTS_VIEW: &str = "set_projects_view";

/// The desktop window's tools, which change the layout the engine remembers for it.
pub(super) struct DesktopWindowTools {
    ide: WeakModel<Ide>,
}

impl DesktopWindowTools {
    pub(super) fn new(ide: WeakModel<Ide>) -> Self {
        Self { ide }
    }
}

impl WindowTools for DesktopWindowTools {
    fn definitions(&self) -> Vec<Value> {
        let visible = json!({ "type": "object", "properties": { "visible": { "type": "boolean" } }, "required": ["visible"] });
        let annotations = json!({ "destructiveHint": false, "idempotentHint": true, "openWorldHint": false });
        vec![
            json!({
                "name": SET_LEAD_PANEL_VISIBILITY,
                "title": "Show or hide the Lead panel",
                "description": "Show or hide the window's Lead panel, the Lead's terminal on the far left, as View: Toggle Lead does. Its shell goes on running. Remembered. Returns whether it is shown.",
                "inputSchema": visible,
                "annotations": annotations,
            }),
            json!({
                "name": SET_PROJECTS_PANEL_VISIBILITY,
                "title": "Show or hide the Projects panel",
                "description": "Show or hide the window's Projects panel, the list of projects on the left, as View: Toggle Projects does. Remembered. Returns whether it is shown.",
                "inputSchema": visible,
                "annotations": annotations,
            }),
            json!({
                "name": SET_RIGHT_PANEL_VISIBILITY,
                "title": "Show or hide the right panel",
                "description": "Show or hide the window's right panel (Solution Explorer, Search, Changes), as the toggle at the right end of the status bar does. Remembered. Returns whether it is shown.",
                "inputSchema": visible,
                "annotations": annotations,
            }),
            json!({
                "name": SELECT_RIGHT_PANEL_TAB,
                "title": "Select the right panel's tab",
                "description": "Show the Solution Explorer, Search or Changes (in a git repository) in the window's right panel, showing the panel too, as clicking the tab does. Remembered. Returns the tab.",
                "inputSchema": {
                    "type": "object",
                    "properties": { "tab": { "type": "string", "enum": ["explorer", "search", "changes"] } },
                    "required": ["tab"],
                },
                "annotations": annotations,
            }),
            json!({
                "name": SET_CHANGES_LAYOUT,
                "title": "Lay out the Changes panel",
                "description": "Show the changed files in the window's Changes panel as a tree of their folders, or as a list with each file's folder beside its name, as the List / Tree switcher in the panel does. Remembered. Returns the layout.",
                "inputSchema": {
                    "type": "object",
                    "properties": { "layout": { "type": "string", "enum": ["tree", "list"] } },
                    "required": ["layout"],
                },
                "annotations": annotations,
            }),
            json!({
                "name": SET_PROJECTS_VIEW,
                "title": "Set the Projects panel's view",
                "description": "Choose what the window's Projects panel shows, as its search box, filter menu and Group by Machine button do: the projects of one machine (another machine's shows its Lead in the Lead panel too, connecting to it) or all of them, grouped by machine or not, narrowed to those with some text in their name, path, branch or machine. What is not given stays as it is. The filter and the grouping are remembered; the search is not. Returns the view and the projects it shows.",
                "inputSchema": {
                    "type": "object",
                    "properties": {
                        "filter": { "type": "string", "description": "all, this_machine, or a machine added (its host, as list_machines gives it)." },
                        "grouped": { "type": "boolean", "description": "Group the projects by the machine they run on." },
                        "search": { "type": "string", "description": "Text the shown projects have; empty for all." },
                    },
                    "required": [],
                },
                "annotations": annotations,
            }),
        ]
    }

    fn call(&self, name: &str, args: &ToolArgs) -> anyhow::Result<Value> {
        let ide = self.ide.upgrade().ok_or_else(|| anyhow::anyhow!("code-code is closing"))?;
        match name {
            SET_LEAD_PANEL_VISIBILITY => {
                let visible = args.required_boolean("visible")?;
                ide.update(|ide| ide.set_lead_panel_visible(visible));
                Ok(json!({ "visible": ide.read().lead_panel_visible() }))
            }
            SET_PROJECTS_PANEL_VISIBILITY => {
                let visible = args.required_boolean("visible")?;
                ide.update(|ide| ide.set_projects_panel_visible(visible));
                Ok(json!({ "visible": ide.read().projects_panel_visible() }))
            }
            SET_RIGHT_PANEL_VISIBILITY => {
                let visible = args.required_boolean("visible")?;
                ide.update(|ide| ide.set_right_panel_visible(visible));
                Ok(json!({ "visible": ide.read().right_panel_visible() }))
            }
            SELECT_RIGHT_PANEL_TAB => {
                let tab = match args.required_text("tab")?.trim() {
                    "explorer" => RightPanelTab::Explorer,
                    "search" => RightPanelTab::Search,
                    "changes" => RightPanelTab::Changes,
                    other => anyhow::bail!("Unknown tab {other}; use explorer, search or changes"),
                };
                ide.update(|ide| ide.set_right_panel_tab(tab));
                Ok(json!({ "tab": ide.read().right_panel_tab() }))
            }
            SET_CHANGES_LAYOUT => {
                let layout = match args.required_text("layout")?.trim() {
                    "tree" => ChangesLayout::Tree,
                    "list" => ChangesLayout::List,
                    other => anyhow::bail!("Unknown layout {other}; use tree or list"),
                };
                ide.update(|ide| ide.set_changes_layout(layout));
                Ok(json!({ "layout": ide.read().changes_layout() }))
            }
            SET_PROJECTS_VIEW => ide.update(|ide| set_projects_view(ide, args)),
            _ => anyhow::bail!("The window has no tool {name}"),
        }
    }
}

/// Show in the Projects panel what `args` asks for; returns the view and the projects it shows.
fn set_projects_view(ide: &mut Ide, args: &ToolArgs) -> anyhow::Result<Value> {
    let mut view = ide.projects_view();
    if let Some(filter) = args.string("filter")? {
        view.filter = match filter.trim() {
            "all" => None,
            "this_machine" => Some(ProjectsFilter::ThisMachine),
            machine => {
                anyhow::ensure!(ide.machine(machine).is_some(), "No machine {machine} is added; use all, this_machine or a host of list_machines");
                Some(ProjectsFilter::Machine(machine.to_string()))
            }
        };
    }
    if args.value("grouped").is_some() {
        view.grouped = args.boolean("grouped", view.grouped)?;
    }
    if let Some(search) = args.string("search")? {
        view.search = search.to_string();
    }
    ide.set_projects_view(view.clone());
    let shown: Vec<_> = ide
        .projects()
        .iter()
        .filter(|p| view.shows(p.name(), p.path(), p.detail(), p.remote().map(|remote| remote.location()).as_deref()))
        .map(|p| json!({ "name": p.name(), "path": p.path(), "host": p.remote().map(|remote| remote.location()) }))
        .collect();
    let filter = match &view.filter {
        None => "all".to_string(),
        Some(ProjectsFilter::ThisMachine) => "this_machine".to_string(),
        Some(ProjectsFilter::Machine(machine)) => machine.clone(),
    };
    Ok(json!({ "filter": filter, "grouped": view.grouped, "search": view.search, "shown": shown }))
}
