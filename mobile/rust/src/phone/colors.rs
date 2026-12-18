//! The phone's colors: Sabra2's dark palette (its `SabraColors.dark`, in
//! `mobile/lib/native/theme/sabra_theme.dart`), laid over the theme that the
//! phone's screens and the chat take theirs from.

use agent_chat_ui::theme::CardChat;
use gpui_kit::component::{ActiveTheme as _, Theme};
use gpui_kit::{App, Hsla, Pixels, SharedString, px, rgb};
use gpui_kit_material::color::themes::{Contrast, ThemeId, ThemeMode};
use gpui_kit_material::color::{Color, ColorRole};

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

/// How much of the foreground a muted text keeps when it is fainter still.
const FAINT_OPACITY: f32 = 0.7;

/// The room between what a screen shows and its sides.
const GUTTER: Pixels = px(16.);

/// The colors and metrics the phone's own screens are drawn with, read from
/// the theme [`apply`] sets; the chat draws itself with its own.
#[derive(Clone)]
pub(super) struct Palette {
    /// The page behind everything.
    pub background: Hsla,
    pub foreground: Hsla,
    pub muted_foreground: Hsla,
    /// Text fainter than the muted.
    pub faint_foreground: Hsla,
    /// Cards, grouped rows and the surfaces floating over the page.
    pub elevated: Hsla,
    /// What is pressed or chosen.
    pub hover: Hsla,
    pub border: Hsla,
    pub accent: Hsla,
    pub info: Hsla,
    pub success: Hsla,
    pub warning: Hsla,
    pub danger: Hsla,
    /// The code font, and its size.
    pub mono: SharedString,
    pub mono_size: Pixels,
    /// The room between what a screen shows and its sides.
    pub gutter: Pixels,
    /// The least side of what a finger taps.
    pub touch: Pixels,
}

impl Palette {
    /// The phone's palette, as the theme has it now.
    pub fn of(cx: &App) -> Self {
        let theme = cx.theme();
        let c = &theme.colors;
        Self {
            background: c.background,
            foreground: c.foreground,
            muted_foreground: c.muted_foreground,
            faint_foreground: c.muted_foreground.opacity(FAINT_OPACITY),
            elevated: c.popover,
            hover: c.list_hover,
            border: c.border,
            accent: c.primary,
            info: c.info,
            success: c.success,
            warning: c.warning,
            danger: c.danger,
            mono: theme.mono_font_family.clone(),
            mono_size: theme.mono_font_size,
            gutter: GUTTER,
            touch: code_code_touch_kit::TOUCH_TARGET,
        }
    }
}

/// Lay Sabra2's palette over the dark theme. Call after `Theme::change`.
pub(super) fn apply(cx: &mut App) {
    gpui_kit_material::init(cx);
    let scheme = ThemeId::Baseline.scheme(ThemeMode::Dark, Contrast::Standard)
        .with_role(ColorRole::SURFACE, Color::hex(BACKGROUND))
        .with_role(ColorRole::SURFACE_CONTAINER_LOW, Color::hex(CARD))
        .with_role(ColorRole::SURFACE_CONTAINER, Color::hex(SURFACE))
        .with_role(ColorRole::ON_SURFACE, Color::hex(FOREGROUND))
        .with_role(ColorRole::ON_SURFACE_VARIANT, Color::hex(FOREGROUND))
        .with_role(ColorRole::PRIMARY, Color::hex(PRIMARY))
        .with_role(ColorRole::ON_PRIMARY, Color::hex(PRIMARY_FOREGROUND))
        .with_role(ColorRole::PRIMARY_CONTAINER, Color::hex(0x865fbe))
        .with_role(ColorRole::ON_PRIMARY_CONTAINER, Color::hex(0xffffff))
        .with_role(ColorRole::SECONDARY_CONTAINER, Color::hex(SURFACE_LIFTED))
        .with_role(ColorRole::ON_SECONDARY_CONTAINER, Color::hex(FOREGROUND))
        .with_role(ColorRole::ERROR, Color::hex(DESTRUCTIVE))
        .with_role(ColorRole::ON_ERROR, Color::hex(BACKGROUND));
    gpui_kit_material::theme::init_component_theme(scheme, 1., cx);
    let c = |v: u32| -> Hsla { rgb(v).into() };
    let primary = c(PRIMARY);
    Theme::update(cx, |theme| {
        let colors = &mut theme.colors;
        colors.background = c(BACKGROUND);
        colors.overlay = c(0x000000).opacity(0.6);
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
    cx.set_global(CardChat { card: c(SURFACE), lifted: c(SURFACE_LIFTED) });
}
