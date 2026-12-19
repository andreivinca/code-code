//! An image of a chat on the whole screen, as the desktop shows one in its
//! preview dialog: Back on the left, copying and saving it on the right.

use agent_chat_ui::image_preview::{self, Pic};
use gpui_kit::assets::IconName;
use gpui_kit::component::{h_flex, v_flex};
use gpui_kit::{Context, EventEmitter, IntoElement, ObjectFit, ParentElement as _, Render, Styled as _, StyledImage as _, Window, div};

use super::{Ask, PhoneScreen, ui};
use crate::phone::colors::Palette;

/// An image's screen.
pub(super) struct ImageScreen {
    pic: Pic,
}

impl EventEmitter<Ask> for ImageScreen {}

impl PhoneScreen for ImageScreen {}

impl ImageScreen {
    pub(super) fn new(pic: Pic) -> Self {
        Self { pic }
    }
}

impl Render for ImageScreen {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = Palette::of(cx);
        let copied = self.pic.clone();
        let copy = ui::header_button("image-copy", IconName::Copy, "Copy image", &p).on_click(move |_, window, cx| image_preview::copy_saying_so(&copied, window, cx));
        let saved = self.pic.clone();
        let save = ui::header_button("image-save", IconName::Download, "Save image as…", &p).on_click(move |_, _, cx| image_preview::save_as(saved.clone(), cx));
        let actions = h_flex().flex_none().gap_2().child(copy).child(save).into_any_element();
        let header = ui::header(Some(ui::back(cx)), self.pic.name(), Some(actions), &p);
        let image = self.pic.element().max_w_full().max_h_full().object_fit(ObjectFit::Contain);
        v_flex().size_full().child(header).child(div().flex_1().min_h_0().flex().items_center().justify_center().overflow_hidden().child(image))
    }
}
