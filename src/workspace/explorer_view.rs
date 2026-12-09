//! The Solution Explorer as a workspace shows it: scanning the solution into the
//! tree, drawing its rows, and what clicking and right-clicking them does.

use std::collections::HashSet;
use std::path::PathBuf;

use gpui_kit::component::button::Button;
use gpui_kit::component::input::Input;
use gpui_kit::component::list::ListItem;
use gpui_kit::component::menu::PopupMenuItem;
use gpui_kit::component::tree::{TreeItem, TreeState, tree};
use gpui_kit::component::{ActiveTheme as _, Icon, IconName, Sizable as _, h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use super::Workspace;
use super::explorer_edit::{DraggedEntry, Naming};
use super::run::{BuildScope, Startup};
use crate::explorer::{self, Node, NodeKind};
use crate::git;
use crate::project::Project;
use crate::theme;
use crate::ui::{buttons, icons, tree_row};

/// The Solution Explorer's tree: the last scan and the rows made from it.
pub(super) struct ExplorerTree {
    pub(super) state: Entity<TreeState>,
    pub(super) root: Option<Node>,
    items: Vec<TreeItem>,
    /// The row whose name is being typed: a rename, or a new file or folder.
    pub(super) naming: Option<Naming>,
    /// The file Copy took, for Paste.
    pub(super) copied: Option<PathBuf>,
}

impl ExplorerTree {
    pub(super) fn new(cx: &mut App) -> Self {
        Self { state: cx.new(|cx| TreeState::new(cx)), root: None, items: Vec::new(), naming: None, copied: None }
    }

    /// Make the rows again from the last scan, with the items in `expanded` open.
    fn show(&mut self, expanded: &HashSet<String>, cx: &mut App) {
        let Some(root) = &self.root else {
            return;
        };
        let items = match self.naming.as_ref().and_then(Naming::placeholder) {
            Some((parent, placeholder)) => {
                let mut root = root.clone();
                explorer::insert_first(&mut root, parent, placeholder);
                vec![explorer::to_tree_items(&root, expanded)]
            }
            None => vec![explorer::to_tree_items(root, expanded)],
        };
        self.items = items.clone();
        self.state.update(cx, |t, cx| t.set_items(items, cx));
    }

    /// Make the rows again, keeping open what is open, and opening `expand` too.
    pub(super) fn refresh(&mut self, expand: Option<&str>, cx: &mut App) {
        let mut expanded = HashSet::new();
        explorer::expanded_ids(&self.items, &mut expanded);
        expanded.extend(expand.map(str::to_string));
        self.show(&expanded, cx);
    }
}

impl Workspace {
    /// The explorer's name: Visual Studio's for a solution, VS Code's for a folder.
    pub(super) fn explorer_title(&self) -> &'static str {
        match &self.project {
            Some(Project::Folder { .. }) => "Explorer",
            _ => "Solution Explorer",
        }
    }

    /// Rescan the solution's files in the background and refresh the tree,
    /// keeping expanded folders expanded.
    pub(super) fn rescan_tree(&mut self, first: bool, cx: &mut Context<Self>) {
        let task = match &self.project {
            Some(Project::DotNet(solution)) => {
                let snapshot = (**solution).clone();
                cx.background_spawn(async move { (explorer::scan(&snapshot), Vec::new()) })
            }
            Some(Project::Folder { path, .. }) => {
                let dir = path.clone();
                cx.background_spawn(async move {
                    let ignored = git::ignored_dirs(&dir);
                    (explorer::scan_folder(&dir, &ignored.iter().cloned().collect()), ignored)
                })
            }
            None => return,
        };
        cx.spawn(async move |this, cx| {
            let (root, ignored) = task.await;
            let _ = this.update(cx, |this, cx| {
                *this.ignored_dirs.lock().unwrap_or_else(|e| e.into_inner()) = ignored;
                let mut expanded = HashSet::new();
                if first {
                    explorer::default_expanded(&root, &mut expanded);
                } else {
                    explorer::expanded_ids(&this.explorer.items, &mut expanded);
                }
                let mut files = Vec::new();
                explorer::collect_files(&root, &mut files);
                this.search.update(cx, |s, cx| s.set_files(files, cx));
                this.explorer.root = Some(root);
                this.explorer.show(&expanded, cx);
                cx.notify();
            });
        })
        .detach();
    }

    /// Select the active document in the Solution Explorer (VS: Ctrl+[, S).
    pub(super) fn reveal_active_doc(&mut self, cx: &mut Context<Self>) {
        let (Some(doc), Some(root)) = (self.docs.active(), &self.explorer.root) else { return };
        let target = explorer::file_id(&doc.path);
        let mut trail = Vec::new();
        if !explorer::ancestors_of(root, &target, &mut trail) {
            return;
        }
        let mut expanded = HashSet::new();
        explorer::expanded_ids(&self.explorer.items, &mut expanded);
        expanded.extend(trail);
        self.explorer.show(&expanded, cx);
        self.explorer.state.update(cx, |t, cx| {
            if let Some(ix) = t.index_of(&SharedString::from(target)) {
                t.set_selected_index(Some(ix), cx);
                t.scroll_to_item(ix, ScrollStrategy::Center);
            }
        });
    }

    pub(super) fn render_explorer(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme();
        let (muted, border, drop_target) = (theme.muted_foreground, theme.border, theme.drop_target);
        let weak = cx.weak_entity();
        let menu_weak = cx.weak_entity();
        let active_path = self.docs.active().map(|d| explorer::file_id(&d.path));
        let startup = self.startup_projects();
        let naming = self.explorer.naming.as_ref().map(|n| (n.id.clone(), n.input.clone()));
        let can_paste = self.can_paste();
        let root_id = self.explorer.root.as_ref().map(|root| root.id.clone());
        v_flex()
            .size_full()
            .on_action(cx.listener(Self::on_rename_in_explorer))
            .on_action(cx.listener(Self::on_copy_in_explorer))
            .on_action(cx.listener(Self::on_paste_in_explorer))
            .on_action(cx.listener(Self::on_delete_in_explorer))
            .child(
                h_flex()
                    .h(px(30.))
                    .flex_none()
                    .px_2()
                    .gap_0p5()
                    .border_b_1()
                    .border_color(border)
                    .text_sm()
                    .child(div().flex_1().text_color(muted).child(self.explorer_title()))
                    .child(
                        buttons::ghost_button(Button::new("sync-explorer"))
                            .icon(IconName::ArrowLeft)
                            .xsmall()
                            .tooltip("Sync with Active Document (Ctrl+[)")
                            .on_click(cx.listener(|this, _, _, cx| this.reveal_active_doc(cx))),
                    )
                    .child(
                        buttons::ghost_button(Button::new("refresh-explorer"))
                            .icon(IconName::RefreshCw)
                            .xsmall()
                            .tooltip("Refresh")
                            .on_click(cx.listener(|this, _, _, cx| this.rescan_tree(false, cx))),
                    ),
            )
            .child(
                div().flex_1().min_h_0().text_sm().child(
                    tree(&self.explorer.state, move |ix, entry, selected, _, _| {
                        let item = entry.item();
                        let id = item.id.to_string();
                        let kind = explorer::kind_of(&id);
                        let icon = match kind {
                            NodeKind::Solution => IconName::LayoutDashboard,
                            NodeKind::Project => IconName::Frame,
                            NodeKind::SolutionFolder | NodeKind::Folder => {
                                if entry.is_expanded() { IconName::FolderOpen } else { IconName::Folder }
                            }
                            NodeKind::File => IconName::File,
                        };
                        // Files with nested files (appsettings.json) keep their own icon too.
                        let icon = if kind == NodeKind::File {
                            let (icon, color) = icons::file_icon(&item.label);
                            Icon::new(icon).text_color(color)
                        } else {
                            Icon::new(icon).text_color(icon_color(kind))
                        };
                        let bold = kind == NodeKind::Project && explorer::project_of(&id).is_some_and(|p| startup.contains(&p));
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
                            None => div().when(bold, |d| d.font_weight(FontWeight::BOLD)).child(item.label.clone()).into_any_element(),
                        };
                        let row = tree_row::row(ix, entry)
                            .selected(selected || is_active)
                            .child(h_flex().w_full().gap_1().child(chevron).child(icon.small()).child(name));
                        // The row being named takes clicks into its text box.
                        if naming.as_ref().is_some_and(|(naming_id, _)| *naming_id == id) {
                            return row;
                        }
                        drag_and_drop(row, &id, weak.clone(), drop_target).on_click(move |event, window, cx| {
                            let id = id.clone();
                            let _ = weak.update(cx, |this, cx| this.on_tree_click(&id, event.click_count(), window, cx));
                        })
                    })
                    .context_menu(move |_, entry, menu, _, _| {
                        let id = entry.item().id.to_string();
                        let is_root = root_id.as_deref() == Some(id.as_str());
                        tree_context_menu(menu, &id, is_root, can_paste, menu_weak.clone())
                    }),
                ),
            )
    }

    fn on_tree_click(&mut self, id: &str, clicks: usize, window: &mut Window, cx: &mut Context<Self>) {
        match explorer::kind_of(id) {
            NodeKind::File => {
                if let Some(path) = explorer::path_of(id) {
                    self.open_file(&path, clicks >= 2, window, cx);
                }
            }
            NodeKind::Project if clicks >= 2 => {
                if let Some(path) = explorer::project_of(id).and_then(|ix| self.solution().map(|s| s.projects[ix].path.clone())) {
                    self.open_file(&path, true, window, cx);
                }
            }
            NodeKind::Solution if clicks >= 2 => {
                if let Some(path) = self.solution().map(|s| s.path.clone()) {
                    self.open_file(&path, true, window, cx);
                }
            }
            _ => {}
        }
    }
}

/// Icon tint by item type, loosely following Visual Studio.
fn icon_color(kind: NodeKind) -> Hsla {
    let hex = match kind {
        NodeKind::Solution | NodeKind::Project => theme::ACCENT,
        NodeKind::SolutionFolder | NodeKind::Folder => theme::FOLDER,
        NodeKind::File => 0xc5c5c5,
    };
    rgb(hex).into()
}

/// The menu of row `id`; `is_root` is the row of the whole project (the solution or the folder).
fn tree_context_menu(
    menu: gpui_kit::component::menu::PopupMenu,
    id: &str,
    is_root: bool,
    can_paste: bool,
    weak: WeakEntity<Workspace>,
) -> gpui_kit::component::menu::PopupMenu {
    let kind = explorer::kind_of(id);
    let path: Option<PathBuf> = match kind {
        NodeKind::File | NodeKind::Folder => explorer::path_of(id),
        _ => None,
    };
    let mut menu = menu;
    match kind {
        NodeKind::Project => {
            let Some(ix) = explorer::project_of(id) else { return menu };
            let (w1, w2, w3, w4) = (weak.clone(), weak.clone(), weak.clone(), weak.clone());
            menu = menu
                .item(PopupMenuItem::new("Set as Startup Project").on_click(move |_, _, cx| {
                    let _ = w1.update(cx, |this, cx| this.set_startup(Startup::Project(ix), cx));
                }))
                .item(PopupMenuItem::new("Build").on_click(move |_, _, cx| {
                    let _ = w2.update(cx, |this, cx| this.build(BuildScope::Project(ix), false, cx));
                }))
                .item(PopupMenuItem::new("Edit Project File").on_click(move |_, window, cx| {
                    let _ = w3.update(cx, |this, cx| {
                        if let Some(p) = this.solution().map(|s| s.projects[ix].path.clone()) {
                            this.open_file(&p, true, window, cx);
                        }
                    });
                }))
                .separator()
                .item(PopupMenuItem::new("Open Folder in File Explorer").on_click(move |_, _, cx| {
                    if let Some(dir) = w4.read_with(cx, |this, _| this.solution().map(|s| s.projects[ix].path.clone())).ok().flatten() {
                        cx.reveal_path(&dir);
                    }
                }))
                .separator();
            menu = folder_items(menu, id, can_paste, &weak);
        }
        NodeKind::File => {
            let (w1, w2, w3, w4) = (weak.clone(), weak.clone(), weak.clone(), weak.clone());
            let (p1, p2) = (path.clone(), path.clone());
            let (row, row2) = (id.to_string(), id.to_string());
            menu = menu
                .item(PopupMenuItem::new("Open").on_click(move |_, window, cx| {
                    if let Some(p) = &p1 {
                        let _ = w1.update(cx, |this, cx| this.open_file(p, true, window, cx));
                    }
                }))
                .separator()
                .item(PopupMenuItem::new("Copy").on_click(move |_, _, cx| {
                    if let Some(p) = &p2 {
                        let _ = w2.update(cx, |this, _| this.copy_file(p.clone()));
                    }
                }))
                .item(PopupMenuItem::new("Rename").on_click(move |_, window, cx| {
                    let _ = w3.update(cx, |this, cx| this.begin_rename(&row, window, cx));
                }))
                .item(PopupMenuItem::new("Delete").on_click(move |_, window, cx| {
                    let _ = w4.update(cx, |this, cx| this.delete_row(&row2, window, cx));
                }));
        }
        NodeKind::Folder if is_root => {
            menu = folder_items(menu, id, can_paste, &weak);
        }
        NodeKind::Folder if path.is_some() => {
            menu = folder_items(menu, id, can_paste, &weak);
            let (w1, w2) = (weak.clone(), weak.clone());
            let (row1, row2) = (id.to_string(), id.to_string());
            menu = menu
                .item(PopupMenuItem::new("Rename").on_click(move |_, window, cx| {
                    let _ = w1.update(cx, |this, cx| this.begin_rename(&row1, window, cx));
                }))
                .item(PopupMenuItem::new("Delete").on_click(move |_, window, cx| {
                    let _ = w2.update(cx, |this, cx| this.delete_row(&row2, window, cx));
                }));
        }
        NodeKind::Solution => {
            let w = weak.clone();
            menu = menu.item(PopupMenuItem::new("Build Solution").on_click(move |_, _, cx| {
                let _ = w.update(cx, |this, cx| this.build(BuildScope::Solution, false, cx));
            }));
        }
        _ => {}
    }
    if let Some(path) = path {
        let (p1, p2) = (path.clone(), path);
        menu = menu
            .separator()
            .item(PopupMenuItem::new("Copy Full Path").on_click(move |_, _, cx| {
                cx.write_to_clipboard(ClipboardItem::new_string(p1.display().to_string()));
            }))
            .item(PopupMenuItem::new("Open Containing Folder").on_click(move |_, _, cx| cx.reveal_path(&p2)));
    }
    menu
}

/// What a folder's or project's menu offers for its files: Add File, Add Folder and Paste.
fn folder_items(
    menu: gpui_kit::component::menu::PopupMenu,
    id: &str,
    can_paste: bool,
    weak: &WeakEntity<Workspace>,
) -> gpui_kit::component::menu::PopupMenu {
    let (w1, w2, w3) = (weak.clone(), weak.clone(), weak.clone());
    let (row1, row2, row3) = (id.to_string(), id.to_string(), id.to_string());
    menu.item(PopupMenuItem::new("Add File").on_click(move |_, window, cx| {
        let _ = w1.update(cx, |this, cx| this.begin_create(&row1, false, window, cx));
    }))
    .item(PopupMenuItem::new("Add Folder").on_click(move |_, window, cx| {
        let _ = w2.update(cx, |this, cx| this.begin_create(&row2, true, window, cx));
    }))
    .when(can_paste, |menu| {
        menu.item(PopupMenuItem::new("Paste").on_click(move |_, _, cx| {
            let _ = w3.update(cx, |this, cx| {
                if let Some(folder) = this.folder_of_row(&row3) {
                    this.paste_into(&folder, cx);
                }
            });
        }))
    })
}

/// Let a file's or folder's row be dragged, and the rows of folders, projects and
/// files take drops: into the folder, the project's folder or the file's folder.
fn drag_and_drop(row: ListItem, id: &str, weak: WeakEntity<Workspace>, highlight: Hsla) -> ListItem {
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
        let Some(dragged) = dragged.downcast_ref::<DraggedEntry>() else { return false };
        w1.read_with(cx, |this, _| this.can_drop_on(dragged, &id1)).unwrap_or(false)
    })
    .drag_over::<DraggedEntry>(move |style, _, _, _| style.bg(highlight))
    .on_drop(move |dragged: &DraggedEntry, _, cx| {
        let _ = w2.update(cx, |this, cx| this.drop_on(dragged, &id2, cx));
    })
}
