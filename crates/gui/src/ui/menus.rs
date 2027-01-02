//! Entries several context menus share.

use std::path::PathBuf;

use code_code_touch_kit::menu_entry;
use gpui_kit::assets::IconName;
use gpui_kit::component::menu::PopupMenu;
use gpui_kit::*;

/// After a separator, what a menu offers for a file or folder: Copy Full Path and, when
/// it is on this machine (`here`), Open Containing Folder. `path` says where it is when
/// an entry is chosen; `None` when it is gone by then.
pub fn path_items(menu: PopupMenu, path: impl Fn(&App) -> Option<PathBuf> + Clone + 'static, here: bool) -> PopupMenu {
    let (copied, revealed) = (path.clone(), path);
    let menu = menu.separator().item(menu_entry("Copy Full Path", IconName::ClipboardCopy).on_click(move |_, _, cx| {
        if let Some(path) = copied(cx) {
            cx.write_to_clipboard(ClipboardItem::new_string(path.display().to_string()));
        }
    }));
    if !here {
        return menu;
    }
    menu.item(menu_entry("Open Containing Folder", IconName::FolderOpen).on_click(move |_, _, cx| {
        if let Some(path) = revealed(cx) {
            cx.reveal_path(&path);
        }
    }))
}
