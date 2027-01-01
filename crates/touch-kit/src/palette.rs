//! The look of a palette, which the desktop's window floats and a phone asks for a text in.

use gpui_kit::component::input::{Input, InputState};
use gpui_kit::component::{ActiveTheme as _, Icon, Size, Sizable as _};
use gpui_kit::{App, Div, Entity, ParentElement as _, Pixels, Styled, div, px};

/// Corner radius of a palette, and of what else floats over the desktop's window.
pub const PALETTE_RADIUS: Pixels = px(10.);

/// `element` as the box of a palette: rounded and bordered, in the popover color.
pub fn palette_box<E: Styled>(element: E, cx: &App) -> E {
    let theme = cx.theme();
    element.p_1().bg(theme.popover).border_1().border_color(theme.border).rounded(PALETTE_RADIUS).shadow_lg()
}

/// The query box of a palette that lists nothing, after `icon`: `input`, drawn as the box over
/// a list is (gpui-kit's `Command`).
pub fn palette_prompt(input: &Entity<InputState>, icon: Icon, size: Size, cx: &App) -> Div {
    let field = Input::new(input).with_size(size).prefix(icon.text_color(cx.theme().muted_foreground)).appearance(false).p_0();
    div().flex_none().px_3().child(field)
}
