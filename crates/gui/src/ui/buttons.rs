//! The buttons of the title bar and the panel headers.

use gpui_kit::component::button::{Button, ButtonCustomVariant, ButtonVariants as _};
use gpui_kit::component::{ActiveTheme as _, Icon, Selectable as _, Sizable as _};
use gpui_kit::*;

use crate::theme;

/// Corner radius of the title-bar buttons, rounder than the default to match the tabs.
pub const BUTTON_RADIUS: Pixels = px(8.);
/// Height of these buttons, and the width of the icon-only ones.
const SIZE: Pixels = px(28.);

/// A title-bar button with a soft fill instead of an outline (the run target chip).
pub fn filled_button(button: Button, cx: &App) -> Button {
    let style = ButtonCustomVariant::new(cx)
        .color(rgb(theme::CHIP).into())
        .hover(rgb(theme::CHIP_HOVER).into())
        .active(rgb(theme::CHIP_ACTIVE).into());
    button.custom(style).rounded(BUTTON_RADIUS).h(SIZE).px_2()
}

/// A borderless title-bar button that only shows a fill while hovered.
pub fn ghost_button(button: Button) -> Button {
    button.ghost().rounded(BUTTON_RADIUS)
}

/// A square, icon-only [`ghost_button`] big enough to hit easily, as the toolbar and the panel headers use.
pub fn icon_button(id: impl Into<ElementId>, icon: impl Into<Icon>, tooltip: impl Into<SharedString>) -> Button {
    ghost_button(Button::new(id)).icon(icon).small().w(SIZE).h(SIZE).tooltip(tooltip)
}

/// An [`icon_button`] with a short text instead of an icon (the search options: `Aa`, `ab`, `.*`).
pub fn label_button(id: &'static str, label: &'static str, tooltip: impl Into<SharedString>) -> Button {
    ghost_button(Button::new(id)).label(label).small().w(SIZE).h(SIZE).tooltip(tooltip)
}

/// An [`icon_button`] of a switcher (List / Tree): the one switched `on` shows an accent fill.
pub fn switch_button(id: &'static str, icon: impl Into<Icon>, tooltip: impl Into<SharedString>, on: bool, cx: &App) -> Button {
    let button = icon_button(id, icon, tooltip).selected(on);
    if !on {
        return button;
    }
    let accent: Hsla = rgb(theme::ACCENT).into();
    let style = ButtonCustomVariant::new(cx)
        .color(accent.opacity(0.35))
        .foreground(cx.theme().foreground)
        .hover(accent.opacity(0.45))
        .active(accent.opacity(0.35));
    button.custom(style)
}
