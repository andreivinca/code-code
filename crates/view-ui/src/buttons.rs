//! The buttons over a view, as those of the desktop's title bar and panel headers.

use gpui_kit::component::button::{Button, ButtonCustomVariant, ButtonVariants as _};
use gpui_kit::component::{ActiveTheme as _, Icon, Sizable as _};
use gpui_kit::*;

/// Corner radius of the title-bar buttons, rounder than the default to match the tabs.
pub const BUTTON_RADIUS: Pixels = px(8.);
/// Height of these buttons, and the width of the icon-only ones.
pub const BUTTON_SIZE: Pixels = px(28.);
/// How much of the accent fills a [`ghost_button`] while hovered, and while pressed.
const GHOST_HOVER_OPACITY: f32 = 0.3;
const GHOST_ACTIVE_OPACITY: f32 = 0.4;

/// A borderless title-bar button that only shows a fill while hovered: the accent, plainer
/// than the faint one of the toolkit's ghost buttons.
pub fn ghost_button(button: Button, cx: &App) -> Button {
    let accent = cx.theme().primary;
    let style = ButtonCustomVariant::new(cx)
        .foreground(cx.theme().secondary_foreground)
        .hover(accent.opacity(GHOST_HOVER_OPACITY))
        .hover_foreground(cx.theme().accent_foreground)
        .active(accent.opacity(GHOST_ACTIVE_OPACITY));
    button.custom(style).rounded(BUTTON_RADIUS)
}

/// A square, icon-only [`ghost_button`] big enough to hit easily, as the toolbar and the panel headers use.
pub fn icon_button(id: impl Into<ElementId>, icon: impl Into<Icon>, tooltip: impl Into<SharedString>, cx: &App) -> Button {
    ghost_button(Button::new(id), cx).icon(icon).small().w(BUTTON_SIZE).h(BUTTON_SIZE).tooltip(tooltip)
}
