//! The buttons of the title bar and the panel headers.

use gpui_kit::component::button::{Button, ButtonCustomVariant, ButtonVariants as _};
use gpui_kit::component::{Icon, Sizable as _};
use gpui_kit::*;

/// Corner radius of the title-bar buttons, rounder than the default to match the tabs.
pub const BUTTON_RADIUS: Pixels = px(8.);

/// A title-bar button with a soft fill instead of an outline (the run target chip).
pub fn filled_button(button: Button, cx: &App) -> Button {
    let style = ButtonCustomVariant::new(cx)
        .color(rgb(0x45454a).into())
        .hover(rgb(0x505056).into())
        .active(rgb(0x5a5a61).into());
    button.custom(style).rounded(BUTTON_RADIUS).h(px(28.)).px_2()
}

/// A borderless title-bar button that only shows a fill while hovered.
pub fn ghost_button(button: Button) -> Button {
    button.ghost().rounded(BUTTON_RADIUS)
}

/// A square, icon-only [`ghost_button`] big enough to hit easily, as the toolbar and the panel headers use.
pub fn icon_button(id: &'static str, icon: impl Into<Icon>, tooltip: impl Into<SharedString>) -> Button {
    ghost_button(Button::new(id)).icon(icon).small().w(px(28.)).h(px(28.)).tooltip(tooltip)
}

/// An [`icon_button`] with a short text instead of an icon (the search options: `Aa`, `ab`, `.*`).
pub fn label_button(id: &'static str, label: &'static str, tooltip: impl Into<SharedString>) -> Button {
    ghost_button(Button::new(id)).label(label).small().w(px(28.)).h(px(28.)).tooltip(tooltip)
}
