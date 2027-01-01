//! The buttons of the title bar and the panel headers.

pub use code_code_view_ui::buttons::{BUTTON_RADIUS, BUTTON_SIZE, ghost_button, icon_button};
use agent_chat_ui::theme::Palette;
use gpui_kit::component::button::{Button, ButtonCustomVariant, ButtonVariants as _};
use gpui_kit::component::{ActiveTheme as _, Icon, Selectable as _, Sizable as _};
use gpui_kit::*;

use crate::theme;

/// A title-bar button with the fill of the thread switch beside it (the run target chip).
pub fn bar_button(button: Button, cx: &App) -> Button {
    let palette = Palette::of(cx);
    let (fill, pressed) = (palette.bar_fill(), palette.bar_fill_pressed());
    let style = ButtonCustomVariant::new(cx).color(fill).hover(pressed).active(pressed);
    // The toolkit fades a custom button's color, so the fill is set over it.
    button.custom(style).bg(fill).rounded(BUTTON_RADIUS).h(BUTTON_SIZE).px_2()
}

/// A button with a soft fill instead of an outline (a form's drop-downs, a notice's actions).
pub fn filled_button(button: Button, cx: &App) -> Button {
    let style = ButtonCustomVariant::new(cx)
        .color(rgb(theme::CHIP).into())
        .hover(rgb(theme::CHIP_HOVER).into())
        .active(rgb(theme::CHIP_ACTIVE).into());
    button.custom(style).rounded(BUTTON_RADIUS).h(BUTTON_SIZE).px_2()
}

/// The button of what a panel is for, filled with the accent color.
pub fn accent_button(button: Button, cx: &App) -> Button {
    let accent: Hsla = rgb(theme::ACCENT).into();
    let style = ButtonCustomVariant::new(cx).color(accent).foreground(white()).hover(accent.opacity(0.85)).active(accent.opacity(0.7));
    button.custom(style).rounded(BUTTON_RADIUS).h(BUTTON_SIZE).px_2()
}

/// An [`icon_button`] with a short text instead of an icon (the search options: `Aa`, `ab`, `.*`).
pub fn label_button(id: &'static str, label: &'static str, tooltip: impl Into<SharedString>, cx: &App) -> Button {
    ghost_button(Button::new(id), cx).label(label).small().w(BUTTON_SIZE).h(BUTTON_SIZE).tooltip(tooltip)
}

/// An [`icon_button`] showing `drawing` in place of an icon of one color.
pub fn drawn_button(id: impl Into<ElementId>, drawing: AnyElement, tooltip: impl Into<SharedString>, cx: &App) -> Button {
    ghost_button(Button::new(id), cx).child(drawing).small().w(BUTTON_SIZE).h(BUTTON_SIZE).tooltip(tooltip)
}

/// An [`icon_button`] of a switcher (List / Tree): the one switched `on` shows an accent fill.
pub fn switch_button(id: &'static str, icon: impl Into<Icon>, tooltip: impl Into<SharedString>, on: bool, cx: &App) -> Button {
    let button = icon_button(id, icon, tooltip, cx).selected(on);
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
