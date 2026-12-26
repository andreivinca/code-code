//! Full-screen images from chats and files.

use agent_chat_ui::image_preview::{Gallery, Pic, ZoomAction};
use code_code_touch_kit::SheetAside;
use gpui_kit_material::components::ButtonSize;
use gpui_kit::assets::IconName;
use gpui_kit::component::{h_flex, v_flex};
use gpui_kit::{AnyElement, Context, Entity, EventEmitter, Render, Window, Img, InteractiveElement as _, IntoElement, ObjectFit, ParentElement as _, ScrollHandle, StatefulInteractiveElement as _, Styled as _, TestSupportExt as _, div, point, px, relative};

use super::{Ask, PhoneScreen, ui};
use crate::phone::colors::Palette;

pub(super) struct GalleryScreen {
    gallery: Entity<Gallery>,
    /// The menu the images were opened from, which Back leads to.
    menu: Option<SheetAside>,
}

impl EventEmitter<Ask> for GalleryScreen {}

impl PhoneScreen for GalleryScreen {
    fn go_back(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        if let Some(menu) = self.menu.take() {
            menu.show_again(window, cx);
        }
        false
    }
}

impl GalleryScreen {
    pub(super) fn new(gallery: Entity<Gallery>, menu: Option<SheetAside>, cx: &mut Context<Self>) -> Self {
        cx.observe(&gallery, |_, _, cx| cx.notify()).detach();
        Self { gallery, menu }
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
        let actions = actions.child(more(self.gallery.read(cx).current().clone(), &p));
        let back = ui::back(cx).button_size(ButtonSize::Small).size(px(48.));
        let header = ui::header(Some(back), self.gallery.read(cx).title(), Some(actions.into_any_element()), &p);
        v_flex().size_full().child(header).child(div().flex_1().min_h_0().child(self.gallery.clone()))
    }
}

pub(super) fn more(pic: Pic, p: &Palette) -> impl IntoElement {
    ui::header_button("image-actions", IconName::EllipsisVertical, "Image actions", p)
        .button_size(ButtonSize::Small)
        .size(px(48.))
        .on_click(move |_, window, cx| pic.open_actions(window, cx))
}

/// The fitted image at 1× and a pannable canvas at larger sizes.
pub(super) struct Zoom {
    scale: f32,
    scroll: ScrollHandle,
}

impl Default for Zoom {
    fn default() -> Self {
        Self { scale: 1., scroll: ScrollHandle::default() }
    }
}

impl Zoom {
    const MAX: f32 = 8.;

    /// Keep the focal point fixed while resizing the canvas.
    fn change(&mut self, factor: f32, focus: gpui_kit::Point<gpui_kit::Pixels>) {
        let next = (self.scale * factor).clamp(1., Self::MAX);
        let offset = self.scroll.offset();
        self.scroll.set_offset(focus + (offset - focus) * (next / self.scale));
        self.scale = next;
    }

    pub(super) fn controls<T: 'static>(&self, p: &Palette, cx: &mut Context<T>, zoom: fn(&mut T) -> &mut Self) -> AnyElement {
        let change = |factor| cx.listener(move |screen, _, _, cx| {
            let zoom = zoom(screen);
            let size = zoom.scroll.bounds().size;
            zoom.change(factor, point(size.width / 2., size.height / 2.));
            cx.notify();
        });
        let less = ui::header_button("image-less", IconName::ZoomOut, "Zoom out", p).disabled(self.scale <= 1.).on_click(change(0.5));
        let more = ui::header_button("image-more", IconName::ZoomIn, "Zoom in", p).disabled(self.scale >= Self::MAX).on_click(change(2.));
        h_flex().flex_none().gap_2().child(less).child(more).into_any_element()
    }

    pub(super) fn picture<T: 'static>(&self, image: Img, p: &Palette, cx: &mut Context<T>, zoom: fn(&mut T) -> &mut Self) -> AnyElement {
        let image = code_code_document_ui::picture(image, ObjectFit::Contain, p.danger);
        let canvas = div().id("image-canvas").flex_none().size(relative(self.scale))
            .flex().items_center().justify_center().child(image).test_support();
        div().id("file-image").flex_1().min_h_0().min_w_0().overflow_scroll().track_scroll(&self.scroll)
            .on_pinch(cx.listener(move |screen, event: &gpui_kit::PinchEvent, _, cx| {
                let zoom = zoom(screen);
                zoom.change(1. + event.delta, event.position - zoom.scroll.bounds().origin);
                cx.stop_propagation();
                cx.notify();
            }))
            .child(canvas).test_support().into_any_element()
    }
}
