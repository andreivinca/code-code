//! The tree a project's plugin shows in the right panel in place of its files (a SQL
//! server's databases): an item's children are read when it is first opened, its menu has
//! the plugin's actions, and Enter or a double click does its default one.

use std::collections::HashSet;

use code_code_core::plugin::view::{ItemAction, ItemIcon, PluginTree, TreeNode};
use code_code_core::workspace::Command;
use code_code_tui_kit::theme;
use ratatui::crossterm::event::{KeyCode, KeyEvent};
use ratatui::layout::{Position, Rect};
use ratatui::style::Color;

use super::colors;
use crate::app::Action;
use crate::overlays::MenuOf;
use crate::ui::{ListState, Painter, TextField, text};

/// The columns a row is drawn further in than the one it is in.
const INDENT: u16 = 2;

/// What of a row of the tree stands on.
enum What {
    Item {
        id: String,
        label: String,
        detail: String,
        icon: ItemIcon,
        /// Whether it is open; `None` for an item that opens nothing.
        expanded: Option<bool>,
    },
    /// What stands in for children not read: that they are being read, or why they could not be.
    Unread(String),
}

struct Row {
    depth: u16,
    what: What,
}

#[derive(Default)]
pub struct PluginTreePanel {
    expanded: HashSet<String>,
    rows: Vec<Row>,
    pub list: ListState,
    pub search: TextField,
    /// Whether the search has the keyboard, rather than the tree.
    pub is_searching: bool,
}

/// The node `id` of `tree`.
fn node_of<'a>(tree: &'a PluginTree, id: &str) -> Option<&'a TreeNode> {
    TreeNode::find(tree.roots.as_deref()?, id)
}

/// The plugin's actions of item `id` of `tree`.
pub fn actions_of(tree: &PluginTree, id: &str) -> Vec<ItemAction> {
    node_of(tree, id).map(|node| node.actions.clone()).unwrap_or_default()
}

/// What Enter or a double click on item `id` of `tree` does, when its plugin says.
pub fn default_action(tree: &PluginTree, id: &str) -> Option<Command> {
    let action = node_of(tree, id)?.actions.iter().find(|action| action.default)?;
    Some(Command::RunItemAction { item: id.to_string(), action: action.id.clone() })
}

impl PluginTreePanel {
    /// Open item `id`, or close it.
    pub fn toggle(&mut self, id: &str) {
        if !self.expanded.remove(id) {
            self.expanded.insert(id.to_string());
        }
        let row = self.rows.iter().position(|row| matches!(&row.what, What::Item { id: other, .. } if other == id));
        if let Some(row) = row {
            self.list.select(row);
        }
    }

    /// Make the rows of `tree`: while searching, only those read so far that match show, and
    /// those over them, opened.
    fn make_rows(&mut self, tree: &PluginTree) {
        let query = self.search.text().trim().to_lowercase();
        self.rows.clear();
        for node in tree.roots.as_deref().unwrap_or_default() {
            add_node(node, 0, &query, &self.expanded, &mut self.rows);
        }
    }

    pub fn key(&mut self, key: KeyEvent) -> Option<Action> {
        if self.is_searching {
            match key.code {
                KeyCode::Esc => {
                    self.search.set("");
                    self.is_searching = false;
                }
                KeyCode::Enter | KeyCode::Down => self.is_searching = false,
                _ => {
                    self.search.key(key);
                }
            }
            return None;
        }
        let len = self.rows.len();
        match key.code {
            KeyCode::Up => self.list.move_by(-1, len),
            KeyCode::Down => self.list.move_by(1, len),
            KeyCode::PageUp => self.list.move_by(-20, len),
            KeyCode::PageDown => self.list.move_by(20, len),
            KeyCode::Home => self.list.select(0),
            KeyCode::End => self.list.move_by(len as isize, len),
            KeyCode::Char('/') => self.is_searching = true,
            KeyCode::Char('r') => return Some(refresh()),
            KeyCode::Enter => return self.selected().map(|(id, _)| Action::OpenItem(id.to_string())),
            KeyCode::Char(' ') => return self.selected().map(|(id, _)| Action::ToggleItem(id.to_string())),
            KeyCode::Right => return self.selected().filter(|(_, expanded)| *expanded == Some(false)).map(|(id, _)| Action::ToggleItem(id.to_string())),
            KeyCode::Left => {
                if let Some((id, Some(true))) = self.selected() {
                    return Some(Action::ToggleItem(id.to_string()));
                }
                let depth = self.rows.get(self.list.selected)?.depth;
                let parent = self.rows[..self.list.selected].iter().rposition(|row| row.depth < depth);
                self.list.select(parent.unwrap_or(self.list.selected));
            }
            _ => {}
        }
        None
    }

    /// The item selected, and whether it is open.
    fn selected(&self) -> Option<(&str, Option<bool>)> {
        match &self.rows.get(self.list.selected)?.what {
            What::Item { id, expanded, .. } => Some((id, *expanded)),
            What::Unread(_) => None,
        }
    }

    /// Draw `tree` under its search, with a button for a new query when the plugin `runs_text`.
    pub fn draw(&mut self, painter: &mut Painter, area: Rect, has_keyboard: bool, tree: &PluginTree, runs_text: bool) {
        let mut right = painter.button_before(area.right(), area.y, " ⟳ ", theme::FOREGROUND, refresh());
        if runs_text {
            let new = Command::NewText { text: String::new(), context: None, run: false };
            right = painter.button_before(right, area.y, " + ", theme::FOREGROUND, Action::send(new));
        }
        let search = Rect { width: right.saturating_sub(area.x), height: 1, ..area };
        self.search.placeholder = format!("Search {} (/)", tree.title.to_lowercase());
        self.search.draw(painter, search, has_keyboard && self.is_searching);
        painter.hits.add(search, Action::SearchItems);
        let mut body = Rect { y: area.y + 1, height: area.height.saturating_sub(1), ..area };
        let says = match &tree.error {
            Some(error) => Some((error.replace('\n', " "), theme::ERROR)),
            None if tree.loading && tree.roots.is_none() => Some(("Connecting...".to_string(), theme::MUTED)),
            None => None,
        };
        if let Some((says, color)) = says {
            let lines = text::wrap(&says, usize::from(body.width.saturating_sub(2)));
            for line in lines.iter().take(usize::from(body.height)) {
                painter.text(body.x + 1, body.y, body.width.saturating_sub(2), line, color);
                (body.y, body.height) = (body.y + 1, body.height - 1);
            }
        }
        self.make_rows(tree);
        let shown = self.list.visible(self.rows.len(), body.height);
        painter.scrollbar(body, shown.start, self.rows.len());
        for (ix, y) in shown.zip(body.y..) {
            let line = Rect { y, height: 1, width: body.width.saturating_sub(1), ..body };
            if has_keyboard && !self.is_searching && self.list.selected == ix {
                painter.select_row(line);
            } else if painter.is_hovered(line) {
                painter.tint(line, theme::HOVER);
            }
            self.rows[ix].draw(painter, line);
        }
    }
}

impl Row {
    fn draw(&self, painter: &mut Painter, line: Rect) {
        let x = line.x + 1 + self.depth * INDENT;
        let columns = line.right().saturating_sub(x);
        let (id, label, detail, icon, expanded) = match &self.what {
            What::Unread(says) => {
                painter.text(x + 2, line.y, columns.saturating_sub(2), says, theme::MUTED);
                return;
            }
            What::Item { id, label, detail, icon, expanded } => (id, label, detail, *icon, *expanded),
        };
        let arrow = match expanded {
            Some(true) => "▾",
            Some(false) => "▸",
            None => " ",
        };
        painter.text(x, line.y, columns.min(1), arrow, theme::MUTED);
        let (glyph, color) = look_of(icon);
        painter.text(x + 2, line.y, columns.saturating_sub(2).min(1), glyph, color);
        let label = 4 + painter.text(x + 4, line.y, columns.saturating_sub(4), label, theme::FOREGROUND);
        painter.text(x + label + 1, line.y, columns.saturating_sub(label + 1), detail, theme::MUTED);
        let menu = Action::ShowMenu(MenuOf::Item(id.clone()), Position { x: x + 4, y: line.y + 1 });
        painter.hits.add_with_menu(line, Action::ClickItem(id.clone()), menu);
    }
}

/// Reads the whole tree again.
fn refresh() -> Action {
    Action::send(Command::RefreshTreeItem { item: None })
}

/// The symbol an item is drawn with, and its color.
fn look_of(icon: ItemIcon) -> (&'static str, Color) {
    match icon {
        ItemIcon::Database => ("◍", theme::GOLD),
        ItemIcon::Folder => ("▪", colors::FOLDER),
        ItemIcon::Table => ("▦", theme::ACCENT),
        ItemIcon::Eye => ("◉", theme::ACCENT),
        ItemIcon::Workflow => ("»", theme::ACCENT),
        ItemIcon::Function => ("ƒ", theme::ACCENT),
        ItemIcon::Column => ("▯", theme::MUTED),
        ItemIcon::Key => ("♦", theme::GOLD),
        ItemIcon::Link => ("→", theme::MUTED),
        ItemIcon::List => ("≡", theme::MUTED),
        ItemIcon::Other => ("·", theme::MUTED),
    }
}

/// Add the row of `node` and those of its children that show, when it or something under it
/// matches `query`; whether it does.
fn add_node(node: &TreeNode, depth: u16, query: &str, expanded: &HashSet<String>, rows: &mut Vec<Row>) -> bool {
    let item = &node.item;
    // What is under an item that matches shows as without a search.
    let query = match item.label.to_lowercase().contains(query) {
        true => "",
        false => query,
    };
    let is_open = !query.is_empty() || expanded.contains(&item.id);
    let before = rows.len();
    let what = What::Item { id: item.id.clone(), label: item.label.clone(), detail: item.detail.clone(), icon: item.icon, expanded: item.expandable.then_some(is_open) };
    rows.push(Row { depth, what });
    let mut matches = query.is_empty();
    if item.expandable && is_open {
        match (&node.children, &node.error) {
            (Some(children), None) => {
                for child in children {
                    matches |= add_node(child, depth + 1, query, expanded, rows);
                }
            }
            (_, Some(error)) => rows.push(Row { depth: depth + 1, what: What::Unread(error.replace('\n', " ")) }),
            (None, None) => rows.push(Row { depth: depth + 1, what: What::Unread("Loading...".into()) }),
        }
    }
    if !matches {
        rows.truncate(before);
    }
    matches
}

#[cfg(test)]
mod tests {
    use code_code_core::plugin::view::TreeItem;

    use super::*;

    fn node(id: &str, children: Option<Vec<TreeNode>>) -> TreeNode {
        let expandable = !matches!(&children, Some(children) if children.is_empty());
        let item = TreeItem { id: id.into(), label: id.into(), detail: String::new(), kind: String::new(), icon: ItemIcon::Other, expandable };
        TreeNode { children, ..TreeNode::new(item, Vec::new()) }
    }

    fn shown(panel: &mut PluginTreePanel, tree: &PluginTree) -> Vec<String> {
        panel.make_rows(tree);
        let says = |row: &Row| match &row.what {
            What::Item { label, .. } => label.clone(),
            What::Unread(says) => says.clone(),
        };
        panel.rows.iter().map(|row| format!("{}{}", " ".repeat(row.depth.into()), says(row))).collect()
    }

    fn server() -> PluginTree {
        let shop = node("shop", Some(vec![node("orders", Some(Vec::new())), node("users", Some(Vec::new()))]));
        PluginTree { title: "Databases".into(), roots: Some(vec![shop, node("stats", None)]), ..PluginTree::default() }
    }

    #[test]
    fn an_item_opened_says_that_its_children_are_being_read() {
        let (mut panel, tree) = (PluginTreePanel::default(), server());
        assert_eq!(shown(&mut panel, &tree), ["shop", "stats"]);
        panel.toggle("stats");
        assert_eq!(shown(&mut panel, &tree), ["shop", "stats", " Loading..."]);
        panel.toggle("stats");
        panel.toggle("shop");
        assert_eq!(shown(&mut panel, &tree), ["shop", " orders", " users", "stats"]);
    }

    #[test]
    fn a_search_shows_what_matches_under_what_it_is_in() {
        let (mut panel, tree) = (PluginTreePanel::default(), server());
        panel.search.set("USER");
        assert_eq!(shown(&mut panel, &tree), ["shop", " users"]);
        panel.search.set("shop");
        assert_eq!(shown(&mut panel, &tree), ["shop"]);
    }
}
