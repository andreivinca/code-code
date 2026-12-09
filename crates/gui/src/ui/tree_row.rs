//! The rows of the trees (Solution Explorer, Changes): one height, one indent.

use gpui_kit::component::list::ListItem;
use gpui_kit::component::tree::TreeEntry;
use gpui_kit::component::{Icon, IconName, Sizable as _};
use gpui_kit::*;

/// A row at the entry's depth; add its content and handlers.
pub fn row(ix: usize, entry: &TreeEntry) -> ListItem {
    ListItem::new(ix).h(px(22.)).py_0().pl(px(4.) + px(14.) * entry.depth())
}

/// The arrow that shows whether a folder is open, or the space it would take.
pub fn chevron(entry: &TreeEntry, color: Hsla) -> AnyElement {
    if entry.is_folder() {
        Icon::new(if entry.is_expanded() { IconName::ChevronDown } else { IconName::ChevronRight })
            .xsmall()
            .text_color(color)
            .into_any_element()
    } else {
        div().w(px(12.)).into_any_element()
    }
}
