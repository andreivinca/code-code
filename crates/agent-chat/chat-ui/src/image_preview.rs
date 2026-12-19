// Taken from Agentloft (https://github.com/agentloft/agentloft, Apache-2.0) at 3a35dcf: crates/loft-ui/src/image_preview.rs, adapted for phone action sheets.
//! Images anywhere in the app: click for a large preview, right-click to
//! copy, save or open them.

use crate::theme::Palette;
use gpui_kit::assets::IconName;
use code_code_touch_kit::{ContextSheetExt, SheetHeader};
use gpui_kit::component::menu::{ContextMenuExt, PopupMenuItem};
use gpui_kit::component::{Sizable as _, h_flex};
use gpui_kit::{
    App, ClipboardItem, Global, IntoElement, Image, ObjectFit, ParentElement as _, Styled as _,
    StyledImage as _, Window, div, img, px,
};
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::Arc;

/// An image to show: already in memory, or a file on disk.
#[derive(Clone, Debug)]
pub enum Pic {
    Loaded {
        image: Arc<Image>,
        name: String,
    },
    /// `thread`: the thread whose image it is (one on another computer
    /// is fetched from its daemon).
    File {
        path: PathBuf,
        name: String,
        thread: Option<loft_protocol::ThreadId>,
    },
}

impl Pic {
    /// A file, titled by its file name.
    pub fn file(path: PathBuf, thread: Option<loft_protocol::ThreadId>) -> Self {
        let name = path
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_else(|| "image".into());
        Pic::File { path, name, thread }
    }

    pub fn name(&self) -> String {
        match self {
            Pic::Loaded { name, .. } | Pic::File { name, .. } => name.clone(),
        }
    }

    fn bytes(&self) -> Option<Vec<u8>> {
        match self {
            Pic::Loaded { image, .. } => Some(image.bytes().to_vec()),
            Pic::File { path, .. } => std::fs::read(path).ok(),
        }
    }

    fn image(&self) -> Option<Arc<Image>> {
        match self {
            Pic::Loaded { image, .. } => Some(image.clone()),
            Pic::File { path, .. } => {
                let format = crate::attachments::format_for_path(path)?;
                Some(Arc::new(Image::from_bytes(
                    format,
                    std::fs::read(path).ok()?,
                )))
            }
        }
    }

    /// The image, to lay out as its viewer needs.
    pub fn element(&self) -> gpui_kit::Img {
        match self {
            Pic::Loaded { image, .. } => img(image.clone()),
            Pic::File { path, thread, .. } => {
                img(crate::host::image_or_blank(path, thread.as_ref()))
            }
        }
    }
}

/// Put the image on the clipboard.
pub fn copy(pic: &Pic, cx: &mut App) {
    if let Some(image) = pic.image() {
        cx.write_to_clipboard(ClipboardItem::new_image(&image));
    }
}

/// Put the image on the clipboard and say so in a toast, for an action whose
/// menu closes at once.
pub fn copy_saying_so(pic: &Pic, window: &mut Window, cx: &mut App) {
    use gpui_kit::component::WindowExt as _;
    use gpui_kit::component::notification::{Notification, NotificationType};
    copy(pic, cx);
    window.push_notification(
        Notification::new()
            .message("Image copied")
            .with_type(NotificationType::Success),
        cx,
    );
}

/// Ask where to save a copy, then write it.
pub fn save_as(pic: Pic, cx: &mut App) {
    let dir = std::env::home_dir()
        .map(|h| h.join("Downloads"))
        .filter(|d| d.is_dir())
        .or_else(std::env::home_dir)
        .unwrap_or_else(|| PathBuf::from("/"));
    let rx = cx.prompt_for_new_path(&dir, Some(&pic.name()));
    cx.spawn(async move |_| {
        if let Ok(Ok(Some(path))) = rx.await
            && let Some(bytes) = pic.bytes()
        {
            let _ = std::fs::write(path, bytes);
        }
    })
    .detach();
}

/// Keep image commands identical for attachments and inline images.
pub(crate) trait ImageMenu: ContextMenuExt + ContextSheetExt + IntoElement + 'static {
    fn image_menu(self, pic: Pic, phone: bool) -> gpui_kit::AnyElement {
        if phone {
            self.context_sheet(move |window, cx| {
                let header = SheetHeader::new("Image", IconName::Image).subtitle(None, pic.name());
                code_code_touch_kit::open_menu(header, actions(&pic), |_| {}, window, cx);
            }).into_any_element()
        } else {
            self.context_menu(move |menu, _, _| {
                actions(&pic).into_iter().fold(menu, |menu, item| menu.item(item))
            }).into_any_element()
        }
    }
}

impl<T: ContextMenuExt + ContextSheetExt + IntoElement + 'static> ImageMenu for T {}

fn actions(pic: &Pic) -> Vec<PopupMenuItem> {
    let (a, b, c) = (pic.clone(), pic.clone(), pic.clone());
    let mut menu = vec![
        PopupMenuItem::new("Open Preview")
            .icon(IconName::Maximize2)
            .on_click(move |_, window, cx| open(a.clone(), window, cx)),
        PopupMenuItem::new("Copy Image")
            .icon(IconName::Copy)
            .on_click(move |_, window, cx| copy_saying_so(&b, window, cx)),
        PopupMenuItem::new("Save Image As…")
            .icon(IconName::Download)
            .on_click(move |_, _, cx| save_as(c.clone(), cx)),
    ];
    if let Pic::File { path, .. } = pic {
        let path = path.clone();
        menu.push(PopupMenuItem::separator());
        menu.push(
            PopupMenuItem::new("Open in Default App")
                .icon(IconName::ExternalLink)
                .on_click(move |_, _, cx| cx.open_with_system(&path)),
        );
    }
    menu
}

type ShowImage = dyn Fn(Pic, &mut Window, &mut App);

/// How the program shows an image large in place of the dialog: a phone's,
/// on a screen of its own. The program that has one sets this global.
#[derive(Clone)]
pub struct ImageViewer(pub Rc<ShowImage>);

impl Global for ImageViewer {}

/// The image, large: in the program's [`ImageViewer`], else in a dialog.
pub fn open(pic: Pic, window: &mut Window, cx: &mut App) {
    if let Some(ImageViewer(show)) = cx.try_global::<ImageViewer>().cloned() {
        show(pic, window, cx);
        return;
    }
    use gpui_kit::component::WindowExt as _;
    use gpui_kit::component::button::{Button, ButtonVariants as _};
    use gpui_kit::component::dialog::{DialogClose, DialogFooter};
    let viewport = window.viewport_size();
    let width = (f32::from(viewport.width) * 0.8).clamp(420., 1200.);
    let height = (f32::from(viewport.height) * 0.68).max(240.);
    window.open_dialog(cx, move |dialog, _, cx| {
        let dialog = crate::layout::Layout::of(cx).centered_dialog(dialog);
        let p = Palette::of(cx);
        let (copy_pic, save_pic) = (pic.clone(), pic.clone());
        dialog
            .w(px(width))
            .title(pic.name())
            .child(
                div()
                    .h(px(height))
                    .w_full()
                    .flex()
                    .items_center()
                    .justify_center()
                    .rounded(px(10.))
                    .bg(p.muted)
                    .overflow_hidden()
                    .child(
                        pic.element()
                            .max_w_full()
                            .max_h_full()
                            .object_fit(ObjectFit::Contain),
                    ),
            )
            .footer(
                DialogFooter::new().child(
                    h_flex()
                        .w_full()
                        .justify_end()
                        .gap_2()
                        .child({
                            let copied = crate::items::just_copied("image-copy");
                            Button::new("image-copy")
                                .cursor_pointer()
                                .small()
                                .label(if copied { "Copied" } else { "Copy" })
                                .icon(if copied {
                                    IconName::Check
                                } else {
                                    IconName::Copy
                                })
                                .custom(p.ghost)
                                .on_click(move |_, window, cx| {
                                    copy(&copy_pic, cx);
                                    crate::items::mark_copied("image-copy".into(), window, cx);
                                })
                        })
                        .child(
                            Button::new("image-save")
                                .cursor_pointer()
                                .small()
                                .label("Save As…")
                                .icon(IconName::Download)
                                .custom(p.ghost)
                                .on_click(move |_, _, cx| save_as(save_pic.clone(), cx)),
                        )
                        .child(div().flex_1())
                        .child(
                            div().flex_none().child(
                                DialogClose::new().child(
                                    Button::new("image-close")
                                        .cursor_pointer()
                                        .small()
                                        .label("Close")
                                        .outline(),
                                ),
                            ),
                        ),
                ),
            )
    });
}
