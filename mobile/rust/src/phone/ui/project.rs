//! What a project's pages show: its tile, trees of its files and folders,
//! and switches between ways to show them, as the desktop's.

use std::collections::HashMap;

use code_code_core::plugin::FOLDER_KIND;
use code_code_touch_kit::card;
use code_code_view_ui::colors::TEST_MACHINE;
use gpui_kit::assets::IconName;
use gpui_kit::component::{Icon, Sizable as _, h_flex};
use gpui_kit::{AnyElement, Div, ElementId, Hsla, InteractiveElement as _, IntoElement, ParentElement as _, Pixels, Stateful, StatefulInteractiveElement as _, Styled as _, Window, div, px, rgb};

use super::{ICON_SIZE, LG, ROW_DETAIL_SIZE, ROW_ICON_SIZE, ROW_TITLE_SIZE, SM, XS};
use crate::assets;
use crate::phone::colors::Palette;

/// The side of a project's tile.
const TILE_SIZE: Pixels = px(32.);

/// The color of a folder's tile, the desktop's (`code-code-gui`'s `theme::FOLDER`).
const FOLDER_COLOR: u32 = 0xdcb67a;

/// How far in a row of a tree is for each folder it is in.
const TREE_INDENT: Pixels = px(16.);

/// The side of a tree's arrows, and of the room one takes in a row without.
const DISCLOSURE_SIZE: Pixels = px(14.);

/// The color of a project of a kind without its own, the desktop's accent.
const PROJECT_COLOR: u32 = 0x8f7fe5;

/// The list of a tree's rows on one rounded surface, as a group without the
/// lines between them, as the desktop's trees show their rows.
pub(in crate::phone) fn tree(rows: impl IntoElement, p: &Palette) -> Div {
    card(p.elevated).py(XS).child(rows)
}

/// Which of the rows of a tree needs the most room, by how many folders in
/// each is, its title and the detail beside it. It adds up the widths of
/// their letters, as laying out thousands of rows would take too long.
pub(in crate::phone) fn widest_tree_row<'a>(rows: impl Iterator<Item = (usize, &'a str, &'a str)>, window: &Window) -> Option<usize> {
    let font = window.text_system().resolve_font(&window.text_style().font());
    let mut advances: HashMap<char, f32> = HashMap::new();
    let mut ems = |text: &str| -> f32 {
        text.chars()
            .map(|letter| *advances.entry(letter).or_insert_with(|| window.text_system().advance(font, px(1.), letter).map_or(1., |size| size.width.as_f32())))
            .sum()
    };
    rows.map(|(depth, title, detail)| TREE_INDENT * depth as f32 + ROW_TITLE_SIZE * ems(title) + ROW_DETAIL_SIZE * ems(detail))
        .enumerate()
        .max_by(|(_, a), (_, b)| a.as_f32().total_cmp(&b.as_f32()))
        .map(|(ix, _)| ix)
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
    let icon = if expanded {
        IconName::ChevronDown
    } else {
        IconName::ChevronRight
    };
    Icon::new(icon).with_size(DISCLOSURE_SIZE).flex_none().text_color(p.muted_foreground).into_any_element()
}

/// The icon of a tree's folder, open while its rows show (`expanded`), in
/// the desktop's folder color.
pub(in crate::phone) fn folder_icon(expanded: bool) -> Icon {
    let icon = if expanded {
        IconName::FolderOpen
    } else {
        IconName::Folder
    };
    Icon::new(icon).with_size(ROW_ICON_SIZE).flex_none().text_color(rgb(FOLDER_COLOR))
}

/// The rounded square a project's row starts with, as the desktop's Projects
/// panel draws it: the icon of the project's `kind` in its color, on a tint of it.
pub(in crate::phone) fn tile(kind: &str) -> Div {
    let color: Hsla = rgb(match kind {
        FOLDER_KIND => FOLDER_COLOR,
        kind => assets::look(kind).and_then(|known| known.color).unwrap_or(PROJECT_COLOR),
    })
    .into();
    let icon = match assets::project_icon(kind) {
        Some(path) => Icon::default().path(path),
        None if kind == code_code_core::plugin::make::KIND => Icon::new(IconName::SquareTerminal),
        None => Icon::new(IconName::Folder),
    };
    square(icon, color)
}

/// The tile of a copy tests run on: the tests' mark, as the desktop's row has it.
pub(in crate::phone) fn tests_tile() -> Div {
    square(Icon::new(IconName::FlaskConical), rgb(TEST_MACHINE).into())
}

/// A tile's square: `icon` in `color`, on a tint of it.
fn square(icon: Icon, color: Hsla) -> Div {
    div().size(TILE_SIZE).flex_none().flex().items_center().justify_center().rounded(px(8.)).bg(color.opacity(0.16)).child(icon.with_size(ICON_SIZE).text_color(color))
}
