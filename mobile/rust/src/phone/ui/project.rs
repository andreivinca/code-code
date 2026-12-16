//! What a project's pages show: its tile, trees of its files and folders,
//! and switches between ways to show them, as the desktop's.

use code_code_core::plugin::{FOLDER_KIND, icons};
use code_code_touch_kit::GROUP_RADIUS;
use gpui_kit::assets::IconName;
use gpui_kit::component::{Icon, Sizable as _, h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{AnyElement, App, ClickEvent, Div, ElementId, Hsla, InteractiveElement as _, IntoElement, ParentElement as _, Pixels, Stateful, StatefulInteractiveElement as _, Styled as _, TestSupportExt as _, Window, div, px, rgb};

use super::{BAR_ICON_SIZE, CARD_RADIUS, LG, ROW_ICON_SIZE, ROW_TITLE_SIZE, SELECTED_OPACITY, SM, TOP_CONTROL, XS};
use crate::assets;
use crate::phone::colors::Palette;

/// The side of a project's tile, and of the icon in it.
const TILE_SIZE: Pixels = px(32.);
const TILE_ICON_SIZE: Pixels = px(16.);

/// The color of a folder's tile, the desktop's (`code-code-gui`'s `theme::FOLDER`).
const FOLDER_COLOR: u32 = 0xdcb67a;

/// How far in a row of a tree is for each folder it is in.
const TREE_INDENT: Pixels = px(16.);

/// The side of a tree's arrows, and of the room one takes in a row without.
const DISCLOSURE_SIZE: Pixels = px(14.);

/// The side of a switch's buttons, in the room around them; each takes taps
/// as wide as a header's round buttons (`TOP_CONTROL`).
const SWITCH_BUTTON: Pixels = px(36.);

/// The color of a project of a kind without its own, the desktop's accent.
const PROJECT_COLOR: u32 = 0x8f7fe5;

/// The rows of a tree on one rounded surface, as a group without the lines
/// between them, as the desktop's trees show their rows.
pub(in crate::phone) fn tree(rows: impl IntoIterator<Item = AnyElement>, p: &Palette) -> Div {
    v_flex().py(XS).rounded(GROUP_RADIUS).bg(p.elevated).overflow_hidden().children(rows)
}

/// A row of a tree, `id`, `depth` folders in, as tall as a finger needs;
/// what it shows and does is its maker's.
pub(in crate::phone) fn tree_row(id: impl Into<ElementId>, depth: usize, p: &Palette) -> Stateful<Div> {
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
pub(in crate::phone) fn disclosure(expanded: Option<bool>, p: &Palette) -> AnyElement {
    let Some(expanded) = expanded else {
        return div().w(DISCLOSURE_SIZE).flex_none().into_any_element();
    };
    let icon = if expanded { IconName::ChevronDown } else { IconName::ChevronRight };
    Icon::new(icon).with_size(DISCLOSURE_SIZE).flex_none().text_color(p.muted_foreground).into_any_element()
}

/// The icon of a tree's folder, open while its rows show (`expanded`), in
/// the desktop's folder color.
pub(in crate::phone) fn folder_icon(expanded: bool) -> Icon {
    let icon = if expanded { IconName::FolderOpen } else { IconName::Folder };
    Icon::new(icon).with_size(ROW_ICON_SIZE).flex_none().text_color(rgb(FOLDER_COLOR))
}

/// A switch between ways to show the same things, as the desktop's button
/// groups: its `buttons` (each a [`switch_button`]) side by side.
pub(in crate::phone) fn switch(buttons: impl IntoIterator<Item = AnyElement>, p: &Palette) -> Div {
    h_flex().flex_none().rounded(CARD_RADIUS).bg(p.elevated).children(buttons)
}

/// A button of a [`switch`], `id`, showing `icon`, filled while `chosen`,
/// doing `on_click` when tapped.
pub(in crate::phone) fn switch_button(id: impl Into<ElementId>, icon: IconName, chosen: bool, p: &Palette, on_click: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static) -> AnyElement {
    let color = if chosen { p.foreground } else { p.muted_foreground };
    let shown = div()
        .size(SWITCH_BUTTON)
        .flex()
        .items_center()
        .justify_center()
        .rounded(SM)
        .when(chosen, |d| d.bg(p.foreground.opacity(SELECTED_OPACITY)))
        .child(Icon::new(icon).with_size(BAR_ICON_SIZE).text_color(color));
    div().id(id).size(TOP_CONTROL).flex().items_center().justify_center().cursor_pointer().child(shown).on_click(on_click).test_support().into_any_element()
}

/// The rounded square a project's row starts with, as the desktop's Projects
/// panel draws it: the icon of the project's `kind` in its color, on a tint of it.
pub(in crate::phone) fn tile(kind: &str) -> Div {
    let color: Hsla = rgb(match kind {
        FOLDER_KIND => FOLDER_COLOR,
        kind => icons::of(kind).and_then(|known| known.color).unwrap_or(PROJECT_COLOR),
    })
    .into();
    let icon = match assets::project_icon(kind) {
        Some(path) => Icon::default().path(path),
        None => Icon::new(IconName::Folder),
    };
    div().size(TILE_SIZE).flex_none().flex().items_center().justify_center().rounded(px(8.)).bg(color.opacity(0.16)).child(icon.with_size(TILE_ICON_SIZE).text_color(color))
}
