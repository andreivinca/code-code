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
const CLOSE_CHAT_THREAD: &str = "close_chat_thread";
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
                "description": "Show a project with its chat with coding agents in the window's Chat panel, right of the Projects panel, on its list of threads or at `thread`; or hide the panel. The panel always shows the chat of the project shown, so switching projects switches chats; with `thread`, the project goes on to show the workspace that thread works in (its own worktree, when it has one) beside it once that is found, which the call does not wait for. Use it only when the user wants to see a thread you started with send_chat_message: it changes what they see. The chat's work goes through list_chat_threads, send_chat_message, get_chat_thread and stop_chat, whether it shows or not. Remembered. Returns the project whose chat shows, or null, and the thread asked for, as `opening`.",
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
                "name": CLOSE_CHAT_THREAD,
                "title": "Close a chat thread",
                "description": "Close a thread of a project's chat in the window's Chat panel, as its × in the title bar's active threads menu does: it stops being active until reopened; its agent, its workspace and its files stay as they are. A thread becomes active when it shows in the panel (show_chat with `thread`) or starts working; one idle for a day closes by itself. Returns the chat's active threads left.",
                "inputSchema": {
                    "type": "object",
                    "properties": {
                        "project": { "type": "string", "description": "A project name, git branch or path, as list_projects gives it." },
                        "thread": { "type": "string", "description": "The thread_id of an active thread of that project's chat." },
                    },
                    "required": ["project", "thread"],
                },
                "annotations": { "destructiveHint": false, "idempotentHint": false, "openWorldHint": false },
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

    fn call<'a>(&'a self, name: &'a str, args: &'a ToolArgs) -> std::pin::Pin<Box<dyn Future<Output = anyhow::Result<Value>> + 'a>> {
        Box::pin(self.run(name, args))
    }
}

impl DesktopWindowTools {
    async fn run(&self, name: &str, args: &ToolArgs) -> anyhow::Result<Value> {
        let ide = self.ide.upgrade().ok_or_else(|| anyhow::anyhow!("code-code is closing"))?;
        match name {
            SET_LEAD_PANEL_VISIBILITY => {
                let visible = args.required_boolean("visible")?;
                ide.update(|ide| ide.change_window(|window| window.set_lead_panel_visible(visible)));
                Ok(json!({ "visible": ide.read().window().lead_panel_visible() }))
            }
            SET_PROJECTS_PANEL_VISIBILITY => {
                let visible = args.required_boolean("visible")?;
                ide.update(|ide| ide.change_window(|window| window.set_projects_panel_visible(visible)));
                Ok(json!({ "visible": ide.read().window().projects_panel_visible() }))
            }
            SET_RIGHT_PANEL_VISIBILITY => {
                let visible = args.required_boolean("visible")?;
                ide.update(|ide| ide.change_window(|window| window.set_right_panel_visible(visible)));
                Ok(json!({ "visible": ide.read().window().right_panel_visible() }))
            }
            SET_EDITOR_AREA_VISIBILITY => {
                let visible = args.required_boolean("visible")?;
                ide.update(|ide| ide.change_window(|window| window.set_editor_area_visible(visible)));
                Ok(json!({ "visible": ide.read().window().editor_area_visible() }))
            }
            SELECT_RIGHT_PANEL_TAB => {
                let name = args.required_text("tab")?.trim();
                let tab: RightPanelTab = serde_json::from_value(Value::from(name)).map_err(|_| anyhow::anyhow!("Unknown tab {name}; use explorer, search or changes"))?;
                ide.update(|ide| ide.change_window(|window| window.show_right_panel_tab(tab)));
                Ok(json!({ "tab": ide.read().window().right_panel_tab() }))
            }
            SET_CHANGES_LAYOUT => {
                let name = args.required_text("layout")?.trim();
                let layout: ChangesLayout = serde_json::from_value(Value::from(name)).map_err(|_| anyhow::anyhow!("Unknown layout {name}; use tree or list"))?;
                ide.update(|ide| ide.change_window(|window| window.set_changes_layout(layout)));
                Ok(json!({ "layout": ide.read().window().changes_layout }))
            }
            SET_PROJECTS_VIEW => ide.update(|ide| set_projects_view(ide, args)),
            SHOW_CHAT => ide.update(|ide| show_chat(ide, args)),
            CLOSE_CHAT_THREAD => close_chat_thread(&ide, args).await,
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
    let ix = match project {
        Some(project) => ide.find_project(project)?,
        None => ide.project_holding(None, path).or(ide.active()).ok_or_else(|| anyhow::anyhow!("No project is open"))?,
    };
    let workspace = ide.projects()[ix].handle(ide.frontend()).ok_or_else(|| anyhow::anyhow!("{} is not connected", ide.projects()[ix].name()))?;
    web_page::page_to_open(&workspace, path)
}

/// Show the Projects panel as `args` say (narrowed to a search, a machine expanded or
/// collapsed); returns the view and the projects shown.
fn set_projects_view(ide: &mut Ide, args: &ToolArgs) -> anyhow::Result<Value> {
    let mut view = ide.projects_view().clone();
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
/// it names one, or hide it; returns the project whose chat shows, and the thread asked
/// for, whose workspace the project shows once found.
fn show_chat(ide: &mut Ide, args: &ToolArgs) -> anyhow::Result<Value> {
    let ix = match args.string("project")? {
        Some(project) => Some(ide.find_project(project)?),
        None => None,
    };
    let thread = args.string("thread")?.map(str::to_string);
    ide.show_chat(ix, thread.clone())?;
    let shown = ide.chat_shown().map(|ix| ide.projects()[ix].path().to_path_buf());
    Ok(json!({ "project": shown, "opening": thread }))
}

/// Close the thread `args` names of the chat of the project it names; returns the
/// chat's active threads left.
async fn close_chat_thread(ide: &code_code_core::runtime::Model<Ide>, args: &ToolArgs) -> anyhow::Result<Value> {
    use code_code_chat::threads::{self, Chat};
    use code_code_core::kept_chats::ChatOwner;

    let id = args.required_text("thread")?.trim();
    let (project, chat, opening) = {
        let ide = ide.read();
        let ix = ide.find_project(args.required_text("project")?)?;
        let entry = &ide.projects()[ix];
        let project = entry.reference();
        let dir = entry.dir().to_string_lossy().into_owned();
        let elsewhere = ide.chat_threads_elsewhere(project.machine.as_deref(), &dir);
        let chat = Chat { dir, owner: Some(project.path.to_string_lossy().into_owned()), elsewhere };
        let opening = ide.open_chat(project.machine.as_deref());
        (project, chat, opening)
    };
    let machine = project.machine.as_deref();
    let owner = ChatOwner::Project(project.path);
    let local = ide.read().active_chat_threads(machine, &chat.dir, &owner);
    let listed = threads::close(opening.await?, chat.clone(), id.to_owned(), local.iter().any(|t| t.thread == id)).await?;
    let mut left = ide.read().active_chat_threads(machine, &chat.dir, &owner);
    left.retain(|t| t.thread != id);
    ide.update(|ide| ide.set_active_chat_threads(machine, &chat.dir, &owner, left.clone()));
    let active: Vec<_> = listed.as_array().into_iter().flatten().filter_map(|row| {
        let thread = row["thread_id"].as_str()?;
        let kept = left.iter().find(|t| t.thread == thread);
        row["active"].as_bool().unwrap_or(kept.is_some()).then(|| json!({ "thread_id": thread, "unread": kept.is_some_and(|t| t.unread) }))
    }).collect();
    Ok(json!({ "active": active }))
}
