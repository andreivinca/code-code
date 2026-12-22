//! The rows of the trees (Solution Explorer, Changes): one height, one indent.

use std::collections::HashSet;

use gpui_kit::component::list::ListItem;
use gpui_kit::component::tree::{TreeEntry, TreeItem};
use gpui_kit::component::{Icon, IconName, Sizable as _};
use gpui_kit::*;

/// The height of a row.
pub const ROW_HEIGHT: Pixels = px(22.);
/// The space before the rows of a tree's first level.
const INSET: Pixels = px(4.);
/// How much further in the rows of each level start than those of the level around it.
const INDENT: Pixels = px(14.);
/// The width of a row's arrow, kept free in the rows that have none.
const ARROW_WIDTH: Pixels = px(12.);

/// A row at the entry's depth; add its content and handlers.
pub fn row(ix: usize, entry: &TreeEntry) -> ListItem {
    ListItem::new(ix).h(ROW_HEIGHT).py_0().pl(indent(entry.depth()))
}

/// Where the rows `depth` levels into a tree start.
pub fn indent(depth: usize) -> Pixels {
    INSET + INDENT * depth
}

/// The arrow that shows whether a folder is open, or the space it would take.
pub fn chevron(entry: &TreeEntry, color: Hsla) -> AnyElement {
    disclosure(entry.is_folder().then(|| entry.is_expanded()), color)
}

/// The arrow of a row whose children show (`expanded`) or not, or the space it would
/// take in a row that has none (`None`).
pub fn disclosure(expanded: Option<bool>, color: Hsla) -> AnyElement {
    let Some(expanded) = expanded else {
        return div().w(ARROW_WIDTH).flex_none().into_any_element();
    };
    Icon::new(chevron_icon(expanded)).xsmall().flex_none().text_color(color).into_any_element()
}

/// The arrow of a row whose children show (`expanded`) or not.
pub fn chevron_icon(expanded: bool) -> IconName {
    if expanded {
        IconName::ChevronDown
    } else {
        IconName::ChevronRight
    }
}

/// The icon of a folder row: open while its children show.
pub fn folder_icon(entry: &TreeEntry) -> IconName {
    if entry.is_expanded() {
        IconName::FolderOpen
    } else {
        IconName::Folder
    }
}

/// The ids of the open rows among `items`, so new rows can keep them open.
pub fn expanded_ids(items: &[TreeItem]) -> HashSet<String> {
    let mut expanded = HashSet::new();
    for item in items {
        if item.is_expanded() {
            expanded.insert(item.id.to_string());
        }
        expanded.extend(expanded_ids(&item.children));
    }
    expanded
}
