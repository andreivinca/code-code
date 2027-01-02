//! The Solution Explorer as a workspace shows it: the engine's scan of the
//! project made into tree rows, drawing them, and what clicking and
//! right-clicking them does.

mod edit;

use std::collections::HashSet;
use std::path::{Path, PathBuf};

use code_code_core::explorer::{self, Node, NodeKind};
use code_code_core::plugin::{RowAction, RowCommand};
use code_code_core::state::RightPanelTab;
use code_code_core::workspace::Command;
use code_code_touch_kit::menu_entry;
use gpui_kit::assets::IconName as AssetIcon;
use gpui_kit::component::input::Input;
use gpui_kit::component::list::ListItem;
use gpui_kit::component::tree::{TreeItem, TreeState, tree};
use gpui_kit::component::{ActiveTheme as _, Icon, IconName, Sizable as _, h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use crate::workspace::WorkspaceView;
use crate::workspace::actions::{CopyInExplorer, DeleteInExplorer, OpenInExplorer, PasteInExplorer, RenameInExplorer};
use crate::theme;
use crate::ui::{buttons, icons, menus, panel_header, tree_row};
use edit::{DraggedEntry, Naming};

/// The Solution Explorer's tree: the rows made from the engine's last scan.
pub(in crate::workspace) struct ExplorerTree {
    pub(in crate::workspace) state: Entity<TreeState>,
    items: Vec<TreeItem>,
    /// The scan the rows were made from (0 before the first one arrived).
    revision: u64,
    /// The row whose name is being typed: a rename, or a new file or folder.
    pub(in crate::workspace) naming: Option<Naming>,
    /// The file Copy took, for Paste.
    pub(in crate::workspace) copied: Option<PathBuf>,
}

impl ExplorerTree {
    pub(in crate::workspace) fn new(cx: &mut App) -> Self {
        Self { state: cx.new(|cx| TreeState::new(cx)), items: Vec::new(), revision: 0, naming: None, copied: None }
    }

    /// Make the rows again from `root`, with the items in `expanded` open.
    fn show(&mut self, root: &Node, expanded: &HashSet<String>, cx: &mut App) {
        let items = match self.naming.as_ref().and_then(Naming::placeholder) {
            Some((parent, placeholder)) => {
                let mut root = root.clone();
                explorer::insert_first(&mut root, parent, placeholder);
                vec![to_tree_items(&root, expanded)]
            }
            None => vec![to_tree_items(root, expanded)],
        };
        self.items = items.clone();
        self.state.update(cx, |t, cx| t.set_items(items, cx));
    }

    /// The ids of the rows open now.
    fn expanded(&self) -> HashSet<String> {
        tree_row::expanded_ids(&self.items)
    }
}

impl WorkspaceView {
    /// The explorer's name: Visual Studio's for a solution, VS Code's for a folder.
    pub(in crate::workspace) fn explorer_title(&self) -> String {
        self.model.read().project_info().map_or_else(|| "Explorer".to_string(), |project| project.explorer_title.clone())
    }

    /// Show the engine's new scan of the project's files when one arrived,
    /// keeping open folders open, and search its files again.
    pub(in crate::workspace) fn sync_explorer(&mut self, cx: &mut Context<Self>) {
        let workspace = self.model.read();
        let revision = workspace.explorer_revision();
        let Some(root) = workspace.explorer().filter(|_| revision != self.explorer.revision) else {
            return;
        };
        let expanded = if self.explorer.revision == 0 {
            let mut expanded = HashSet::new();
            explorer::default_expanded(root, &mut expanded);
            expanded
        } else {
            self.explorer.expanded()
        };
        self.explorer.revision = revision;
        self.search.update(cx, |s, cx| s.refresh(cx));
        self.explorer.show(root, &expanded, cx);
    }

    /// Make the rows again, keeping open what is open, and opening `expand` too.
    pub(in crate::workspace) fn refresh_explorer(&mut self, expand: Option<&str>, cx: &mut App) {
        let workspace = self.model.read();
        let Some(root) = workspace.explorer() else {
            return;
        };
        let mut expanded = self.explorer.expanded();
        expanded.extend(expand.map(str::to_string));
        self.explorer.show(root, &expanded, cx);
    }

    /// Show the Solution Explorer with `path` selected, its folders opened and the row
    /// scrolled into view (VS: Ctrl+[, S), as the engine asked.
    pub(in crate::workspace) fn reveal_in_explorer(&mut self, path: &Path, window: &mut Window, cx: &mut Context<Self>) {
        self.show_right_tab(RightPanelTab::Explorer, window, cx);
        let workspace = self.model.read();
        let Some(root) = workspace.explorer() else {
            return;
        };
        let target = explorer::file_id(path);
        let mut trail = Vec::new();
        if !explorer::ancestors_of(root, &target, &mut trail) {
            return;
        }
        let mut expanded = self.explorer.expanded();
        expanded.extend(trail);
        self.explorer.show(root, &expanded, cx);
        self.explorer.state.update(cx, |t, cx| {
            if let Some(ix) = t.index_of(&SharedString::from(target)) {
                t.set_selected_index(Some(ix), cx);
                t.scroll_to_item(ix, ScrollStrategy::Center);
            }
        });
    }

    pub(in crate::workspace) fn render_explorer(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme();
        let (muted, drop_target) = (theme.muted_foreground, theme.drop_target);
        let weak = cx.weak_entity();
        let menu_weak = cx.weak_entity();
        let model = self.model.clone();
        let workspace = self.model.read();
        let active_path = workspace.docs().active().map(|d| explorer::file_id(&d.path));
        let emphasized = workspace.emphasized_rows();
        let root_id = workspace.explorer().map(|root| root.id.clone());
        drop(workspace);
        let naming = self.explorer.naming.as_ref().map(|n| (n.id.clone(), n.input.clone()));
        let can_paste = self.can_paste();
        let here = self.model.location().is_none();
        v_flex()
            .size_full()
            // The Solution Explorer handles these itself, so the Changes tree leaves them alone.
            .on_action(cx.listener(Self::on_open_in_explorer))
            .on_action(cx.listener(|this, _: &RenameInExplorer, window, cx| this.rename_selected(window, cx)))
            .on_action(cx.listener(|this, _: &CopyInExplorer, _, cx| this.copy_selected(cx)))
            .on_action(cx.listener(|this, _: &PasteInExplorer, window, cx| this.paste_selected(window, cx)))
            .on_action(cx.listener(|this, _: &DeleteInExplorer, window, cx| this.delete_selected(window, cx)))
            .child(
                panel_header::header(cx)
                    .justify_end()
                    .px_1()
                    .gap_0p5()
                    .child(
                        buttons::icon_button("sync-explorer", gpui_kit::assets::IconName::Locate, "Sync with Active Document (Ctrl+[)", cx)
                            .on_click(cx.listener(|this, _, window, cx| this.send(Command::RevealInExplorer { path: None }, window, cx))),
                    )
                    .child(
                        buttons::icon_button("refresh-explorer", IconName::RefreshCw, "Refresh", cx)
                            .on_click(cx.listener(|this, _, window, cx| this.send(Command::RescanTree, window, cx))),
                    ),
            )
            .child(
                div().flex_1().min_h_0().text_sm().child(
                    tree_row::with_roomy_menus(tree(&self.explorer.state, move |ix, entry, selected, _, cx| {
                        let item = entry.item();
                        let id = item.id.to_string();
                        let kind = explorer::kind_of(&id);
                        let icon = match kind {
                            NodeKind::Root => IconName::LayoutDashboard,
                            NodeKind::Project => IconName::Frame,
                            NodeKind::Group | NodeKind::Folder => tree_row::folder_icon(entry),
                            NodeKind::File => IconName::File,
                        };
                        // Files with nested files (appsettings.json) keep their own icon too.
                        let icon = if kind == NodeKind::Folder && let Some(project) = model.read().discovered(&id).first() {
                            icons::project_icon(&project.kind, cx).text_color(rgb(icons::project_color(&project.kind, cx)))
                        } else if kind == NodeKind::File {
                            let (icon, color) = icons::file_icon(&item.label);
                            Icon::new(icon).text_color(color)
                        } else {
                            Icon::new(icon).text_color(icon_color(kind))
                        };
                        let bold = emphasized.contains(&id);
                        let is_active = active_path.as_deref() == Some(id.as_str());
                        let chevron = tree_row::chevron(entry, muted);
                        let weak = weak.clone();
                        let name_input = naming.as_ref().filter(|(naming_id, _)| *naming_id == id).map(|(_, input)| input.clone());
                        let name = match name_input {
                            Some(input) => {
                                let weak = weak.clone();
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .capture_key_down(move |event: &KeyDownEvent, _, cx| {
                                        if event.keystroke.key == "escape" {
                                            cx.stop_propagation();
                                            let _ = weak.update(cx, |this, cx| this.cancel_naming(cx));
                                        }
                                    })
                                    // The name keeps the size and place of the label it replaces.
                                    .child(Input::new(&input).focus_bordered(false).h(px(20.)).px(px(2.)).py_0().rounded(px(2.)).text_sm())
                                    .into_any_element()
                            }
                            None => div().min_w_0().truncate().when(bold, |d| d.font_weight(FontWeight::BOLD)).child(item.label.clone()).into_any_element(),
                        };
                        let content = h_flex().w_full().min_w_0().gap_1().child(chevron).child(icon.small().flex_none()).child(name);
                        let row = tree_row::row(ix, entry, content).selected(selected || is_active);
                        // The row being named takes clicks into its text box.
                        if naming.as_ref().is_some_and(|(naming_id, _)| *naming_id == id) {
                            return row;
                        }
                        drag_and_drop(row, &id, weak.clone(), drop_target).on_click(move |event, window, cx| {
                            let id = id.clone();
                            let _ = weak.update(cx, |this, cx| this.on_tree_click(&id, event.click_count(), window, cx));
                        })
                    })
                    .context_menu(move |_, entry, menu, _, cx| {
                        let id = entry.item().id.to_string();
                        let is_root = root_id.as_deref() == Some(id.as_str());
                        // What the project's plugin offers for the row, and the file it stands for.
                        let (actions, file) = menu_weak
                            .read_with(cx, |this, _| {
                                let info = this.model.read().row_info(&id);
                                (info.actions, info.file)
                            })
                            .unwrap_or_default();
                        let row = RowMenu { id: &id, is_root, can_paste, here, actions, file };
                        tree_context_menu(menu, row, menu_weak.clone())
                    })),
                ),
            )
    }

    fn on_open_in_explorer(&mut self, _: &OpenInExplorer, window: &mut Window, cx: &mut Context<Self>) {
        let tree = self.explorer.state.read(cx);
        if tree.focus_handle(cx).is_focused(window)
            && let Some(item) = tree.selected_item()
            && explorer::kind_of(&item.id) == NodeKind::File
            && let Some(path) = explorer::path_of(&item.id)
        {
            self.open_file(path, window, cx);
        } else {
            // Leave Enter to the focused control for folders and inline renames.
            cx.propagate();
        }
    }

    fn on_tree_click(&mut self, id: &str, clicks: usize, window: &mut Window, cx: &mut Context<Self>) {
        let (path, focus) = match explorer::kind_of(id) {
            NodeKind::File => (explorer::path_of(id), clicks >= 2),
            NodeKind::Project | NodeKind::Root if clicks >= 2 => (self.model.read().row_info(id).file, true),
            _ => (None, false),
        };
        if let Some(path) = path {
            self.show_file(Command::OpenFile { path, focus }, window, cx);
        }
    }
}

/// Tree rows for `node` and what is in it, with the items in `expanded` open.
fn to_tree_items(node: &Node, expanded: &HashSet<String>) -> TreeItem {
    let is_expanded = expanded.contains(&node.id);
    TreeItem::new(node.id.clone(), node.label.clone())
        .children(node.children.iter().map(|c| to_tree_items(c, expanded)))
        .expanded(is_expanded)
}

/// Icon tint by item type, loosely following Visual Studio.
fn icon_color(kind: NodeKind) -> Hsla {
    let hex = match kind {
        NodeKind::Root | NodeKind::Project => theme::ACCENT,
        NodeKind::Group | NodeKind::Folder => theme::FOLDER,
        NodeKind::File => theme::FILE,
    };
    rgb(hex).into()
}

/// What an explorer row's context menu is built from.
struct RowMenu<'a> {
    id: &'a str,
    /// Whether it is the row of the whole project (the solution or the folder).
    is_root: bool,
    can_paste: bool,
    /// Whether the project is on this machine, so its folders can be shown in the system's file manager.
    here: bool,
    /// What the project's plugin offers for it.
    actions: Vec<RowAction>,
    /// The file the plugin says it stands for (a project's project file).
    file: Option<PathBuf>,
}

/// The menu of an explorer row: the plugin's entries, then the file operations.
fn tree_context_menu(
    menu: gpui_kit::component::menu::PopupMenu,
    row: RowMenu,
    weak: WeakEntity<WorkspaceView>,
) -> gpui_kit::component::menu::PopupMenu {
    let RowMenu { id, is_root, can_paste, here, actions, file } = row;
    let has_plugin_items = !actions.is_empty();
    let kind = explorer::kind_of(id);
    let path: Option<PathBuf> = match kind {
        NodeKind::File | NodeKind::Folder => explorer::path_of(id),
        _ => None,
    };
    // Rows of files, folders and projects have more entries after the plugin's.
    let more = matches!(kind, NodeKind::Project | NodeKind::File | NodeKind::Folder);
    let mut menu = plugin_items(menu, actions, &weak).when(more && has_plugin_items, |menu| menu.separator());
    match kind {
        NodeKind::Project => {
            if here {
                menu = menu
                    .item(menu_entry("Open Folder in File Explorer", AssetIcon::FolderOpen).on_click(move |_, _, cx| {
                        if let Some(file) = &file {
                            cx.reveal_path(file);
                        }
                    }))
                    .separator();
            }
            menu = folder_items(menu, id, can_paste, &weak);
        }
        NodeKind::File => {
            let (w1, w2, w3) = (weak.clone(), weak.clone(), weak.clone());
            let (p1, p2, p3) = (path.clone(), path.clone(), path.clone());
            menu = menu
                .item(menu_entry("Open", AssetIcon::FileText).on_click(move |_, window, cx| {
                    if let Some(p) = &p1 {
                        let _ = w1.update(cx, |this, cx| this.open_file(p.clone(), window, cx));
                    }
                }))
                .separator()
                .item(menu_entry("Copy", AssetIcon::Copy).on_click(move |_, _, cx| {
                    if let Some(p) = &p2 {
                        let _ = w2.update(cx, |this, _| this.copy_file(p.clone()));
                    }
                }))
                .item(menu_entry("Save As...", AssetIcon::Save).on_click(move |_, window, cx| {
                    if let Some(p) = &p3 {
                        let _ = w3.update(cx, |this, cx| this.save_as(p.clone(), window, cx));
                    }
                }));
            menu = rename_delete_items(menu, id, &weak);
        }
        NodeKind::Folder if is_root => {
            menu = folder_items(menu, id, can_paste, &weak);
        }
        NodeKind::Folder if path.is_some() => {
            menu = folder_items(menu, id, can_paste, &weak);
            menu = rename_delete_items(menu, id, &weak);
        }
        _ => {}
    }
    if let Some(path) = path {
        menu = menus::path_items(menu, move |_| Some(path.clone()), here);
    }
    match kind {
        NodeKind::Project => terminal_item(menu.separator(), id, &weak),
        NodeKind::Folder => terminal_item(menu, id, &weak),
        _ => menu,
    }
}

/// What a folder's or project's menu offers for a shell: Open in Terminal.
fn terminal_item(
    menu: gpui_kit::component::menu::PopupMenu,
    id: &str,
    weak: &WeakEntity<WorkspaceView>,
) -> gpui_kit::component::menu::PopupMenu {
    let (weak, row) = (weak.clone(), id.to_string());
    menu.item(menu_entry("Open in Terminal", AssetIcon::SquareTerminal).on_click(move |_, window, cx| {
        let _ = weak.update(cx, |this, cx| {
            let folder = this.model.read().folder_of_row(&row);
            if let Some(folder) = folder {
                this.send(Command::OpenTerminalIn { folder }, window, cx);
            }
        });
    }))
}

/// What a file's or folder's menu offers for the row itself: Rename and Delete.
fn rename_delete_items(
    menu: gpui_kit::component::menu::PopupMenu,
    id: &str,
    weak: &WeakEntity<WorkspaceView>,
) -> gpui_kit::component::menu::PopupMenu {
    let (w1, w2) = (weak.clone(), weak.clone());
    let (row1, row2) = (id.to_string(), id.to_string());
    menu.item(menu_entry("Rename", AssetIcon::Pencil).on_click(move |_, window, cx| {
        let _ = w1.update(cx, |this, cx| this.begin_rename(&row1, window, cx));
    }))
    .item(menu_entry("Delete", AssetIcon::Trash).on_click(move |_, window, cx| {
        let _ = w2.update(cx, |this, cx| this.delete_row(&row2, window, cx));
    }))
}

/// The project plugin's entries for a row (Set as Startup Project, Build).
fn plugin_items(
    menu: gpui_kit::component::menu::PopupMenu,
    actions: Vec<RowAction>,
    weak: &WeakEntity<WorkspaceView>,
) -> gpui_kit::component::menu::PopupMenu {
    let mut menu = menu;
    for action in actions {
        let (weak, command) = (weak.clone(), action.command);
        let icon = match &command {
            RowCommand::Select { .. } => AssetIcon::CirclePlay,
            RowCommand::Build(_) => AssetIcon::Hammer,
            RowCommand::OpenFile(_) => AssetIcon::FileCode,
        };
        menu = menu.item(menu_entry(action.label, icon).on_click(move |_, window, cx| {
            let command = command.clone();
            let _ = weak.update(cx, |this, cx| this.send(Command::RunRowCommand { command }, window, cx));
        }));
    }
    menu
}

/// What a folder's or project's menu offers for its files: Add File, Add Folder and Paste.
fn folder_items(
    menu: gpui_kit::component::menu::PopupMenu,
    id: &str,
    can_paste: bool,
    weak: &WeakEntity<WorkspaceView>,
) -> gpui_kit::component::menu::PopupMenu {
    let (w1, w2, w3) = (weak.clone(), weak.clone(), weak.clone());
    let (row1, row2, row3) = (id.to_string(), id.to_string(), id.to_string());
    menu.item(menu_entry("Add File", AssetIcon::FilePlus).on_click(move |_, window, cx| {
        let _ = w1.update(cx, |this, cx| this.begin_create(&row1, false, window, cx));
    }))
    .item(menu_entry("Add Folder", AssetIcon::FolderPlus).on_click(move |_, window, cx| {
        let _ = w2.update(cx, |this, cx| this.begin_create(&row2, true, window, cx));
    }))
    .when(can_paste, |menu| {
        menu.item(menu_entry("Paste", AssetIcon::ClipboardPaste).on_click(move |_, window, cx| {
            let _ = w3.update(cx, |this, cx| {
                let folder = this.model.read().folder_of_row(&row3);
                if let Some(folder) = folder {
                    this.paste_into(folder, window, cx);
                }
            });
        }))
    })
}

/// Let a file's or folder's row be dragged, and the rows of folders, projects and
/// files take drops: into the folder, the project's folder or the file's folder.
fn drag_and_drop(row: ListItem, id: &str, weak: WeakEntity<WorkspaceView>, highlight: Hsla) -> ListItem {
    let kind = explorer::kind_of(id);
    let row = match (kind, explorer::path_of(id)) {
        (NodeKind::File | NodeKind::Folder, Some(path)) => {
            let dragged = DraggedEntry { path, folder: kind == NodeKind::Folder };
            row.on_drag(dragged, |dragged, _, _, cx| cx.new(|_| dragged.clone()))
        }
        _ => row,
    };
    if !matches!(kind, NodeKind::File | NodeKind::Folder | NodeKind::Project) {
        return row;
    }
    let (w1, w2) = (weak.clone(), weak);
    let (id1, id2) = (id.to_string(), id.to_string());
    row.can_drop(move |dragged, _, cx| {
        let Some(dragged) = dragged.downcast_ref::<DraggedEntry>() else {
            return false;
        };
        w1.read_with(cx, |this, _| this.can_drop_on(dragged, &id1)).unwrap_or(false)
    })
    .drag_over::<DraggedEntry>(move |style, _, _, _| style.bg(highlight))
    .on_drop(move |dragged: &DraggedEntry, window, cx| {
        let _ = w2.update(cx, |this, cx| this.drop_on(dragged, &id2, window, cx));
    })
}
