//! Shared surface geometry and elevation.

use gpui_kit::component::v_flex;
use gpui_kit::{BoxShadow, Div, Hsla, Pixels, Styled, hsla, point, px};

/// The rounding of a group of rows, and of a surface that sits among groups.
pub const GROUP_RADIUS: Pixels = px(20.);

/// A surface for grouped rows, fields or trees.
pub fn card(surface: Hsla) -> Div {
    v_flex().rounded(GROUP_RADIUS).bg(surface).overflow_hidden()
}

/// `element` as Sabra2 floats a surface over the page: lifted, with a soft shadow.
pub fn floating<E: Styled>(element: E, surface: Hsla) -> E {
    element.bg(surface).shadow(vec![BoxShadow { color: hsla(0., 0., 0., 0.4), offset: point(px(0.), px(4.)), blur_radius: px(16.), spread_radius: px(0.), inset: false }])
}
