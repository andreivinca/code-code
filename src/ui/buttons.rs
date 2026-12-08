//! The buttons of the title bar and the panel headers.

use gpui_kit::component::button::{Button, ButtonCustomVariant, ButtonVariants as _};
use gpui_kit::*;

/// Corner radius of the title-bar buttons, rounder than the default to match the tabs.
pub const BUTTON_RADIUS: Pixels = px(8.);

/// A title-bar button with a soft fill instead of an outline (the dropdowns).
pub fn filled_button(button: Button, cx: &App) -> Button {
    let style = ButtonCustomVariant::new(cx)
        .color(rgb(0x5a5a62).into())
        .hover(rgb(0x3a3a3f).into())
        .active(rgb(0x444449).into());
    button.custom(style).rounded(BUTTON_RADIUS).h(px(28.)).px_3()
}

/// A borderless title-bar button that only shows a fill while hovered.
pub fn ghost_button(button: Button) -> Button {
    button.ghost().rounded(BUTTON_RADIUS)
}
