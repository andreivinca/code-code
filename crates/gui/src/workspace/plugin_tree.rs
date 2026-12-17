//! The tree a project's plugin shows in the right panel in place of its files (a SQL
//! server's databases): the workspace's tree made into rows, an item's children read when
//! it is first opened, its context menu from the plugin's actions, and a double click
//! doing its default action.

use std::collections::HashSet;
use std::rc::Rc;

use code_code_core::plugin::view::{ItemIcon, PluginTree, TreeNode};
use code_code_core::workspace::Command;
use gpui_kit::component::menu::{PopupMenu, PopupMenuItem};
use gpui_kit::component::input::{Input, InputState};
use gpui_kit::component::tree::{TreeItem, TreeState, tree};
use gpui_kit::assets::IconName;
use gpui_kit::component::{ActiveTheme as _, Icon, Sizable as _, h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use super::WorkspaceView;
use crate::theme;
use crate::ui::{buttons, icons, panel_header, tree_row};

/// What ends the id of the row that stands in for children not read yet.
const PLACEHOLDER: &str = "\u{1e}placeholder";

/// The plugin's tree as rows.
pub(super) struct PluginTreeView {
    state: Entity<TreeState>,
    items: Vec<TreeItem>,
    /// The tree the rows were made from, which they are drawn from.
    shown: Option<Rc<PluginTree>>,
    /// The search over the tree, in its header.
    search: Entity<InputState>,
    /// What the rows were filtered by: the search's text, trimmed.
    query: String,
}

impl PluginTreeView {
    pub(super) fn new(window: &mut Window, cx: &mut App) -> Self {
        let search = cx.new(|cx| InputState::new(window, cx).placeholder("Search"));
        Self { state: cx.new(|cx| TreeState::new(cx)), items: Vec::new(), shown: None, search, query: String::new() }
    }

    /// The search over the tree, whose changes the workspace view hears.
    pub(super) fn search(&self) -> &Entity<InputState> {
        &self.search
    }

    /// Make the rows again from `tree` when it or the search changed, keeping open rows
    /// open. While searching, only the rows read so far that match show, and the rows over
    /// them, opened.
    fn show(&mut self, tree: Option<&PluginTree>, window: &mut Window, cx: &mut App) {
        let query = self.search.read(cx).value().trim().to_lowercase();
        if self.shown.as_deref() == tree && self.query == query {
            return;
        }
        let title = tree.map(|tree| tree.title.clone());
        if title != self.shown.as_ref().map(|shown| shown.title.clone()) {
            let placeholder = title.map_or_else(|| "Search".to_string(), |title| format!("Search {}", title.to_lowercase()));
            self.search.update(cx, |search, cx| search.set_placeholder(placeholder, window, cx));
        }
        let mut expanded = HashSet::new();
        expanded_ids(&self.items, &mut expanded);
        let nodes = tree.and_then(|tree| tree.roots.as_deref()).unwrap_or_default();
        let items: Vec<TreeItem> = nodes.iter().filter_map(|node| to_tree_item(node, &expanded, &query)).collect();
        self.items = items.clone();
        self.shown = tree.cloned().map(Rc::new);
        self.query = query;
        self.state.update(cx, |state, cx| state.set_items(items, cx));
    }
}

impl WorkspaceView {
    /// Show the workspace's plugin tree when it or its search changed.
    pub(super) fn sync_plugin_tree(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let workspace = self.model.read();
        self.plugin_tree.show(workspace.plugin_tree(), window, cx);
    }

    /// Whether the project's plugin shows a tree in place of the files.
    pub(super) fn shows_plugin_tree(&self) -> bool {
        self.plugin_tree.shown.is_some()
    }

    /// The plugin's tree under its search, with buttons to open a new query and to read
    /// the tree again.
    pub(super) fn render_plugin_tree(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let shown = self.plugin_tree.shown.clone().unwrap_or_default();
        let theme = cx.theme();
        let muted = theme.muted_foreground;
        let runs_text = self.model.read().text_runner().is_some();
        let message = match (&shown.error, shown.loading, shown.roots.is_none()) {
            (Some(error), _, _) => Some(div().text_color(rgb(theme::ERROR)).child(error.clone())),
            (None, true, true) => Some(div().text_color(muted).child("Connecting...")),
            _ => None,
        };
        let weak = cx.weak_entity();
        let menu_weak = cx.weak_entity();
        v_flex()
            .size_full()
            .child(
                panel_header::header(cx)
                    .pr_2()
                    .gap_0p5()
                    .child(Input::new(&self.plugin_tree.search).appearance(false).flex_1().px_3().cleanable(true).prefix(Icon::new(IconName::Search).xsmall().text_color(muted)))
                    .when(runs_text, |el| {
                        el.child(
                            buttons::icon_button("plugin-tree-new-text", IconName::Plus, "New Query", cx)
                                .on_click(cx.listener(|this, _, window, cx| this.send(Command::NewText { text: String::new(), context: None, run: false }, window, cx))),
                        )
                    })
                    .child(
                        buttons::icon_button("plugin-tree-refresh", IconName::RefreshCw, "Refresh", cx)
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.contexts = None;
                                this.send(Command::RefreshTreeItem { item: None }, window, cx);
                            })),
                    ),
            )
            .children(message.map(|message| message.px_2().py_1().text_sm()))
            .child(
                div().flex_1().min_h_0().text_sm().child(
                    tree(&self.plugin_tree.state, move |ix, entry, selected, _, _| {
                        let item = entry.item();
                        let id = item.id.to_string();
                        let row = tree_row::row(ix, entry).selected(selected);
                        let nodes = shown.roots.as_deref().unwrap_or_default();
                        if let Some(parent) = id.strip_suffix(PLACEHOLDER) {
                            let text = placeholder_text(nodes, parent);
                            return row.child(h_flex().w_full().gap_1().child(tree_row::disclosure(None, muted)).child(div().text_color(muted).italic().child(text)));
                        }
                        let node = TreeNode::find(nodes, &id);
                        let shape = node.map_or(ItemIcon::Other, |node| node.item.icon);
                        let (icon, color) = icons::tree_icon(shape, entry.is_expanded());
                        let detail = node.map(|node| node.item.detail.clone()).filter(|detail| !detail.is_empty());
                        let weak = weak.clone();
                        row.child(
                            h_flex()
                                .w_full()
                                .gap_1()
                                .child(tree_row::chevron(entry, muted))
                                .child(Icon::new(icon).small().text_color(color))
                                .child(div().flex_none().child(item.label.clone()))
                                .when_some(detail, |el, detail| el.child(div().min_w_0().truncate().text_xs().text_color(muted).child(detail))),
                        )
                        .on_click(move |event, window, cx| {
                            let id = id.clone();
                            let _ = weak.update(cx, |this, cx| this.on_plugin_tree_click(&id, event.click_count(), window, cx));
                        })
                    })
                    .context_menu(move |_, entry, menu, _, cx| {
                        let id = entry.item().id.to_string();
                        let actions = menu_weak
                            .read_with(cx, |this, _| {
                                let workspace = this.model.read();
                                let roots = workspace.plugin_tree().and_then(|tree| tree.roots.as_deref()).unwrap_or_default();
                                TreeNode::find(roots, &id).map(|node| node.actions.clone()).unwrap_or_default()
                            })
                            .unwrap_or_default();
                        action_items(menu, &id, actions, &menu_weak)
                    }),
                ),
            )
    }

    /// A click opens an item (reading its children the first time); a double click does
    /// its default action.
    fn on_plugin_tree_click(&mut self, id: &str, clicks: usize, window: &mut Window, cx: &mut Context<Self>) {
        let default = {
            let workspace = self.model.read();
            let roots = workspace.plugin_tree().and_then(|tree| tree.roots.as_deref()).unwrap_or_default();
            let node = TreeNode::find(roots, id);
            node.and_then(|node| node.actions.iter().find(|action| action.default).map(|action| action.id.clone()))
        };
        match (clicks >= 2, default) {
            (true, Some(action)) => {
                self.show_editor_area(cx);
                self.send(Command::RunItemAction { item: id.to_string(), action }, window, cx);
            }
            _ => self.send(Command::ExpandTreeItem { item: id.to_string() }, window, cx),
        }
    }
}

/// The entries of an item's context menu: the plugin's actions.
fn action_items(menu: PopupMenu, id: &str, actions: Vec<code_code_core::plugin::view::ItemAction>, weak: &WeakEntity<WorkspaceView>) -> PopupMenu {
    actions.into_iter().fold(menu, |menu, action| {
        let (weak, item) = (weak.clone(), id.to_string());
        menu.item(PopupMenuItem::new(action.label).on_click(move |_, window, cx| {
            let (item, action) = (item.clone(), action.id.clone());
            let _ = weak.update(cx, |this, cx| {
                this.show_editor_area(cx);
                this.send(Command::RunItemAction { item, action }, window, cx);
            });
        }))
    })
}

/// What stands in for the children of `parent` before they are read: that they are
/// being read, or why they could not be.
fn placeholder_text(nodes: &[TreeNode], parent: &str) -> String {
    match TreeNode::find(nodes, parent).and_then(|node| node.error.clone()) {
        Some(error) => error,
        None => "Loading...".to_string(),
    }
}

/// The row of `node` and those of its children, with the items in `expanded` open. An
/// item whose children are not read yet has a placeholder row, so it can be opened.
fn to_tree_item(node: &TreeNode, expanded: &HashSet<String>, query: &str) -> Option<TreeItem> {
    if !query.is_empty() && node.item.label.to_lowercase().contains(query) {
        return to_tree_item(node, expanded, "");
    }
    let children: Vec<TreeItem> = match &node.children {
        Some(children) if node.error.is_none() => children.iter().filter_map(|child| to_tree_item(child, expanded, query)).collect(),
        _ if node.item.expandable && query.is_empty() => vec![TreeItem::new(format!("{}{PLACEHOLDER}", node.item.id), "")],
        _ => Vec::new(),
    };
    if !query.is_empty() && children.is_empty() {
        return None;
    }
    let open = !query.is_empty() || expanded.contains(&node.item.id);
    Some(TreeItem::new(node.item.id.clone(), node.item.label.clone()).children(children).expanded(open))
}

/// The ids of the open rows among `items`.
fn expanded_ids(items: &[TreeItem], out: &mut HashSet<String>) {
    for item in items {
        if item.is_expanded() {
            out.insert(item.id.to_string());
        }
        expanded_ids(&item.children, out);
    }
}
