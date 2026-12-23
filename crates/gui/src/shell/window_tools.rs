//! What this machine's own code-code asks of the desktop's window: the layout tools every UI
//! has ([`LayoutWindow`]), and opening a web page in this computer's browser.

use std::path::{Path, PathBuf};

use code_code_core::Ide;
use code_code_core::ide::ProjectRef;
use code_code_core::plugin::remote::Window;
use code_code_core::runtime::{LocalFuture, WeakModel};
use code_code_mcp::{LayoutWindow, OPEN_IN_BROWSER, ToolArgs};
use serde_json::{Value, json};
use smol::channel::Sender;

use crate::workspace;

/// The desktop's window, whose engine remembers its layout.
pub(crate) struct DesktopWindow {
    ide: WeakModel<Ide>,
    layout: LayoutWindow,
    /// Where the files the browser is to open go, for the window to open them.
    pages: Sender<PathBuf>,
}

impl DesktopWindow {
    pub(crate) fn new(ide: WeakModel<Ide>, pages: Sender<PathBuf>) -> Self {
        Self { layout: LayoutWindow::new(ide.clone()), ide, pages }
    }

    fn open_in_browser(&self, args: &ToolArgs) -> anyhow::Result<Value> {
        let ide = self.ide.upgrade().ok_or_else(|| anyhow::anyhow!("code-code is closing"))?;
        let path = PathBuf::from(args.required_text("path")?.trim());
        let page = page_to_open(&ide.read(), &path, args.string("project")?)?;
        self.pages.try_send(page).map_err(|_| anyhow::anyhow!("The window is closing"))?;
        Ok(json!({ "path": path }))
    }
}

impl Window for DesktopWindow {
    fn tools(&self) -> Vec<String> {
        let mut tools = self.layout.tools();
        tools.push(OPEN_IN_BROWSER.to_string());
        tools
    }

    fn call(&self, name: String, args: Value) -> LocalFuture<anyhow::Result<Value>> {
        match name.as_str() {
            OPEN_IN_BROWSER => Box::pin(std::future::ready(self.open_in_browser(&ToolArgs::new(args)))),
            _ => self.layout.call(name, args),
        }
    }

    fn show(&self, project: ProjectRef, thread: Option<String>) -> LocalFuture<anyhow::Result<()>> {
        self.layout.show(project, thread)
    }

    fn open_file(&self, project: ProjectRef, args: Value) -> LocalFuture<anyhow::Result<Value>> {
        self.layout.open_file(project, args)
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
    workspace::page_to_open(&workspace, path)
}
