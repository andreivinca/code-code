//! The header of a panel: the row at its top, as high as the strips of tabs beside
//! it, with a line under it.

use gpui_kit::component::{ActiveTheme as _, h_flex};
use gpui_kit::*;

use super::tabs;

/// A panel's header row; add its padding and what it holds.
pub fn header(cx: &App) -> Div {
    h_flex().h(tabs::STRIP_HEIGHT).flex_none().border_b_1().border_color(cx.theme().border)
}
