//! The look of a palette, which the desktop's window floats and a phone asks for a text in.

use std::rc::Rc;

use gpui_kit::assets::IconName;
use gpui_kit::component::input::{Input, InputState};
use gpui_kit::component::{ActiveTheme as _, Icon, Size, Sizable as _, WindowExt as _};
use gpui_kit::{App, AppContext as _, Div, Entity, InteractiveElement as _, ParentElement as _, Pixels, SharedString, Styled, TestSupportExt as _, TextInputAction, Window, div, px};

/// Corner radius of a palette, and of what else floats over the desktop's window.
pub const PALETTE_RADIUS: Pixels = px(10.);

/// How far under the top of a phone's screen the box is that asks for a text.
const FROM_TOP: Pixels = px(44.);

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

/// A text a phone asks for.
pub struct PalettePrompt {
    /// The id of the box it is typed in.
    pub id: &'static str,
    pub icon: IconName,
    /// What the box says while it is empty.
    pub placeholder: SharedString,
    /// What it starts with, selected.
    pub value: String,
}

impl PalettePrompt {
    /// Ask in `window`: the box of the desktop's palette, near the top, clear of the keyboard,
    /// whose Enter has `answer` run with what is typed.
    pub fn ask(self, answer: impl Fn(&str, &mut Window, &mut App) + 'static, window: &mut Window, cx: &mut App) {
        let Self { id, icon, placeholder, value } = self;
        let input = cx.new(|cx| {
            let mut input = InputState::new(window, cx).placeholder(placeholder).default_value(value.clone()).input_action(TextInputAction::Done);
            input.set_selected_range(0..value.len(), cx);
            input
        });
        let field = input.clone();
        let answer = Rc::new(answer);
        window.open_dialog(cx, move |dialog, window, cx| {
            let prompt = palette_prompt(&input, Icon::new(icon), Size::Large, cx);
            let (answer, input) = (answer.clone(), input.clone());
            palette_box(dialog, cx)
                .min_h_0()
                .margin_top(window.insets().effective().top + FROM_TOP)
                .close_button(false)
                .child(prompt.id(id).test_support())
                .on_ok(move |_, window, cx| {
                    let typed = input.read(cx).value();
                    answer(&typed, window, cx);
                    true
                })
        });
        field.update(cx, |field, cx| field.focus(window, cx));
    }
}
