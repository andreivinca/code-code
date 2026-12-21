//! Full-screen images from chats and files.

use agent_chat_ui::image_preview::{Gallery, ZoomAction};
use gpui_kit_material::components::ButtonSize;
use gpui_kit::assets::IconName;
use gpui_kit::component::{h_flex, v_flex};
use gpui_kit::{AnyElement, Context, Entity, EventEmitter, Render, Window, Img, InteractiveElement as _, IntoElement, ObjectFit, ParentElement as _, ScrollHandle, StatefulInteractiveElement as _, Styled as _, TestSupportExt as _, div, point, px, relative};

use super::{Ask, PhoneScreen, ui};
use crate::phone::colors::Palette;

pub(super) struct GalleryScreen {
    gallery: Entity<Gallery>,
}

impl EventEmitter<Ask> for GalleryScreen {}

impl PhoneScreen for GalleryScreen {}

impl GalleryScreen {
    pub(super) fn new(gallery: Entity<Gallery>, cx: &mut Context<Self>) -> Self {
        cx.observe(&gallery, |_, _, cx| cx.notify()).detach();
        Self { gallery }
    }
}

impl Render for GalleryScreen {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = Palette::of(cx);
        let button = |id: &'static str, icon, label, action| {
            let gallery = self.gallery.clone();
            ui::header_button(id, icon, label, &p)
                .button_size(ButtonSize::Small)
                .size(px(48.))
                .disabled(!gallery.read(cx).can_zoom(action))
                .on_click(move |_, _, cx| gallery.update(cx, |gallery, cx| gallery.zoom(action, cx)))
        };
        let actions = h_flex().flex_none().gap_1()
            .child(button("gallery-less", IconName::ZoomOut, "Zoom out", ZoomAction::Out))
            .child(button("gallery-fit", IconName::Maximize2, "Fit image", ZoomAction::Fit))
            .child(button("gallery-more", IconName::ZoomIn, "Zoom in", ZoomAction::In));
        let back = ui::back(cx).button_size(ButtonSize::Small).size(px(48.));
        let header = ui::header(Some(back), self.gallery.read(cx).title(), Some(actions.into_any_element()), &p);
        v_flex().size_full().child(header).child(div().flex_1().min_h_0().child(self.gallery.clone()))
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
