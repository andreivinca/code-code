//! The Solution Explorer as a workspace shows it: scanning the solution into the
//! tree, drawing its rows, and what clicking and right-clicking them does.

use std::collections::HashSet;
use std::path::PathBuf;

use gpui_kit::component::menu::PopupMenuItem;
use gpui_kit::component::tree::{TreeItem, TreeState, tree};
use gpui_kit::component::{ActiveTheme as _, Icon, IconName, Sizable as _, h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use super::Workspace;
use super::run::{BuildScope, Startup};
use crate::explorer::{self, Node, NodeKind};
use crate::theme;
use crate::ui::{icons, tree_row};

/// The Solution Explorer's tree: the last scan and the rows made from it.
pub(super) struct ExplorerTree {
    state: Entity<TreeState>,
    pub(super) root: Option<Node>,
    items: Vec<TreeItem>,
}

impl ExplorerTree {
    pub(super) fn new(cx: &mut App) -> Self {
        Self { state: cx.new(|cx| TreeState::new(cx)), root: None, items: Vec::new() }
    }

    /// Make the rows again from the last scan, with the items in `expanded` open.
    fn show(&mut self, expanded: &HashSet<String>, cx: &mut App) {
        let Some(root) = &self.root else {
            return;
        };
        let items = vec![explorer::to_tree_items(root, expanded)];
        self.items = items.clone();
        self.state.update(cx, |t, cx| t.set_items(items, cx));
    }
}

impl Workspace {
    /// Rescan the solution's files in the background and refresh the tree,
    /// keeping expanded folders expanded.
    pub(super) fn rescan_tree(&mut self, first: bool, cx: &mut Context<Self>) {
        let Some(solution) = self.solution.clone() else { return };
        let snapshot = (*solution).clone();
        let task = cx.background_spawn(async move { explorer::scan(&snapshot) });
        cx.spawn(async move |this, cx| {
            let root = task.await;
            let _ = this.update(cx, |this, cx| {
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
        let muted = theme.muted_foreground;
        let weak = cx.weak_entity();
        let menu_weak = cx.weak_entity();
        let active_path = self.docs.active().map(|d| explorer::file_id(&d.path));
        let startup = self.startup_projects();
        v_flex()
            .size_full()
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
                        tree_row::row(ix, entry)
                            .selected(selected || is_active)
                            .child(
                                h_flex()
                                    .gap_1()
                                    .child(chevron)
                                    .child(icon.small())
                                    .child(div().when(bold, |d| d.font_weight(FontWeight::BOLD)).child(item.label.clone())),
                            )
                            .on_click(move |event, window, cx| {
                                let id = id.clone();
                                let _ = weak.update(cx, |this, cx| this.on_tree_click(&id, event.click_count(), window, cx));
                            })
                    })
                    .context_menu(move |_, entry, menu, _, _| {
                        let id = entry.item().id.to_string();
                        tree_context_menu(menu, &id, menu_weak.clone())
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
                if let Some(path) = explorer::project_of(id).and_then(|ix| self.solution.as_ref().map(|s| s.projects[ix].path.clone())) {
                    self.open_file(&path, true, window, cx);
                }
            }
            NodeKind::Solution if clicks >= 2 => {
                if let Some(path) = self.solution.as_ref().map(|s| s.path.clone()) {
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

fn tree_context_menu(
    menu: gpui_kit::component::menu::PopupMenu,
    id: &str,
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
                        if let Some(p) = this.solution.as_ref().map(|s| s.projects[ix].path.clone()) {
                            this.open_file(&p, true, window, cx);
                        }
                    });
                }))
                .separator()
                .item(PopupMenuItem::new("Open Folder in File Explorer").on_click(move |_, _, cx| {
                    if let Some(dir) = w4.read_with(cx, |this, _| this.solution.as_ref().map(|s| s.projects[ix].path.clone())).ok().flatten() {
                        cx.reveal_path(&dir);
                    }
                }));
        }
        NodeKind::File => {
            let w = weak.clone();
            let p = path.clone();
            menu = menu.item(PopupMenuItem::new("Open").on_click(move |_, window, cx| {
                if let Some(p) = &p {
                    let _ = w.update(cx, |this, cx| this.open_file(p, true, window, cx));
                }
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
