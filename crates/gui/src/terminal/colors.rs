//! The terminal's colors as GPUI draws them.

use code_code_core::terminal::ScreenColor;
use gpui_kit::Hsla;

/// `color` as GPUI draws it; the terminal's own foreground and background stand for the defaults.
pub(super) fn to_hsla(color: ScreenColor, foreground: Hsla, background: Hsla) -> Hsla {
    match color {
        ScreenColor::Foreground => foreground,
        ScreenColor::Background => background,
        ScreenColor::Rgb(r, g, b) => gpui_kit::rgb(((r as u32) << 16) | ((g as u32) << 8) | b as u32).into(),
    }
}
