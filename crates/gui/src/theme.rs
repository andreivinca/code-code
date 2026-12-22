//! The Visual Studio dark look: the component theme, and the colors views share
//! that have a meaning of their own.

use gpui_kit::component::Theme;
use gpui_kit::*;

/// The accent: the app's name, the selection border, solutions and projects.
pub const ACCENT: u32 = 0x8f7fe5;
/// Something runs: the Start button, a live terminal, a running project.
pub const RUNNING: u32 = 0x4ec94e;
/// Work in progress: the status bar while building or running, a building project.
pub const BUSY: u32 = 0xca5100;
/// A machine is not reached: the status bar of a project on it.
pub const AWAY: u32 = 0xa87900;
/// Something failed or ends things: Stop, a failed process, a merge conflict.
pub const ERROR: u32 = 0xe51400;
/// Folders in the trees.
pub const FOLDER: u32 = 0xdcb67a;
/// Modified files, and the tabs that show their changes.
pub const MODIFIED: u32 = 0xe2c08d;
/// Breakpoints in the editor's gutter.
pub const BREAKPOINT: u32 = 0xe51400;
/// The line where the debugger stopped: its arrow, and (faint) its background.
pub const CURRENT_STATEMENT: u32 = 0xffcc00;
/// Files in the trees whose kind has no color of its own.
pub const FILE: u32 = 0xc5c5c5;
/// Files git sees as new: added, or not tracked yet.
pub const ADDED: u32 = 0x73c991;
/// Files git sees as deleted.
pub const DELETED: u32 = 0xc74e39;
/// Files git sees as renamed.
pub const RENAMED: u32 = 0x6fa8dc;
/// The chats' background, with the panels that show them: a shade darker than the panels around them.
pub const CHAT_BACKGROUND: u32 = 0x181818;
/// The filled buttons (the run target chip).
pub const CHIP: u32 = 0x45454a;
/// A filled button under the pointer.
pub const CHIP_HOVER: u32 = 0x505056;
/// A filled button while it is pressed.
pub const CHIP_ACTIVE: u32 = 0x5a5a61;
/// The count beside a tab's label: the accent, made faint by the alpha it carries.
pub const BADGE: u32 = (ACCENT << 8) | 0x38;
/// The text of the count beside a tab's label.
pub const BADGE_TEXT: u32 = 0xc4b9ff;
/// Text that stands out: the app's name, and the status bar's while something runs or its machine is not reached.
pub const BRIGHT: u32 = 0xffffff;
/// The project a new thread works in, in the list that picks it: its text and its row.
pub const CHOSEN: u32 = 0x23dce3;
pub const CHOSEN_BACKGROUND: u32 = 0x123e40;

/// The size of the monospace text: the editors' and the terminals'.
pub const MONO_FONT_SIZE: Pixels = px(13.);

/// The size of a rem in the diff views, which make their code 13/16 of a rem: as large
/// as the editors' ([`MONO_FONT_SIZE`]).
pub const DIFF_REM_SIZE: Pixels = px(16.);

/// The size of a rem in the chats, which measure their text in rems: a little larger
/// than the window's, for reading.
pub const CHAT_REM_SIZE: Pixels = px(15.);

/// Visual Studio dark palette and density.
pub fn apply(cx: &mut App) {
    let theme = Theme::global_mut(cx);
    let c = |hex: u32| -> Hsla { rgb(hex).into() };
    theme.font_size = px(13.);
    theme.mono_font_size = MONO_FONT_SIZE;
    if cfg!(windows) {
        theme.mono_font_family = "Cascadia Mono".into();
    }
    #[cfg(target_os = "linux")]
    if let Some(family) = desktop_monospace_family() {
        theme.mono_font_family = family.into();
    }
    // The editor paints its own background (by default a darker input color); match the
    // app's, so the active document tab runs into the editor seamlessly.
    let mut highlight = (*theme.highlight_theme).clone();
    highlight.style.editor_background = Some(c(0x1e1e1e));
    theme.highlight_theme = std::sync::Arc::new(highlight);
    let colors = &mut theme.colors;
    colors.background = c(0x1e1e1e);
    colors.foreground = c(0xdcdcdc);
    // A lighter strip with no bottom line, so the active tab joins the editor below.
    colors.title_bar = bar_color(c(0x1f1f1f), c(0x323235));
    // The bar's bottom border takes the content color, so no line runs under the active tab.
    colors.title_bar_border = c(0x1e1e1e);
    colors.sidebar = c(0x1f1f1f);
    colors.sidebar_foreground = c(0xdcdcdc);
    colors.border = c(0x3f3f46);
    colors.list = c(0x1f1f1f);
    colors.list_hover = c(0x2a2d2e);
    colors.list_active = c(0x37373d);
    colors.list_active_border = c(ACCENT);
    colors.tab_bar = c(0x1f1f1f);
    colors.tab = c(0x1f1f1f);
    colors.tab_active = c(0x1e1e1e);
    colors.tab_foreground = c(0xb4b4b4);
    colors.tab_active_foreground = c(0xffffff);
    colors.popover = c(0x252526);
    colors.input = c(0x3f3f46);
    colors.muted_foreground = c(0x9d9d9d);
    colors.secondary = c(0x2d2d30);
    colors.secondary_hover = c(0x3e3e40);
    colors.primary = c(ACCENT);
    colors.primary_hover = c(0xa193ec);
    colors.primary_active = c(0x7a6ad6);
    colors.primary_foreground = c(0xffffff);
    // The chosen row of a palette or menu.
    colors.accent = c(ACCENT).opacity(0.3);
    colors.accent_foreground = c(0xffffff);
    colors.status_bar = c(0x1f1f1f);
    colors.selection = c(0x264f78);
    colors.caret = c(0xdcdcdc);
}

/// The family fontconfig picks for `monospace`: the desktop's terminal font, the one
/// foot and the other Linux terminals fall back to.
#[cfg(target_os = "linux")]
fn desktop_monospace_family() -> Option<String> {
    use fontconfig::{FC_FAMILY, Fontconfig, Pattern};

    let fontconfig = Fontconfig::new()?;
    let mut pattern = Pattern::new(&fontconfig);
    pattern.add_string(FC_FAMILY, c"monospace");
    pattern.font_match().get_string(FC_FAMILY).map(str::to_owned)
}

/// The color of the header or the status bar: `color`, 30% transparent over the panels' `panel` color.
pub fn bar_color(panel: Hsla, color: Hsla) -> Hsla {
    panel.blend(color.opacity(0.7))
}
