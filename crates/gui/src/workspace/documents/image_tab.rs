//! An image file's tab: the picture, centered, made smaller to fit the tab but never
//! larger than it is. Its bytes come from the workspace ([`files::image_bytes`]), which
//! may be on another machine, and come again when the file changes. Double-clicking the
//! picture of a file on this machine opens it in the system's default app.

use std::path::Path;
use std::sync::Arc;

use code_code_core::events::DocumentId;
use code_code_core::handle::WorkspaceHandle;
use code_code_remote_protocol::files;
use code_code_touch_kit::file_image;
use gpui_kit::component::ActiveTheme as _;
use gpui_kit::component::tooltip::Tooltip;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use crate::workspace::WorkspaceView;

/// What an image tab shows.
pub(in crate::workspace) enum Picture {
    /// Its bytes have not come yet.
    Loading,
    Shown(Arc<Image>),
    /// Why it cannot be shown.
    Failed(String),
}

/// Ask the workspace for the bytes of image document `id`, the file `path`, as it was at
/// `revision`, and show them in its tab once they come.
pub(in crate::workspace) fn load(model: &WorkspaceHandle, id: DocumentId, path: &Path, revision: u64, cx: &mut Context<WorkspaceView>) {
    let path = path.to_path_buf();
    let model = model.clone();
    cx.spawn(async move |this, cx| {
        let bytes = files::image_bytes(id, |command| model.send(command)).await;
        let picture = match bytes.and_then(|bytes| file_image(&path, bytes)) {
            Ok(image) => Picture::Shown(Arc::new(image)),
            Err(error) => Picture::Failed(error.to_string()),
        };
        let _ = this.update(cx, |this, cx| {
            if this.editors.show_picture(id, revision, picture) {
                cx.notify();
            }
        });
    })
    .detach();
}

impl WorkspaceView {
    /// The tab of the image file `path`, showing `picture`.
    pub(in crate::workspace) fn render_picture(&self, path: &Path, picture: &Picture, cx: &mut Context<Self>) -> AnyElement {
        let muted = cx.theme().muted_foreground;
        let shown = match picture {
            Picture::Loading => div().into_any_element(),
            Picture::Shown(image) => code_code_document_ui::picture(img(image.clone()), ObjectFit::ScaleDown, muted).into_any_element(),
            Picture::Failed(why) => div().text_sm().text_color(muted).child(why.clone()).into_any_element(),
        };
        // The file of a remote project's image is on another machine.
        let here = self.model.location().is_none();
        let path = path.to_path_buf();
        div()
            .id("picture")
            .size_full()
            .p_4()
            .flex()
            .items_center()
            .justify_center()
            .overflow_hidden()
            .child(shown)
            .when(here, |el| {
                el.tooltip(|window, cx| Tooltip::new("Double-click to open in the default app").build(window, cx)).on_click(move |event, _, cx| {
                    if event.click_count() >= 2 {
                        cx.open_with_system(&path);
                    }
                })
            })
            .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use std::path::Path;

    use code_code_core::document;

    use code_code_touch_kit::image_format;

    #[test]
    fn every_image_the_workspace_opens_has_a_format() {
        for name in ["a.png", "a.jpg", "a.JPEG", "a.gif", "a.webp", "a.bmp", "a.ico", "a.tif", "a.tiff"] {
            let path = Path::new(name);
            assert!(document::is_image(path), "{name} does not open as an image");
            assert!(image_format(path, &[]).is_some(), "{name} has no format");
        }
    }
}
