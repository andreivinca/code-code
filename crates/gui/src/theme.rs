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

/// Visual Studio dark palette and density.
pub fn apply(cx: &mut App) {
    let theme = Theme::global_mut(cx);
    let c = |hex: u32| -> Hsla { rgb(hex).into() };
    theme.font_size = px(13.);
    theme.mono_font_size = px(13.);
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
