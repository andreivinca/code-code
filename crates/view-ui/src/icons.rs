//! The icons of the items of a plugin's tree, and of what can be done with them.

use code_code_core::plugin::view::{ActionIcon, ItemIcon};
use gpui_kit::assets::IconName;
use gpui_kit::{Hsla, rgb};

use crate::colors;

/// Icon and color of an item of a plugin's tree, by the shape its plugin picked; a
/// folder is open while `expanded`.
pub fn tree_icon(shape: ItemIcon, expanded: bool) -> (IconName, Hsla) {
    let (icon, hex) = match shape {
        ItemIcon::Database => (IconName::Database, colors::ACCENT),
        ItemIcon::Folder if expanded => (IconName::FolderOpen, colors::FOLDER),
        ItemIcon::Folder => (IconName::Folder, colors::FOLDER),
        ItemIcon::Table => (IconName::Table, colors::RENAMED),
        ItemIcon::Eye => (IconName::Eye, colors::ADDED),
        ItemIcon::Workflow => (IconName::Workflow, 0xc586c0),
        ItemIcon::Function => (IconName::SquareFunction, 0xc586c0),
        ItemIcon::Column => (IconName::Columns3, colors::FILE),
        ItemIcon::Key => (IconName::KeyRound, colors::MODIFIED),
        ItemIcon::Link => (IconName::Link, colors::RENAMED),
        ItemIcon::List => (IconName::ListOrdered, colors::FILE),
        ItemIcon::Other => (IconName::File, colors::FILE),
    };
    (icon, rgb(hex).into())
}

/// The icon of what can be done with an item of a plugin's tree, by the shape its plugin picked.
pub fn action_icon(shape: ActionIcon) -> IconName {
    match shape {
        ActionIcon::Rows => IconName::Table,
        ActionIcon::Edit => IconName::Pencil,
        ActionIcon::Design => IconName::PencilRuler,
        ActionIcon::Query => IconName::FilePlus,
        ActionIcon::Script => IconName::FileCode,
        ActionIcon::Refresh => IconName::RefreshCw,
        ActionIcon::Other => IconName::CirclePlay,
    }
}
