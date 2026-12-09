//! The terminal's colors as GPUI draws them.

use alacritty_terminal::vte::ansi::Rgb;
use gpui_kit::Hsla;

pub(super) fn to_hsla(rgb: Rgb) -> Hsla {
    gpui_kit::rgb(((rgb.r as u32) << 16) | ((rgb.g as u32) << 8) | rgb.b as u32).into()
}
