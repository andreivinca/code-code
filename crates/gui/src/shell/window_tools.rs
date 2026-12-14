//! This window's MCP tools: its layout as agents change it, to show the user what is
//! happening. Which panels show, the tab of the right panel, whose chat the Chat panel
//! shows and how the Projects and Changes panels list things are the window's own; the
//! server lists them as UI tools. So does opening a web page in this computer's browser.

use std::path::{Path, PathBuf};

use code_code_core::Ide;
use code_code_core::runtime::WeakModel;
use code_code_core::state::{ChangesLayout, RightPanelTab};
use code_code_mcp::{ToolArgs, WindowTools};
use serde_json::{Value, json};
use smol::channel::Sender;

use crate::workspace::web_page;

const SET_LEAD_PANEL_VISIBILITY: &str = "set_lead_panel_visibility";
const SET_PROJECTS_PANEL_VISIBILITY: &str = "set_projects_panel_visibility";
const SET_RIGHT_PANEL_VISIBILITY: &str = "set_right_panel_visibility";
const SET_EDITOR_AREA_VISIBILITY: &str = "set_editor_area_visibility";
const SELECT_RIGHT_PANEL_TAB: &str = "select_right_panel_tab";
const SET_CHANGES_LAYOUT: &str = "set_changes_layout";
const SET_PROJECTS_VIEW: &str = "set_projects_view";
const SHOW_LEAD: &str = "show_lead";
const SHOW_CHAT: &str = "show_chat";
const OPEN_TERMINAL_THREAD: &str = "open_terminal_thread";
const CLOSE_TERMINAL_THREAD: &str = "close_terminal_thread";
const OPEN_IN_BROWSER: &str = "open_in_browser";

/// The desktop window's tools, which change the layout the engine remembers for it.
pub(super) struct DesktopWindowTools {
    ide: WeakModel<Ide>,
    /// Where the files the browser is to open go, for the window to open them.
    pages: Sender<PathBuf>,
}

impl DesktopWindowTools {
    pub(super) fn new(ide: WeakModel<Ide>, pages: Sender<PathBuf>) -> Self {
        Self { ide, pages }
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
                "description": "Show or hide the window's Lead panel, the Lead's chat on the far left, as View: Toggle Lead does. Its agents go on working. Remembered. Returns whether it is shown.",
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
                "name": SET_EDITOR_AREA_VISIBILITY,
                "title": "Show or hide the editor area",
                "description": "Show or hide the window's editor area (the open files and the terminal panel), as the toggle at the right end of the status bar does; while it is hidden, the left column takes its width. Opening a file shows it again. Remembered. Returns whether it is shown.",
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
                "description": "Choose what the window's Projects panel shows, as its search box and its machine nodes do. The panel is a tree rooted at the machine whose Lead the Lead panel shows (show_lead picks it): its projects, then each machine it added, whose projects and machines show under it once expanded (expanding connects to it). A search shows the projects with the text in their name, path, branch or machine, in every machine of the tree. What is not given stays as it is; nothing is remembered. Returns the search, the machines expanded and the projects shown.",
                "inputSchema": {
                    "type": "object",
                    "properties": {
                        "search": { "type": "string", "description": "Text the shown projects have; empty for all." },
                        "expand": { "type": "string", "description": "A machine to expand (its host, as list_machines gives it)." },
                        "collapse": { "type": "string", "description": "A machine to collapse (its host)." },
                    },
                    "required": [],
                },
                "annotations": annotations,
            }),
            json!({
                "name": SHOW_CHAT,
                "title": "Show a project's chat",
                "description": "Show a project with its chat with coding agents in the window's Chat panel, right of the Projects panel, on its list of threads or at `thread`; or hide the panel. The panel always shows the chat of the project shown, so switching projects switches chats. Use it to show the user a thread you started with send_chat_message. The chat's work goes through list_chat_threads, send_chat_message, get_chat_thread and stop_chat, whether it shows or not. Remembered. Returns the project whose chat shows, or null.",
                "inputSchema": {
                    "type": "object",
                    "properties": {
                        "project": { "type": ["string", "null"], "description": "A project name, git branch or path, as list_projects gives it; null hides the panel." },
                        "thread": { "type": "string", "description": "The thread_id of a thread of that project (send_chat_message and list_chat_threads give them) to open in the panel; without it the panel shows the list of threads." },
                    },
                    "required": ["project"],
                },
                "annotations": annotations,
            }),
            json!({
                "name": OPEN_TERMINAL_THREAD,
                "title": "Open a terminal thread",
                "description": "Add a terminal thread to a project's chat and show it in the window's Chat panel, as the terminal button beside New thread does: a thread that is a shell in the project's folder rather than a conversation, where the user runs an agent's own CLI (claude --remote-control, to go on from the phone). The shell starts once the thread shows and ends with code-code; the thread stays in the chat's list until closed. Returns the thread's id and title.",
                "inputSchema": {
                    "type": "object",
                    "properties": {
                        "project": { "type": "string", "description": "A project name, git branch or path, as list_projects gives it." },
                    },
                    "required": ["project"],
                },
                "annotations": { "destructiveHint": false, "idempotentHint": false, "openWorldHint": false },
            }),
            json!({
                "name": CLOSE_TERMINAL_THREAD,
                "title": "Close a terminal thread",
                "description": "End the shell of a terminal thread and take the thread out of its chat, as the close button in its header does. Returns the id of the thread closed.",
                "inputSchema": {
                    "type": "object",
                    "properties": {
                        "thread": { "type": "string", "description": "The id open_terminal_thread gave." },
                    },
                    "required": ["thread"],
                },
                "annotations": { "destructiveHint": true, "idempotentHint": false, "openWorldHint": false },
            }),
            json!({
                "name": SHOW_LEAD,
                "title": "Show a machine's Lead",
                "description": "Show the Lead of this machine or of a machine added in the window's Lead panel, connecting to it and showing the panel when it is hidden, as the Lead button on a machine's row in the Projects panel does. When the project shown is neither on that machine nor on one reached through it, its first project shows. Remembered. Returns the machine whose Lead shows.",
                "inputSchema": {
                    "type": "object",
                    "properties": {
                        "machine": { "type": "string", "description": "this_machine, or a machine of list_machines (its host; workpc/buildbox for buildbox, added by workpc)." },
                    },
                    "required": ["machine"],
                },
                "annotations": annotations,
            }),
            json!({
                "name": OPEN_IN_BROWSER,
                "title": "Open a web page in the browser",
                "description": "Show an HTML file (.html, .htm) in the default browser of the computer the window runs on, as the Open in Browser button above the file's tab does: a mockup or a report made for the user to look at. A page of this computer opens from where it is; a remote project's page must be open in the editor (open_file), and a copy of its text opens, without the files it links to. Returns the path.",
                "inputSchema": {
                    "type": "object",
                    "properties": {
                        "path": { "type": "string", "description": "Absolute path of the HTML file." },
                        "project": { "type": "string", "description": "A project name, git branch or path, as list_projects gives it; needed for a remote project's page. Without it, the project on this computer holding the file, else the one shown." },
                    },
                    "required": ["path"],
                },
                "annotations": { "destructiveHint": false, "idempotentHint": true, "openWorldHint": false },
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
            SET_EDITOR_AREA_VISIBILITY => {
                let visible = args.required_boolean("visible")?;
                ide.update(|ide| ide.set_editor_area_visible(visible));
                Ok(json!({ "visible": ide.read().editor_area_visible() }))
            }
            SELECT_RIGHT_PANEL_TAB => {
                let name = args.required_text("tab")?.trim();
                let tab: RightPanelTab = serde_json::from_value(Value::from(name)).map_err(|_| anyhow::anyhow!("Unknown tab {name}; use explorer, search or changes"))?;
                ide.update(|ide| ide.set_right_panel_tab(tab));
                Ok(json!({ "tab": ide.read().right_panel_tab() }))
            }
            SET_CHANGES_LAYOUT => {
                let name = args.required_text("layout")?.trim();
                let layout: ChangesLayout = serde_json::from_value(Value::from(name)).map_err(|_| anyhow::anyhow!("Unknown layout {name}; use tree or list"))?;
                ide.update(|ide| ide.set_changes_layout(layout));
                Ok(json!({ "layout": ide.read().changes_layout() }))
            }
            SET_PROJECTS_VIEW => ide.update(|ide| set_projects_view(ide, args)),
            SHOW_CHAT => ide.update(|ide| show_chat(ide, args)),
            OPEN_TERMINAL_THREAD => ide.update(|ide| open_terminal_thread(ide, args)),
            CLOSE_TERMINAL_THREAD => {
                let thread = args.required_text("thread")?;
                ide.update(|ide| ide.close_terminal_thread(thread))?;
                Ok(json!({ "thread": thread }))
            }
            SHOW_LEAD => {
                let machine = args.required_text("machine")?;
                let machine = match machine.trim() {
                    "this_machine" => None,
                    machine => Some(machine),
                };
                ide.update(|ide| ide.show_lead(machine))?;
                let shown = ide.read().lead_machine().map_or_else(|| "this_machine".to_string(), |machine| machine.name());
                Ok(json!({ "machine": shown }))
            }
            OPEN_IN_BROWSER => {
                let path = PathBuf::from(args.required_text("path")?.trim());
                let page = page_to_open(&ide.read(), &path, args.string("project")?)?;
                self.pages.try_send(page).map_err(|_| anyhow::anyhow!("The window is closing"))?;
                Ok(json!({ "path": path }))
            }
            _ => anyhow::bail!("The window has no tool {name}"),
        }
    }
}

/// The file of this computer the browser opens to show the web page at `path`, of the
/// project `project` names, else of the one on this computer holding it, else of the one shown.
fn page_to_open(ide: &Ide, path: &Path, project: Option<&str>) -> anyhow::Result<PathBuf> {
    let ix = ide.project_for_path(path, project)?;
    let workspace = ide.projects()[ix].handle(ide.frontend()).ok_or_else(|| anyhow::anyhow!("{} is not connected", ide.projects()[ix].name()))?;
    web_page::page_to_open(&workspace, path)
}

/// Show the Projects panel as `args` say (narrowed to a search, a machine expanded or
/// collapsed); returns the view and the projects shown.
fn set_projects_view(ide: &mut Ide, args: &ToolArgs) -> anyhow::Result<Value> {
    let mut view = ide.projects_view();
    if let Some(search) = args.string("search")? {
        view.search = search.to_string();
    }
    if let Some(machine) = args.string("expand")? {
        anyhow::ensure!(ide.machine(machine).is_some(), "No machine {machine} is added; use a host of list_machines");
        view.expand(machine);
    }
    if let Some(machine) = args.string("collapse")? {
        view.collapse(machine);
    }
    ide.set_projects_view(view.clone());
    let root = ide.lead_machine().map(|machine| machine.name());
    let shown: Vec<_> = ide
        .projects()
        .iter()
        .filter(|p| view.shows_project(p, root.as_deref()))
        .map(|p| json!({ "name": p.name(), "path": p.path(), "host": p.remote().map(|remote| remote.location()) }))
        .collect();
    Ok(json!({ "search": view.search, "expanded": view.expanded, "shown": shown }))
}

/// Show the chat of the project `args` names in the Chat panel, at its `thread` when
/// it names one, or hide it; returns the project whose chat shows.
fn show_chat(ide: &mut Ide, args: &ToolArgs) -> anyhow::Result<Value> {
    let ix = match args.string("project")? {
        Some(project) => Some(ide.find_project(project)?),
        None => None,
    };
    let thread = args.string("thread")?.map(str::to_string);
    ide.show_chat(ix, thread)?;
    let shown = ide.chat_shown().map(|ix| ide.projects()[ix].path().to_path_buf());
    Ok(json!({ "project": shown }))
}

/// Add a terminal thread to the chat of the project `args` names and show it there;
/// returns the thread.
fn open_terminal_thread(ide: &mut Ide, args: &ToolArgs) -> anyhow::Result<Value> {
    let ix = ide.find_project(args.required_text("project")?)?;
    let (machine, dir) = {
        let project = &ide.projects()[ix];
        (project.remote().map(|remote| remote.location()), project.dir().to_string_lossy().into_owned())
    };
    let thread = ide.add_terminal_thread(machine.as_deref(), &dir);
    ide.show_chat(Some(ix), Some(thread.id.clone()))?;
    Ok(json!({ "thread": thread.id, "title": thread.title }))
}
