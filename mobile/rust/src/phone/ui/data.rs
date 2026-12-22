//! What the pages of a project of data show: the items of its tree, drawn as the desktop
//! draws them.

use code_code_core::plugin::view::ItemIcon;
use code_code_view_ui::icons::tree_icon;
use gpui_kit::component::{Icon, Sizable as _};
use gpui_kit::{Div, ParentElement as _, Styled as _, div};

use super::{ROW_ICON_CIRCLE, ROW_ICON_SIZE};

/// The tinted circle the row of an item drawn as `shape` starts with.
pub(in crate::phone) fn item_icon(shape: ItemIcon) -> Div {
    let (icon, color) = tree_icon(shape, false);
    let icon = Icon::new(icon).with_size(ROW_ICON_SIZE).text_color(color);
    div().size(ROW_ICON_CIRCLE).flex_none().flex().items_center().justify_center().rounded_full().bg(color.opacity(0.15)).child(icon)
}
