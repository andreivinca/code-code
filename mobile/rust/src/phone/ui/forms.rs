//! What a form is made of: cards of fields, its buttons and text to compare
//! or copy, measured as Sabra2's.

use code_code_touch_kit::GROUP_RADIUS;
use gpui_kit::assets::IconName;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::input::{Input, InputState};
use gpui_kit::component::switch::Switch;
use gpui_kit::component::{Icon, Sizable as _, h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{AnyElement, App, ClickEvent, Div, ElementId, Entity, FontWeight, ParentElement as _, Pixels, SharedString, Styled as _, Window, div, px};

use super::{CARD_RADIUS, LG, MD, ROW_DETAIL_SIZE, ROW_TITLE_SIZE, SM, XS};
use crate::phone::colors::Palette;

/// The height of the main button of a form.
const MAIN_BUTTON_HEIGHT: Pixels = px(48.);

/// A card of fields, rounded as the groups of rows are.
pub(in crate::phone) fn card(p: &Palette) -> Div {
    v_flex().rounded(GROUP_RADIUS).bg(p.elevated).overflow_hidden()
}

/// A field of a card: what it is (`label`) over its `input`, under a line
/// from the field above unless it is the `first`.
pub(in crate::phone) fn field(label: impl Into<SharedString>, input: &Entity<InputState>, first: bool, p: &Palette) -> Div {
    v_flex()
        .ml(LG)
        .pr(LG)
        .pt(MD)
        .pb(XS)
        .when(!first, |d| d.border_t_1().border_color(p.border))
        .child(div().text_size(ROW_DETAIL_SIZE).text_color(p.muted_foreground).child(label.into()))
        .child(Input::new(input).appearance(false).text_size(ROW_TITLE_SIZE))
}

/// A field of a card that is on or off, `id`: what it is (`label`) beside
/// its switch, under a line from the field above unless it is the `first`;
/// `on_change` hears the value asked for.
pub(in crate::phone) fn switch_field(
    id: impl Into<ElementId>,
    label: impl Into<SharedString>,
    on: bool,
    first: bool,
    p: &Palette,
    on_change: impl Fn(&bool, &mut Window, &mut App) + 'static,
) -> Div {
    h_flex()
        .ml(LG)
        .pr(LG)
        .py(MD)
        .gap(MD)
        .items_center()
        .when(!first, |d| d.border_t_1().border_color(p.border))
        .child(div().flex_1().min_w_0().text_size(ROW_TITLE_SIZE).child(label.into()))
        .child(Switch::new(id).checked(on).on_change(on_change))
}

/// One of the values a field chooses among, `id`, saying `label`, checked
/// while `chosen`, doing `on_click` when tapped.
pub(in crate::phone) fn choice(id: impl Into<ElementId>, label: impl Into<SharedString>, chosen: bool, p: &Palette, on_click: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static) -> AnyElement {
    let content = h_flex()
        .px(LG)
        .py(MD)
        .gap(MD)
        .items_center()
        .child(div().flex_1().min_w_0().text_size(ROW_TITLE_SIZE).when(chosen, |d| d.font_weight(FontWeight::MEDIUM)).child(label.into()))
        .when(chosen, |d| d.child(Icon::new(IconName::Check).small().text_color(p.accent)));
    code_code_touch_kit::pressable(id, content, p.touch, p.hover, on_click)
}

/// What a group of choices is for, above it.
pub(in crate::phone) fn group_label(text: impl Into<SharedString>, p: &Palette) -> Div {
    div().px(LG).pb(XS).text_size(ROW_DETAIL_SIZE).text_color(p.muted_foreground).child(text.into())
}

/// The main button of a form, `id`, saying `label`, as wide as the page.
pub(in crate::phone) fn main_button(id: impl Into<ElementId>, label: impl Into<SharedString>) -> Button {
    Button::new(id).label(label.into()).primary().w_full().h(MAIN_BUTTON_HEIGHT).cursor_pointer()
}

/// Text to compare or copy, in the code font.
pub(in crate::phone) fn code(text: impl Into<SharedString>, p: &Palette) -> Div {
    div().p(MD).rounded(CARD_RADIUS).bg(p.elevated).font_family(p.mono.clone()).text_size(p.mono_size).child(text.into())
}

/// A button the width of the screen, `id`, saying `label`; `primary` for the
/// screen's main action.
pub(in crate::phone) fn action(id: impl Into<ElementId>, label: impl Into<SharedString>, primary: bool, p: &Palette) -> Button {
    Button::new(id)
        .label(label.into())
        .h(p.touch)
        .cursor_pointer()
        .map(|button| if primary { button.primary() } else { button.outline() })
}

/// Where actions go, one under the other.
pub(in crate::phone) fn actions() -> Div {
    v_flex().gap(SM)
}
