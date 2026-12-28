//! The count beside a label: a tab's on the desktop, a section's in a menu or a sheet.

use gpui_kit::{Div, ParentElement as _, Styled as _, div, px, rgb, rgba};

/// The fill of the tag: the desktop's accent, made faint by the alpha it carries.
const FILL: u32 = 0x8f7fe538;
/// The text of a count.
pub const COUNT_TEXT: u32 = 0xc4b9ff;

/// A small round tag saying `count`.
pub fn count_tag(count: usize) -> Div {
    div()
        .flex_none()
        .min_w(px(18.))
        .h(px(16.))
        .px(px(5.))
        .flex()
        .items_center()
        .justify_center()
        .rounded_full()
        .bg(rgba(FILL))
        .text_color(rgb(COUNT_TEXT))
        .text_size(px(10.))
        .child(count.to_string())
}
