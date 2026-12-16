//! The controls a phone's screens share, the phone app's and the chat's
//! sheets alike, on gpui-kit. They take their colors from their callers, which
//! keep what they show and what tapping does.

use gpui_kit::component::v_flex;
use gpui_kit::{AnyElement, Div, Hsla, IntoElement, ParentElement as _, Pixels, Styled as _, div, px};

/// The rounding of a group of rows, and of a surface that sits among groups.
pub const GROUP_RADIUS: Pixels = px(20.);

/// `rows` on one rounded `surface`, a line in `separator` between each two,
/// starting `inset` from the surface's start (clear of the rows' icons).
pub fn group(rows: impl IntoIterator<Item = AnyElement>, surface: Hsla, separator: Hsla, inset: Pixels) -> Div {
    let mut lined = Vec::new();
    for row in rows {
        if !lined.is_empty() {
            lined.push(div().ml(inset).h_px().bg(separator).into_any_element());
        }
        lined.push(row);
    }
    v_flex().rounded(GROUP_RADIUS).bg(surface).overflow_hidden().children(lined)
}
