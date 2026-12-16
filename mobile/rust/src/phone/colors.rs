//! The phone's colors: Sabra2's dark palette (its `SabraColors.dark`, in
//! `mobile/lib/native/theme/sabra_theme.dart`), laid over the theme that the
//! phone's screens and the chat take theirs from.

use agent_chat_ui::theme::EmbeddedBackground;
use gpui_kit::component::Theme;
use gpui_kit::{App, Hsla, rgb};

/// The page behind everything, the chat's too.
const BACKGROUND: u32 = 0x06070b;
const FOREGROUND: u32 = 0xe3e5e8;
const MUTED_FOREGROUND: u32 = 0x7d8086;
/// Sabra2's `card`, the ground the floating surfaces are lifted from.
const CARD: u32 = 0x16181f;
/// Cards, grouped rows, the bottom bar and its round button: Sabra2's
/// `floatingSurface`, the card lifted by the foreground at 0x17 alpha.
const SURFACE: u32 = 0x292b31;
/// A surface pressed or chosen: the same lift again over [`SURFACE`].
const SURFACE_LIFTED: u32 = 0x3a3c42;
const MUTED: u32 = 0x23262d;
const BORDER: u32 = 0x1f2128;
const INPUT: u32 = 0x1f2128;
const RING: u32 = 0x576574;
const PRIMARY: u32 = 0x8ca1b7;
const PRIMARY_FOREGROUND: u32 = 0x06070b;
const DESTRUCTIVE: u32 = 0xff6661;
const SUCCESS: u32 = 0x03ab62;
const WARNING: u32 = 0xe1a035;
const INFO: u32 = 0x5e93ca;

/// Lay Sabra2's palette over the dark theme. Call after `Theme::change`.
pub(super) fn apply(cx: &mut App) {
    let c = |v: u32| -> Hsla { rgb(v).into() };
    let primary = c(PRIMARY);
    Theme::update(cx, |theme| {
        let colors = &mut theme.colors;
        colors.background = c(BACKGROUND);
        colors.foreground = c(FOREGROUND);
        colors.muted_foreground = c(MUTED_FOREGROUND);
        colors.sidebar = c(CARD);
        colors.sidebar_foreground = c(FOREGROUND);
        colors.sidebar_border = c(BORDER);
        colors.popover = c(SURFACE);
        colors.popover_foreground = c(FOREGROUND);
        colors.border = c(BORDER);
        colors.input = c(INPUT);
        colors.muted = c(MUTED);
        colors.list_hover = c(SURFACE_LIFTED);
        colors.list_active = c(SURFACE_LIFTED);
        colors.secondary = c(MUTED);
        colors.secondary_foreground = c(FOREGROUND);
        colors.primary = primary;
        colors.primary_hover = primary.opacity(0.88);
        colors.primary_active = primary.opacity(0.78);
        colors.primary_foreground = c(PRIMARY_FOREGROUND);
        colors.button_primary = primary;
        colors.button_primary_hover = primary.opacity(0.88);
        colors.button_primary_active = primary.opacity(0.78);
        colors.button_primary_foreground = c(PRIMARY_FOREGROUND);
        colors.ring = c(RING);
        colors.selection = primary.opacity(0.28);
        colors.danger = c(DESTRUCTIVE);
        colors.success = c(SUCCESS);
        colors.warning = c(WARNING);
        colors.info = c(INFO);
    });
    cx.set_global(EmbeddedBackground(c(BACKGROUND)));
}
