//! Full-screen images from chats and files.

use agent_chat_ui::image_preview::{self, Pic};
use gpui_kit::assets::IconName;
use gpui_kit::component::{h_flex, v_flex};
use gpui_kit::{AnyElement, Context, EventEmitter, Img, InteractiveElement as _, IntoElement, ObjectFit, ParentElement as _, Render, ScrollHandle, StatefulInteractiveElement as _, Styled as _, TestSupportExt as _, Window, div, point, relative};

use super::{Ask, PhoneScreen, ui};
use crate::phone::colors::Palette;

/// An image opened from chat.
pub(super) struct ImageScreen {
    pic: Pic,
    zoom: Zoom,
}

impl EventEmitter<Ask> for ImageScreen {}

impl PhoneScreen for ImageScreen {}

impl ImageScreen {
    pub(super) fn new(pic: Pic) -> Self {
        Self { pic, zoom: Zoom::default() }
    }

    fn actions(&self, p: &Palette, cx: &mut Context<Self>) -> AnyElement {
        // The native platforms only have text clipboards and no save dialog.
        if cfg!(any(target_os = "android", target_os = "ios")) {
            return self.zoom.controls(p, cx, |screen| &mut screen.zoom);
        }
        let copied = self.pic.clone();
        let copy = ui::header_button("image-copy", IconName::Copy, "Copy image", p).on_click(move |_, window, cx| image_preview::copy_saying_so(&copied, window, cx));
        let saved = self.pic.clone();
        let save = ui::header_button("image-save", IconName::Download, "Save image as…", p).on_click(move |_, _, cx| image_preview::save_as(saved.clone(), cx));
        h_flex().flex_none().gap_2().child(copy).child(save).into_any_element()
    }
}

impl Render for ImageScreen {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = Palette::of(cx);
        let header = ui::header(Some(ui::back(cx)), self.pic.name(), Some(self.actions(&p, cx)), &p);
        v_flex().size_full().child(header).child(self.zoom.picture(self.pic.element(), &p))
    }
}

/// The fitted image at 1× and a pannable canvas at larger sizes.
#[derive(Default)]
pub(super) struct Zoom {
    step: u8,
    scroll: ScrollHandle,
}

impl Zoom {
    const MAX: u8 = 3;

    /// Keep the point in the middle of the viewport under the user's eyes.
    fn change(&mut self, delta: i8) {
        let next = self.step.saturating_add_signed(delta).min(Self::MAX);
        let ratio = 2f32.powi(i32::from(next) - i32::from(self.step));
        let size = self.scroll.bounds().size;
        let center = point(size.width / 2., size.height / 2.);
        let offset = self.scroll.offset();
        self.scroll.set_offset(center + (offset - center) * ratio);
        self.step = next;
    }

    pub(super) fn controls<T: 'static>(&self, p: &Palette, cx: &mut Context<T>, zoom: fn(&mut T) -> &mut Self) -> AnyElement {
        let change = |delta| cx.listener(move |screen, _, _, cx| {
            zoom(screen).change(delta);
            cx.notify();
        });
        let less = ui::header_button("image-less", IconName::ZoomOut, "Zoom out", p).disabled(self.step == 0).on_click(change(-1));
        let more = ui::header_button("image-more", IconName::ZoomIn, "Zoom in", p).disabled(self.step == Self::MAX).on_click(change(1));
        h_flex().flex_none().gap_2().child(less).child(more).into_any_element()
    }

    pub(super) fn picture(&self, image: Img, p: &Palette) -> AnyElement {
        let image = code_code_document_ui::picture(image, ObjectFit::Contain, p.danger);
        let canvas = div().id("image-canvas").flex_none().size(relative(f32::from(1u8 << self.step)))
            .flex().items_center().justify_center().child(image).test_support();
        div().id("file-image").flex_1().min_h_0().min_w_0().overflow_scroll().track_scroll(&self.scroll).child(canvas).test_support().into_any_element()
    }
}
