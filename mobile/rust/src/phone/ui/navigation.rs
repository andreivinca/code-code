//! The ways between the phone's screens and their pages: a header with a way
//! back and the bottom bar of a project's pages, measured as Sabra2's.

use gpui_kit::assets::IconName;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::{Icon, Sizable as _, StyledExt as _, h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{AnyElement, App, ClickEvent, Context, Div, ElementId, EventEmitter, FontWeight, InteractiveElement as _, IntoElement, ParentElement as _, Pixels, SharedString, StatefulInteractiveElement as _, Styled as _, TestSupportExt as _, Window, div, px};

use super::{BAR_BUTTON_ICON_SIZE, BAR_ICON_SIZE, BAR_LABEL_SIZE, LG, MD, SELECTED_OPACITY, SM, TOP_CONTROL, XS, floating};
use crate::phone::Ask;
use crate::phone::colors::Palette;

/// The size of a header's title (Sabra2's `titleLarge`).
const TITLE_SIZE: Pixels = px(18.);

/// A bottom bar's places: their height, the pill's room around them (wider at
/// its sides), and the gap before the round button, as tall as the pill.
const BAR_ITEM_HEIGHT: Pixels = px(47.);
const BAR_PILL_PADDING: Pixels = px(4.);
const BAR_PILL_SIDE: Pixels = px(7.);
const BAR_BUTTON_GAP: Pixels = px(12.);

/// A bar's badge: its height (and least width), the room at its sides, and
/// the size of its count.
const BADGE_HEIGHT: Pixels = px(16.);
const BADGE_PADDING: Pixels = px(4.);
const BADGE_TEXT_SIZE: Pixels = px(10.);

/// The size of the icon of a header's round button.
const HEADER_ICON_SIZE: Pixels = px(20.);

/// The top row, as Sabra2's: the way back (`back`) and what the screen does
/// (`end`) as round buttons, the screen's `title` between them.
pub(in crate::phone) fn header(back: Option<Button>, title: impl Into<SharedString>, end: Option<AnyElement>, p: &Palette) -> Div {
    h_flex()
        .flex_none()
        .px(MD)
        .py(SM)
        .gap(SM)
        .items_center()
        .children(back)
        .child(div().flex_1().min_w_0().px(LG).truncate().text_size(TITLE_SIZE).font_semibold().text_color(p.foreground).child(title.into()))
        .children(end)
}

/// The button back to the screen below.
pub(in crate::phone) fn back<T: EventEmitter<Ask>>(cx: &mut Context<T>) -> Button {
    let p = Palette::of(cx);
    header_button("back", IconName::ArrowLeft, &p).on_click(cx.listener(|_, _, _, cx| cx.emit(Ask::Back)))
}

/// The bottom bar of a page, as Sabra2's: its `items` on a floating pill, and
/// `button`, round and as tall, at its end.
pub(in crate::phone) fn bar(items: impl IntoIterator<Item = AnyElement>, button: AnyElement, p: &Palette) -> Div {
    let pill = floating(h_flex().flex_1().px(BAR_PILL_SIDE).py(BAR_PILL_PADDING).rounded_full(), p).children(items);
    h_flex().flex_none().px(LG).py(SM).gap(BAR_BUTTON_GAP).items_center().child(pill).child(button)
}

/// A place of a bottom bar, `id`, its `icon` over its `label`, in a capsule
/// when `selected`, with `badge` on its icon when given (how many changes),
/// doing `on_click` when tapped.
pub(in crate::phone) fn bar_item(
    id: impl Into<ElementId>,
    icon: IconName,
    label: &'static str,
    selected: bool,
    badge: Option<SharedString>,
    p: &Palette,
    on_click: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
) -> AnyElement {
    let color = if selected { p.foreground } else { p.muted_foreground };
    let weight = if selected { FontWeight::BOLD } else { FontWeight::MEDIUM };
    v_flex()
        .id(id)
        .flex_1()
        .h(BAR_ITEM_HEIGHT)
        .px(px(6.))
        .items_center()
        .justify_center()
        .gap(XS)
        .rounded_full()
        .cursor_pointer()
        .when(selected, |d| d.bg(p.foreground.opacity(SELECTED_OPACITY)))
        .child(div().relative().child(Icon::new(icon).with_size(BAR_ICON_SIZE).text_color(color)).children(badge.map(|count| self::badge(count, p))))
        .child(div().text_size(BAR_LABEL_SIZE).line_height(BAR_LABEL_SIZE).font_weight(weight).text_color(color).child(label))
        .on_click(on_click)
        .test_support()
        .into_any_element()
}

/// A count over the top end of a bar's icon, in a red pill.
fn badge(count: SharedString, p: &Palette) -> impl IntoElement {
    div()
        .id("bar-badge")
        .absolute()
        .top(-BADGE_HEIGHT / 2.)
        .left(BAR_ICON_SIZE - BADGE_HEIGHT / 2.)
        .h(BADGE_HEIGHT)
        .min_w(BADGE_HEIGHT)
        .px(BADGE_PADDING)
        .flex()
        .items_center()
        .justify_center()
        .rounded_full()
        .bg(p.danger)
        .text_size(BADGE_TEXT_SIZE)
        .line_height(BADGE_TEXT_SIZE)
        .font_weight(FontWeight::BOLD)
        .text_color(gpui_kit::white())
        .child(count)
        .test_support()
}

/// The round button at the end of a bottom bar, `id`, showing `icon`, doing
/// `on_click` when tapped.
pub(in crate::phone) fn bar_button(id: impl Into<ElementId>, icon: IconName, p: &Palette, on_click: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static) -> AnyElement {
    floating(div().id(id).flex_none().size(BAR_ITEM_HEIGHT + BAR_PILL_PADDING * 2.).flex().items_center().justify_center().rounded_full(), p)
        .cursor_pointer()
        .active(|d| d.bg(p.hover))
        .child(Icon::new(icon).with_size(BAR_BUTTON_ICON_SIZE).text_color(p.foreground))
        .on_click(on_click)
        .test_support()
        .into_any_element()
}

/// A round button of a header, `id`, showing `icon`, filled with the cards'
/// color, set on the button itself: a custom look fills with a fifth of its
/// color only.
pub(in crate::phone) fn header_button(id: impl Into<ElementId>, icon: IconName, p: &Palette) -> Button {
    let look = p.button.color(p.elevated).foreground(p.foreground).hover(p.hover).hover_foreground(p.foreground).active(p.hover);
    Button::new(id).icon(Icon::new(icon).with_size(HEADER_ICON_SIZE)).custom(look).bg(p.elevated).rounded(TOP_CONTROL / 2.).size(TOP_CONTROL).cursor_pointer()
}
