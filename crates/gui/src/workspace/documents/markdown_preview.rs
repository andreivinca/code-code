//! A Markdown file's tab: a header with a Source / Preview switch over the file,
//! which shows rendered (the default) or in the editor. The engine keeps which one
//! each tab shows ([`Command::SetFileView`]), so every window follows it. An SVG
//! file's tab has the same switch over its picture (see `image_tab`).
//!
//! A link in the rendered text opens in the browser when it is a web or mail
//! link, and in a tab when it names a file, from the Markdown file's folder.

use std::path::{Path, PathBuf};

use code_code_core::{document, runtime};
use code_code_core::handle::WorkspaceHandle;
use code_code_core::events::DocumentId;
use code_code_core::workspace::{Command, FileView, WorkspaceState as _};
use code_code_document_ui::markdown;
use code_code_remote_protocol::files;
use code_code_touch_kit::file_image;
use gpui_kit::assets::IconName as AssetIcon;
use gpui_kit::component::button::ButtonGroup;
use gpui_kit::component::text::TextViewState;
use gpui_kit::*;

use crate::workspace::WorkspaceView;
use crate::ui::{buttons, panel_header};

impl WorkspaceView {
    /// The header of document `id`'s tab, a file that can be shown rendered (Markdown,
    /// SVG), showing it as `shown`.
    pub(in crate::workspace) fn render_file_view_header(&self, id: DocumentId, shown: FileView, cx: &mut Context<Self>) -> AnyElement {
        let source = shown == FileView::Source;
        let switch = ButtonGroup::new("markdown-view")
            .child(buttons::switch_button("markdown-source", AssetIcon::CodeXml, "Source", source, cx))
            .child(buttons::switch_button("markdown-preview", AssetIcon::Eye, "Preview", !source, cx))
            .on_click(cx.listener(move |this, clicked: &Vec<usize>, window, cx| {
                let view = if clicked.contains(&0) {
                    FileView::Source
                } else {
                    FileView::Preview
                };
                this.send(Command::SetFileView { id, view }, window, cx);
            }));
        panel_header::header(cx).px_1().gap_1().child(switch).into_any_element()
    }

    /// The rendered text of the Markdown file `path`.
    pub(in crate::workspace) fn render_markdown_preview(&self, path: &Path, preview: &Entity<TextViewState>, cx: &mut Context<Self>) -> AnyElement {
        let text = markdown::render(path, preview, cx).px_6().py_4();
        div().flex_1().min_h_0().child(text).into_any_element()
    }
}

impl markdown::Host for WorkspaceView {
    fn open_link(&mut self, path: PathBuf, window: &mut Window, cx: &mut Context<Self>) {
        self.open_file(path, window, cx);
    }

    fn read_picture(&self, path: PathBuf, _: &App) -> impl Future<Output = anyhow::Result<Image>> + Send + 'static + use<> {
        match &self.model {
            WorkspaceHandle::Local { workspace, .. } => {
                let open_svg = if document::is_svg(&path) {
                    workspace.read().docs().iter().find(|doc| doc.is_file(&path)).and_then(|doc| doc.text()).map(str::to_owned)
                } else {
                    None
                };
                runtime::background(move || {
                    let bytes = match open_svg {
                        Some(text) => text.into_bytes(),
                        None if document::is_svg(&path) => document::load(&path)?.0.into_bytes(),
                        None => document::read_image(&path)?,
                    };
                    file_image(&path, bytes)
                })
            }
            WorkspaceHandle::Remote(remote) => {
                let remote = remote.clone();
                let project = remote.state().project_info().map(|project| project.path.clone());
                runtime::spawn(async move {
                    let bytes = files::inline_image(&path.to_string_lossy(), |mut args| {
                        if let Some(project) = &project {
                            args["project"] = serde_json::json!(project);
                        }
                        remote.call_tool("read_file".into(), args)
                    }).await?;
                    file_image(&path, bytes)
                })
            }
        }
    }
}
