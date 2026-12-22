//! A web page's tab: a header with an Open in Browser button over the file's source.
//!
//! The browser is this computer's. A page of this computer opens from where it is, so
//! the files it links to load with it; a remote project's page has no file here, so
//! the editor's text is copied into a temporary folder and that copy opens.

use std::path::{Path, PathBuf};

use code_code_core::document;
use code_code_core::handle::WorkspaceHandle;
use gpui_kit::assets::IconName as AssetIcon;
use gpui_kit::component::Sizable as _;
use gpui_kit::component::button::Button;
use gpui_kit::*;

use crate::workspace::WorkspaceView;
use crate::ui::{buttons, panel_header};

/// The folder of this computer that holds the copies of remote projects' pages.
const COPIES: &str = "code-code-pages";

impl WorkspaceView {
    /// The header of the tab of the web page at `path`.
    pub(in crate::workspace) fn render_web_page_header(&self, path: PathBuf, cx: &mut Context<Self>) -> AnyElement {
        let open = buttons::ghost_button(Button::new("open-in-browser"), cx)
            .icon(AssetIcon::ExternalLink)
            .label("Open in Browser")
            .small()
            .on_click(cx.listener(move |this, _, _, cx| match page_to_open(&this.model, &path) {
                Ok(page) => cx.open_with_system(&page),
                Err(error) => this.report(&error),
            }));
        panel_header::header(cx).px_1().gap_1().child(open).into_any_element()
    }
}

/// The file of this computer the browser opens to show the web page at `path` of
/// `workspace`: the page itself when the project is on this computer, else a copy of
/// its text as the editor has it, which needs the page open in the editor.
pub(crate) fn page_to_open(workspace: &WorkspaceHandle, path: &Path) -> anyhow::Result<PathBuf> {
    anyhow::ensure!(document::is_web_page(path), "{} is not a web page", path.display());
    if workspace.location().is_none() {
        return Ok(path.to_path_buf());
    }
    let text = {
        let workspace = workspace.read();
        let doc = workspace.docs().iter().find(|doc| doc.is_file(path));
        let doc = doc.ok_or_else(|| anyhow::anyhow!("{} is not open in the editor", path.display()))?;
        doc.text().unwrap_or_default().to_string()
    };
    let name = path.file_name().ok_or_else(|| anyhow::anyhow!("{} names no file", path.display()))?;
    let folder = std::env::temp_dir().join(COPIES);
    std::fs::create_dir_all(&folder)?;
    let copy = folder.join(name);
    std::fs::write(&copy, text)?;
    Ok(copy)
}
