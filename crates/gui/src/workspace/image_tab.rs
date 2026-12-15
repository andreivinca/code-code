//! An image file's tab: the picture, centered, made smaller to fit the tab but never
//! larger than it is. Its bytes come from the workspace ([`Command::ImageBytes`]), which
//! may be on another machine, and come again when the file changes. Double-clicking the
//! picture of a file on this machine opens it in the system's default app.

use std::path::Path;
use std::sync::Arc;

use code_code_core::events::DocumentId;
use code_code_core::handle::WorkspaceHandle;
use code_code_core::paths;
use code_code_core::workspace::{Command, Reply};
use gpui_kit::component::ActiveTheme as _;
use gpui_kit::component::tooltip::Tooltip;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use super::WorkspaceView;

/// What an image tab shows.
pub(super) enum Picture {
    /// Its bytes have not come yet.
    Loading,
    Shown(Arc<Image>),
    /// Why it cannot be shown.
    Failed(String),
}

/// Ask the workspace for the bytes of image document `id`, the file `path`, as it was at
/// `revision`, and show them in its tab once they come.
pub(super) fn load(model: &WorkspaceHandle, id: DocumentId, path: &Path, revision: u64, cx: &mut Context<WorkspaceView>) {
    let format = format_of(path);
    let request = model.send(Command::ImageBytes { id });
    cx.spawn(async move |this, cx| {
        let picture = match (format, request.await) {
            (Some(format), Ok(Reply::Bytes(bytes))) => Picture::Shown(Arc::new(Image::from_bytes(format, bytes))),
            (None, _) => Picture::Failed("Images of this kind cannot be shown".into()),
            (Some(_), Ok(_)) => Picture::Failed("The workspace did not send the image".into()),
            (Some(_), Err(error)) => Picture::Failed(error.to_string()),
        };
        let _ = this.update(cx, |this, cx| {
            if this.editors.show_picture(id, revision, picture) {
                cx.notify();
            }
        });
    })
    .detach();
}

/// How the bytes of the image file `path` are encoded, by its extension.
fn format_of(path: &Path) -> Option<ImageFormat> {
    match paths::extension(path).as_str() {
        "png" => Some(ImageFormat::Png),
        "jpg" | "jpeg" => Some(ImageFormat::Jpeg),
        "gif" => Some(ImageFormat::Gif),
        "webp" => Some(ImageFormat::Webp),
        "bmp" => Some(ImageFormat::Bmp),
        "ico" => Some(ImageFormat::Ico),
        "tif" | "tiff" => Some(ImageFormat::Tiff),
        _ => None,
    }
}

impl WorkspaceView {
    /// The tab of the image file `path`, showing `picture`.
    pub(super) fn render_picture(&self, path: &Path, picture: &Picture, cx: &mut Context<Self>) -> AnyElement {
        let muted = cx.theme().muted_foreground;
        let shown = match picture {
            Picture::Loading => div().into_any_element(),
            Picture::Shown(image) => img(image.clone())
                .max_w_full()
                .max_h_full()
                .object_fit(ObjectFit::ScaleDown)
                .with_fallback(move || div().text_sm().text_color(muted).child("The image cannot be shown").into_any_element())
                .into_any_element(),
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

    use super::format_of;

    #[test]
    fn every_image_the_workspace_opens_has_a_format() {
        for name in ["a.png", "a.jpg", "a.JPEG", "a.gif", "a.webp", "a.bmp", "a.ico", "a.tif", "a.tiff"] {
            let path = Path::new(name);
            assert!(document::is_image(path), "{name} does not open as an image");
            assert!(format_of(path).is_some(), "{name} has no format");
        }
    }
}
