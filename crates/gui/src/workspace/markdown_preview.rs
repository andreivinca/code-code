//! A Markdown file's tab: a header with a Source / Preview switch over the file,
//! which shows rendered (the default) or in the editor. The engine keeps which one
//! each tab shows ([`Command::SetFileView`]), so every window follows it. An SVG
//! file's tab has the same switch over its picture (see `image_tab`).
//!
//! A link in the rendered text opens in the browser when it is a web or mail
//! link, and in a tab when it names a file, from the Markdown file's folder.

use std::path::{Path, PathBuf};

use code_code_core::events::DocumentId;
use code_code_core::workspace::{Command, FileView};
use gpui_kit::assets::IconName as AssetIcon;
use gpui_kit::component::button::ButtonGroup;
use gpui_kit::component::text::{TextView, TextViewState};
use gpui_kit::*;

use super::WorkspaceView;
use crate::ui::{buttons, panel_header};

impl WorkspaceView {
    /// The header of document `id`'s tab, a file that can be shown rendered (Markdown,
    /// SVG), showing it as `shown`.
    pub(super) fn render_file_view_header(&self, id: DocumentId, shown: FileView, cx: &mut Context<Self>) -> AnyElement {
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
    pub(super) fn render_markdown_preview(&self, path: &Path, preview: &Entity<TextViewState>, cx: &mut Context<Self>) -> AnyElement {
        let folder = path.parent().map(Path::to_path_buf).unwrap_or_default();
        let weak = cx.weak_entity();
        div()
            .flex_1()
            .min_h_0()
            .child(
                TextView::new(preview)
                    .scrollable(true)
                    .selectable(true)
                    .size_full()
                    .px_6()
                    .py_4()
                    .on_link_click(move |url, _, window, cx| match link_target(url, &folder) {
                        LinkTarget::Outside => cx.open_url(url),
                        LinkTarget::File(path) => {
                            let _ = weak.update(cx, |this, cx| this.open_file(path, window, cx));
                        }
                        LinkTarget::Nowhere => {}
                    }),
            )
            .into_any_element()
    }
}

/// Where a link of a Markdown file leads.
#[derive(Debug, PartialEq)]
enum LinkTarget {
    /// A web or mail link, for the browser or the mail app.
    Outside,
    /// A file, to open in a tab.
    File(PathBuf),
    /// Nothing to open: a link within the text, or one for another app,
    /// which is never handed to the system (a repository's file may hold anything).
    Nowhere,
}

/// Where the link `url` of a Markdown file in `folder` leads.
fn link_target(url: &str, folder: &Path) -> LinkTarget {
    let lower = url.trim_start().to_ascii_lowercase();
    if ["https://", "http://", "mailto:"].iter().any(|scheme| lower.starts_with(scheme)) {
        return LinkTarget::Outside;
    }
    let path = url.split('#').next().unwrap_or_default();
    if path.is_empty() || path.contains(':') {
        return LinkTarget::Nowhere;
    }
    LinkTarget::File(folder.join(path))
}

#[cfg(test)]
mod tests {
    use std::path::{Path, PathBuf};

    use super::{LinkTarget, link_target};

    #[test]
    fn web_and_mail_links_leave_the_app() {
        let folder = Path::new("/repo/docs");
        assert_eq!(link_target("https://example.com/a", folder), LinkTarget::Outside);
        assert_eq!(link_target("HTTP://example.com", folder), LinkTarget::Outside);
        assert_eq!(link_target("mailto:someone@example.com", folder), LinkTarget::Outside);
    }

    #[test]
    fn a_file_link_opens_from_the_markdown_file_s_folder() {
        let folder = Path::new("/repo/docs");
        assert_eq!(link_target("guide.md", folder), LinkTarget::File(PathBuf::from("/repo/docs/guide.md")));
        assert_eq!(link_target("../src/main.rs#L4", folder), LinkTarget::File(PathBuf::from("/repo/docs/../src/main.rs")));
        assert_eq!(link_target("/etc/hosts", folder), LinkTarget::File(PathBuf::from("/etc/hosts")));
    }

    #[test]
    fn anchors_and_other_schemes_go_nowhere() {
        let folder = Path::new("/repo/docs");
        assert_eq!(link_target("#usage", folder), LinkTarget::Nowhere);
        assert_eq!(link_target("file:///bin/sh", folder), LinkTarget::Nowhere);
        assert_eq!(link_target("vscode://open", folder), LinkTarget::Nowhere);
    }
}
