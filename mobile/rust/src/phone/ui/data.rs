//! What the pages of a project of data show: the shapes of its tree's items, as the
//! desktop draws them, and pills to pick one of its results.

use code_code_core::plugin::view::ItemIcon;
use gpui_kit::assets::IconName;
use gpui_kit::base::{Tab, Tabs};
use gpui_kit::component::{Icon, Sizable as _};
use gpui_kit::{AnyElement, App, ClickEvent, Div, ElementId, Hsla, InteractiveElement as _, IntoElement, ParentElement as _, Pixels, SharedString, StatefulInteractiveElement as _, Styled as _, Window, div, px, rgb};
use gpui_kit_material::components::Ripple;

use super::{LG, ROW_DETAIL_SIZE, ROW_ICON_CIRCLE, ROW_ICON_SIZE, SM};
use crate::phone::colors::Palette;

/// The height of a pill, near a finger's.
const PILL_HEIGHT: Pixels = px(36.);

/// The icon and the color of an item of a tree drawn as `shape`, the desktop's
/// (`code-code-gui`'s `tree_icon`).
pub(in crate::phone) fn item_shape(shape: ItemIcon) -> (IconName, Hsla) {
    let (icon, color) = match shape {
        ItemIcon::Database => (IconName::Database, 0x8f7fe5),
        ItemIcon::Folder => (IconName::Folder, 0xdcb67a),
        ItemIcon::Table => (IconName::Table, 0x6fa8dc),
        ItemIcon::Eye => (IconName::Eye, 0x73c991),
        ItemIcon::Workflow => (IconName::Workflow, 0xc586c0),
        ItemIcon::Function => (IconName::SquareFunction, 0xc586c0),
        ItemIcon::Column => (IconName::Columns3, 0xc5c5c5),
        ItemIcon::Key => (IconName::KeyRound, 0xe2c08d),
        ItemIcon::Link => (IconName::Link, 0x6fa8dc),
        ItemIcon::List => (IconName::ListOrdered, 0xc5c5c5),
        ItemIcon::Other => (IconName::File, 0xc5c5c5),
    };
    (icon, rgb(color).into())
}

/// The tinted circle the row of an item drawn as `shape` starts with.
pub(in crate::phone) fn item_icon(shape: ItemIcon) -> Div {
    let (icon, color) = item_shape(shape);
    let icon = Icon::new(icon).with_size(ROW_ICON_SIZE).text_color(color);
    div().size(ROW_ICON_CIRCLE).flex_none().flex().items_center().justify_center().rounded_full().bg(color.opacity(0.15)).child(icon)
}

/// One of the things a row of pills picks among.
pub(in crate::phone) struct Pill {
    pub id: ElementId,
    pub label: SharedString,
    pub color: Hsla,
    /// Which it is, from 1, and of how many.
    pub place: (usize, usize),
    pub selected: bool,
}

pub(in crate::phone) fn pill(pill: Pill, p: &Palette, on_click: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static) -> AnyElement {
    let Pill { id, label, color, place: (index, count), selected } = pill;
    let (hover, elevated) = (p.hover, p.elevated);
    let tab = Tab::new(id.clone())
        .accessibility_label(label.clone())
        .set_position(index, count)
        .selected(selected)
        .flex_none()
        .h(PILL_HEIGHT)
        .px(LG)
        .rounded_full()
        .bg(elevated)
        .styles(|styles| styles.selected(|style| style.bg(hover)))
        .cursor_pointer()
        .text_size(ROW_DETAIL_SIZE)
        .text_color(color)
        .child(label)
        .on_click(on_click);
    Ripple::new((id, "ripple"), tab).round().ink(p.foreground.into()).into_any_element()
}

/// `pills` in a row named `label`, which scrolls sideways when they don't fit.
pub(in crate::phone) fn pills(id: &'static str, label: &'static str, pills: impl IntoIterator<Item = AnyElement>, p: &Palette) -> impl IntoElement {
    let tabs = Tabs::new(id).aria_label(label).flex().flex_none().gap(SM).children(pills);
    div().id((ElementId::from(id), "row")).flex_none().overflow_x_scroll().restrict_scroll_to_axis().px(p.gutter).pb(SM).child(tabs)
}
