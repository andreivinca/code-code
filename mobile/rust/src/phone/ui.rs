//! What the phone's screens are made of: a header with a way back, rows to
//! tap in groups, cards of fields, notes, a bottom bar and the screen's frame,
//! measured as Sabra2's.

use agent_chat_ui::theme::Palette;
use code_code_core::plugin::FOLDER_KIND;
use gpui_kit::assets::IconName;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::input::{Input, InputState};
use gpui_kit::component::{Icon, Sizable as _, StyledExt as _, h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    AnyElement, App, BoxShadow, ClickEvent, Context, Div, ElementId, Entity, EventEmitter, FontWeight, Hsla, InteractiveElement as _, IntoElement, ParentElement as _, Pixels, SharedString,
    Stateful, StatefulInteractiveElement as _, Styled, TestSupportExt as _, Window, div, hsla, point, px, rgb,
};

use super::Ask;
use crate::assets;

/// Sabra2's spacing scale (its `SabraSpacing`): every padding and gap of the
/// phone's screens is one of these steps.
const XS: Pixels = px(4.);
const SM: Pixels = px(8.);
const MD: Pixels = px(12.);
const LG: Pixels = px(16.);
const XL: Pixels = px(24.);

/// The side of a header's round buttons (Sabra2's `kTopBarControl`).
const TOP_CONTROL: Pixels = px(44.);

/// The size of a header's title (Sabra2's `titleLarge`).
const TITLE_SIZE: Pixels = px(18.);

/// The size of a row's title (Sabra2's `titleSmall`) and of what is beside
/// and under it (its `bodyCompact`).
const ROW_TITLE_SIZE: Pixels = px(15.);
const ROW_DETAIL_SIZE: Pixels = px(13.);

/// The rounding of the small surfaces (a switch, a block of code), and of a
/// group of rows (Sabra2's grouped list) and a card of fields alike.
const CARD_RADIUS: Pixels = px(12.);
const GROUP_RADIUS: Pixels = px(20.);

/// The tinted circle a row starts with, and the icon in it.
const ROW_ICON_CIRCLE: Pixels = px(36.);
const ROW_ICON_SIZE: Pixels = px(18.);

/// Where the line between a group's rows starts: under the text, clear of the icon.
const HAIRLINE_INSET: Pixels = px(62.);

/// The height of the main button of a form.
const MAIN_BUTTON_HEIGHT: Pixels = px(48.);

/// How far above the bottom of the screen a toast floats.
const TOAST_BOTTOM: Pixels = px(48.);

/// The side of a project's tile, and of the icon in it.
const TILE_SIZE: Pixels = px(32.);
const TILE_ICON_SIZE: Pixels = px(16.);

/// A bottom bar's places: their height, the pill's room around them (wider at
/// its sides), and the gap before the round button, as tall as the pill.
const BAR_ITEM_HEIGHT: Pixels = px(47.);
const BAR_PILL_PADDING: Pixels = px(4.);
const BAR_PILL_SIDE: Pixels = px(7.);
const BAR_BUTTON_GAP: Pixels = px(12.);

/// The sizes of a bottom bar's icons and labels, and of its round button's icon.
const BAR_ICON_SIZE: Pixels = px(18.);
const BAR_LABEL_SIZE: Pixels = px(11.);
const BAR_BUTTON_ICON_SIZE: Pixels = px(22.);

/// How much of the foreground a chosen place of a bottom bar is filled with
/// (Sabra2's `floatingSelected`).
const SELECTED_OPACITY: f32 = 0.12;

/// The size of the icon of a header's round button.
const HEADER_ICON_SIZE: Pixels = px(20.);

/// The color of a folder's tile, the desktop's (`code-code-gui`'s `theme::FOLDER`).
const FOLDER_COLOR: u32 = 0xdcb67a;

/// How far in a row of a tree is for each folder it is in.
const TREE_INDENT: Pixels = px(16.);

/// The side of a tree's arrows, and of the room one takes in a row without.
const DISCLOSURE_SIZE: Pixels = px(14.);

/// The side of a switch's buttons, in the room around them.
const SWITCH_BUTTON: Pixels = px(36.);

/// The color of a project of a kind without its own, the desktop's accent.
const PROJECT_COLOR: u32 = 0x8f7fe5;

/// A screen: its header above what it shows, which scrolls.
pub(super) fn screen(id: &'static str, header: impl IntoElement, body: impl IntoElement) -> Div {
    v_flex().size_full().child(header).child(div().id(id).flex_1().min_h_0().overflow_y_scroll().child(body))
}

/// The top row, as Sabra2's: the way back (`back`) and what the screen does
/// (`end`) as round buttons, the screen's `title` between them.
pub(super) fn header(back: Option<Button>, title: impl Into<SharedString>, end: Option<AnyElement>, p: &Palette) -> Div {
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
pub(super) fn back<T: EventEmitter<Ask>>(cx: &mut Context<T>) -> Button {
    let p = Palette::of(cx);
    header_button("back", IconName::ArrowLeft, &p).on_click(cx.listener(|_, _, _, cx| cx.emit(Ask::Back)))
}

/// A row of a group, `id`, its `icon` in a tinted circle, saying `title`
/// with `detail` beside it in `detail_color`, doing `on_click` when tapped.
pub(super) fn row(
    id: impl Into<ElementId>,
    icon: IconName,
    title: impl Into<SharedString>,
    (detail, detail_color): (impl Into<SharedString>, Hsla),
    p: &Palette,
    on_click: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
) -> AnyElement {
    let circle = div().size(ROW_ICON_CIRCLE).flex_none().flex().items_center().justify_center().rounded_full().bg(p.info.opacity(0.15)).child(Icon::new(icon).with_size(ROW_ICON_SIZE).text_color(p.info));
    h_flex()
        .id(id)
        .px(LG)
        .py(MD)
        .gap(MD)
        .items_center()
        .cursor_pointer()
        .active(|d| d.bg(p.hover))
        .child(circle)
        .child(div().flex_1().min_w_0().truncate().text_size(ROW_TITLE_SIZE).font_weight(FontWeight::MEDIUM).child(title.into()))
        .child(self::detail(detail, detail_color).flex_none())
        .on_click(on_click)
        .test_support()
        .into_any_element()
}

/// What a row says beside its title, in `color`.
pub(super) fn detail(text: impl Into<SharedString>, color: Hsla) -> Div {
    div().text_size(ROW_DETAIL_SIZE).text_color(color).child(text.into())
}

/// The rows of a tree on one rounded surface, as a group without the lines
/// between them, as the desktop's trees show their rows.
pub(super) fn tree(rows: impl IntoIterator<Item = AnyElement>, p: &Palette) -> Div {
    v_flex().py(XS).rounded(GROUP_RADIUS).bg(p.elevated).overflow_hidden().children(rows)
}

/// A row of a tree, `id`, `depth` folders in, as tall as a finger needs;
/// what it shows and does is its maker's.
pub(super) fn tree_row(id: impl Into<ElementId>, depth: usize, p: &Palette) -> Stateful<Div> {
    h_flex()
        .id(id)
        .min_h(p.touch)
        .pl(LG + TREE_INDENT * depth as f32)
        .pr(LG)
        .gap(SM)
        .items_center()
        .text_size(ROW_TITLE_SIZE)
        .cursor_pointer()
        .active(|d| d.bg(p.hover))
}

/// The arrow of a tree's folder whose rows show (`expanded`) or not, or the
/// room it takes in the row of a file (`None`), as the desktop's trees have it.
pub(super) fn disclosure(expanded: Option<bool>, p: &Palette) -> AnyElement {
    let Some(expanded) = expanded else {
        return div().w(DISCLOSURE_SIZE).flex_none().into_any_element();
    };
    let icon = if expanded { IconName::ChevronDown } else { IconName::ChevronRight };
    Icon::new(icon).with_size(DISCLOSURE_SIZE).flex_none().text_color(p.muted_foreground).into_any_element()
}

/// The icon of a tree's folder, open while its rows show (`expanded`), in
/// the desktop's folder color.
pub(super) fn folder_icon(expanded: bool) -> Icon {
    let icon = if expanded { IconName::FolderOpen } else { IconName::Folder };
    Icon::new(icon).with_size(ROW_ICON_SIZE).flex_none().text_color(rgb(FOLDER_COLOR))
}

/// A switch between ways to show the same things, as the desktop's button
/// groups: its `buttons` (each a [`switch_button`]) side by side.
pub(super) fn switch(buttons: impl IntoIterator<Item = AnyElement>, p: &Palette) -> Div {
    h_flex().flex_none().p(XS).gap(XS).rounded(CARD_RADIUS).bg(p.elevated).children(buttons)
}

/// A button of a [`switch`], `id`, showing `icon`, filled while `chosen`,
/// doing `on_click` when tapped.
pub(super) fn switch_button(id: impl Into<ElementId>, icon: IconName, chosen: bool, p: &Palette, on_click: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static) -> AnyElement {
    let color = if chosen { p.foreground } else { p.muted_foreground };
    div()
        .id(id)
        .size(SWITCH_BUTTON)
        .flex()
        .items_center()
        .justify_center()
        .rounded(SM)
        .cursor_pointer()
        .when(chosen, |d| d.bg(p.foreground.opacity(SELECTED_OPACITY)))
        .child(Icon::new(icon).with_size(BAR_ICON_SIZE).text_color(color))
        .on_click(on_click)
        .test_support()
        .into_any_element()
}

/// `rows` on one rounded surface, a line between each two, as Sabra2's
/// grouped lists show them.
pub(super) fn group(rows: impl IntoIterator<Item = AnyElement>, p: &Palette) -> Div {
    let mut lined = Vec::new();
    for row in rows {
        if !lined.is_empty() {
            lined.push(div().ml(HAIRLINE_INSET).h_px().bg(p.border).into_any_element());
        }
        lined.push(row);
    }
    v_flex().rounded(GROUP_RADIUS).bg(p.elevated).overflow_hidden().children(lined)
}

/// A page of groups, one under the other, clear of the screen's sides.
pub(super) fn page() -> Div {
    v_flex().px(LG).pt(SM).pb(XL).gap(XL)
}

/// A card of fields, rounded as the groups of rows are.
pub(super) fn card(p: &Palette) -> Div {
    v_flex().rounded(GROUP_RADIUS).bg(p.elevated).overflow_hidden()
}

/// A field of a card: what it is (`label`) over its `input`, under a line
/// from the field above unless it is the `first`.
pub(super) fn field(label: &'static str, input: &Entity<InputState>, first: bool, p: &Palette) -> Div {
    v_flex()
        .ml(LG)
        .pr(LG)
        .pt(MD)
        .pb(XS)
        .when(!first, |d| d.border_t_1().border_color(p.border))
        .child(div().text_size(ROW_DETAIL_SIZE).text_color(p.muted_foreground).child(label))
        .child(Input::new(input).appearance(false).text_size(ROW_TITLE_SIZE))
}

/// A note under a group, saying `text`.
pub(super) fn footnote(text: impl Into<SharedString>, p: &Palette) -> Div {
    div().px(LG).pt(SM).text_size(ROW_DETAIL_SIZE).text_color(p.muted_foreground).child(text.into())
}

/// The main button of a form, `id`, saying `label`, as wide as the page.
pub(super) fn main_button(id: impl Into<ElementId>, label: impl Into<SharedString>) -> Button {
    Button::new(id).label(label.into()).primary().w_full().h(MAIN_BUTTON_HEIGHT).cursor_pointer()
}

/// The rounded square a project's row starts with, as the desktop's Projects
/// panel draws it: the icon of the project's `kind` in its color, on a tint of it.
pub(super) fn tile(kind: &str) -> Div {
    let color: Hsla = rgb(match kind {
        "rust" => 0xe8936f,
        "nodejs" => 0x8fcf6e,
        "go" => 0x79c6e6,
        FOLDER_KIND => FOLDER_COLOR,
        _ => PROJECT_COLOR,
    })
    .into();
    let icon = match assets::project_icon(kind) {
        Some(path) => Icon::default().path(path),
        None => Icon::new(IconName::Folder),
    };
    div().size(TILE_SIZE).flex_none().flex().items_center().justify_center().rounded(px(8.)).bg(color.opacity(0.16)).child(icon.with_size(TILE_ICON_SIZE).text_color(color))
}

/// A section's title, above its rows (Sabra2's group label).
pub(super) fn section(title: impl Into<SharedString>, p: &Palette) -> Div {
    div().px(XS).pt(LG).pb(SM).text_size(ROW_TITLE_SIZE).font_semibold().text_color(p.foreground).child(title.into())
}

/// A note in `color`, saying `text`.
pub(super) fn note(text: impl Into<SharedString>, color: Hsla, p: &Palette) -> Div {
    div().px(p.gutter).py(SM).text_size(ROW_DETAIL_SIZE).text_color(color).child(text.into())
}

/// Text to compare or copy, in the code font.
pub(super) fn code(text: impl Into<SharedString>, p: &Palette) -> Div {
    div().p(MD).rounded(CARD_RADIUS).bg(p.elevated).font_family(p.mono.clone()).text_size(p.mono_size).child(text.into())
}

/// A button the width of the screen, `id`, saying `label`; `primary` for the
/// screen's main action.
pub(super) fn action(id: impl Into<ElementId>, label: impl Into<SharedString>, primary: bool, p: &Palette) -> Button {
    Button::new(id)
        .label(label.into())
        .h(p.touch)
        .cursor_pointer()
        .map(|button| if primary { button.primary() } else { button.outline() })
}

/// Where actions go, one under the other.
pub(super) fn actions() -> Div {
    v_flex().gap(SM)
}

/// The bottom bar of a page, as Sabra2's: its `items` on a floating pill, and
/// `button`, round and as tall, at its end.
pub(super) fn bar(items: impl IntoIterator<Item = AnyElement>, button: AnyElement, p: &Palette) -> Div {
    let pill = floating(h_flex().flex_1().px(BAR_PILL_SIDE).py(BAR_PILL_PADDING).rounded_full(), p).children(items);
    h_flex().flex_none().px(LG).py(SM).gap(BAR_BUTTON_GAP).items_center().child(pill).child(button)
}

/// A place of a bottom bar, `id`, its `icon` over its `label`, in a capsule
/// when `selected`, doing `on_click` when tapped.
pub(super) fn bar_item(
    id: impl Into<ElementId>,
    icon: IconName,
    label: &'static str,
    selected: bool,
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
        .child(Icon::new(icon).with_size(BAR_ICON_SIZE).text_color(color))
        .child(div().text_size(BAR_LABEL_SIZE).line_height(BAR_LABEL_SIZE).font_weight(weight).text_color(color).child(label))
        .on_click(on_click)
        .test_support()
        .into_any_element()
}

/// The round button at the end of a bottom bar, `id`, showing `icon`, doing
/// `on_click` when tapped.
pub(super) fn bar_button(id: impl Into<ElementId>, icon: IconName, p: &Palette, on_click: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static) -> AnyElement {
    floating(div().id(id).flex_none().size(BAR_ITEM_HEIGHT + BAR_PILL_PADDING * 2.).flex().items_center().justify_center().rounded_full(), p)
        .cursor_pointer()
        .active(|d| d.bg(p.hover))
        .child(Icon::new(icon).with_size(BAR_BUTTON_ICON_SIZE).text_color(p.foreground))
        .on_click(on_click)
        .test_support()
        .into_any_element()
}

/// `element` as Sabra2 floats a surface over the page: lifted, with a soft shadow.
fn floating<E: Styled>(element: E, p: &Palette) -> E {
    element.bg(p.elevated).shadow(vec![BoxShadow { color: hsla(0., 0., 0., 0.4), offset: point(px(0.), px(4.)), blur_radius: px(16.), spread_radius: px(0.), inset: false }])
}

/// A round button of a header, `id`, showing `icon`.
pub(super) fn header_button(id: impl Into<ElementId>, icon: IconName, p: &Palette) -> Button {
    let look = p.ghost.color(p.elevated).foreground(p.foreground).hover(p.hover).hover_foreground(p.foreground).active(p.hover);
    Button::new(id).icon(Icon::new(icon).with_size(HEADER_ICON_SIZE)).custom(look).rounded(TOP_CONTROL / 2.).size(TOP_CONTROL).cursor_pointer()
}

/// A short message, `id`, floating over the bottom of the screen, as the
/// phone's own toasts do, clear of the `covered` bottom the system draws over.
pub(super) fn toast(id: &'static str, text: impl Into<SharedString>, covered: Pixels, p: &Palette) -> Div {
    let message = floating(div().id(id).px(LG).py(SM).rounded_full(), p).text_sm().text_color(p.foreground).child(text.into()).test_support();
    h_flex().absolute().left_0().right_0().bottom(covered + TOAST_BOTTOM).justify_center().child(message)
}
