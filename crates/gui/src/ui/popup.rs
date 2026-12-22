//! The frame of the palettes that float over the window (Go to File, the command palette).

use gpui_kit::component::{ActiveTheme as _, v_flex};
use gpui_kit::*;

/// Corner radius of what floats over the window: the palettes, the popups and the toasts.
pub const RADIUS: Pixels = px(10.);

/// A rounded, bordered box in the popover color. It occludes what is under it, so a
/// click inside does not reach the backdrop that closes the palette.
pub fn frame(id: impl Into<ElementId>, cx: &App) -> Stateful<Div> {
    let theme = cx.theme();
    v_flex().id(id).occlude().p_1().bg(theme.popover).border_1().border_color(theme.border).rounded(RADIUS).shadow_lg()
}

/// Covers the window behind a palette; `on_dismiss` runs for a click outside the palette.
pub fn backdrop(id: impl Into<ElementId>, on_dismiss: impl Fn(&MouseDownEvent, &mut Window, &mut App) + 'static) -> Stateful<Div> {
    div().id(id).absolute().inset_0().on_mouse_down(MouseButton::Left, on_dismiss)
}

/// Covers the window behind a palette shown across it, which goes near the top, like
/// VS Code's; `on_dismiss` runs for a click outside the palette.
pub fn palette_backdrop(id: impl Into<ElementId>, on_dismiss: impl Fn(&MouseDownEvent, &mut Window, &mut App) + 'static) -> Stateful<Div> {
    backdrop(id, on_dismiss).flex().flex_col().items_center().pt(px(44.))
}
