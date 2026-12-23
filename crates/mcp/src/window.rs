//! The tools of the windows attached to the engine: what each shows of its layout, for agents
//! to show the user what is happening, and opening a web page in the browser. They are listed
//! whether a window is attached or not, as an agent asks for the tools once, and run in the
//! window used last that has them; the server lists them as UI tools.

use code_code_core::Ide;
use code_code_core::events::FrontendId;
use code_code_core::ide::{AttachedWindow, ProjectRef};
use code_code_core::runtime::Model;
use serde_json::{Value, json};

use crate::{ToolArgs, layout};

/// The tool that shows an HTML file in the browser of the computer the window runs on.
pub const OPEN_IN_BROWSER: &str = "open_in_browser";

/// What `tools/list` says of each tool a window can have: its name, title, description and
/// input schema.
pub(crate) fn definitions() -> Vec<Value> {
    let mut definitions = layout::definitions();
    definitions.push(json!({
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
    }));
    definitions
}

/// Run the tool `name` with `args` in the window used last that has it.
pub(crate) async fn call(ide: &Model<Ide>, name: &str, args: &ToolArgs) -> anyhow::Result<Value> {
    let attached = ide.read().window_with(name).cloned();
    let AttachedWindow { window, .. } = attached.ok_or_else(|| anyhow::anyhow!("No window with {name} shows code-code now"))?;
    window.call(name.to_string(), args.all().clone()).await
}

/// Show `project`, in the workspace its thread `thread` works in when one is given, in the
/// window used last: who that window is to the project's workspaces. `None` when no window
/// is attached.
pub(crate) async fn show(ide: &Model<Ide>, project: ProjectRef, thread: Option<String>) -> anyhow::Result<Option<FrontendId>> {
    let in_front = ide.read().window_in_front().cloned();
    let Some(AttachedWindow { frontend, window }) = in_front else {
        return Ok(None);
    };
    window.show(project, thread).await?;
    Ok(Some(frontend))
}

/// Show the project of this machine at index `ix` of `ide`'s list in the window used last,
/// if one is attached.
pub(crate) async fn show_listed(ide: &Model<Ide>, ix: usize) -> anyhow::Result<()> {
    let project = ide.read().projects()[ix].reference();
    show(ide, project, None).await.map(drop)
}
