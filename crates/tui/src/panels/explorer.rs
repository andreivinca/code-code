//! The Explorer: the files of the project, as its plugin arranges them.

use std::collections::HashSet;
use std::path::{Path, PathBuf};

use code_code_core::explorer::{self, Node, NodeKind};
use code_code_core::workspace::WorkspaceState;
use code_code_tui_kit::theme;
use ratatui::crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use ratatui::layout::{Position, Rect};
use ratatui::style::{Modifier, Style};

use super::colors;
use crate::app::Action;
use crate::overlays::MenuOf;
use crate::ui::{ListState, Painter};

/// The columns a row is drawn further in than the one it is in.
const INDENT: u16 = 2;

struct Row {
    id: String,
    label: String,
    depth: u16,
    /// Whether it is open; `None` for a row that opens nothing.
    expanded: Option<bool>,
}

#[derive(Default)]
pub struct Explorer {
    expanded: HashSet<String>,
    pub list: ListState,
    /// The file copied, to be pasted.
    pub copied: Option<PathBuf>,
    rows: Vec<Row>,
    /// The scan the rows were made of; `None` when they are to be made again.
    revision: Option<u64>,
    /// How many requests to reveal a file were followed.
    revealed: u64,
}

impl Explorer {
    /// Bring the rows in line with the last scan, and show the file asked for.
    pub fn reconcile(&mut self, state: &dyn WorkspaceState) {
        let Some(root) = state.explorer() else {
            self.rows.clear();
            return;
        };
        if self.expanded.is_empty() {
            explorer::default_expanded(root, &mut self.expanded);
        }
        let (path, count) = state.reveal_request();
        if let Some(path) = path.filter(|_| count > self.revealed) {
            self.revealed = count;
            self.reveal(root, path);
        }
        if self.revision != Some(state.explorer_revision()) {
            self.rows.clear();
            self.add_rows(root, 0);
            self.revision = Some(state.explorer_revision());
        }
    }

    /// Open the folders of the file at `path` and select it.
    fn reveal(&mut self, root: &Node, path: &Path) {
        let (id, mut trail) = (explorer::file_id(path), Vec::new());
        if explorer::ancestors_of(root, &id, &mut trail) {
            self.expanded.extend(trail);
            self.rows.clear();
            self.add_rows(root, 0);
            if let Some(ix) = self.rows.iter().position(|row| row.id == id) {
                self.list.select(ix);
            }
        }
    }

    fn add_rows(&mut self, node: &Node, depth: u16) {
        let opens = !node.children.is_empty() || matches!(explorer::kind_of(&node.id), NodeKind::Folder);
        let expanded = opens.then(|| self.expanded.contains(&node.id));
        self.rows.push(Row { id: node.id.clone(), label: node.label.clone(), depth, expanded });
        if expanded == Some(true) {
            for child in &node.children {
                self.add_rows(child, depth + 1);
            }
        }
    }

    pub fn toggle(&mut self, id: &str) {
        if !self.expanded.remove(id) {
            self.expanded.insert(id.to_string());
        }
        self.revision = None;
        if let Some(ix) = self.rows.iter().position(|row| row.id == id) {
            self.list.select(ix);
        }
    }

    pub fn key(&mut self, key: KeyEvent) -> Option<Action> {
        let len = self.rows.len();
        let selected = self.rows.get(self.list.selected);
        match key.code {
            KeyCode::Up => self.list.move_by(-1, len),
            KeyCode::Down => self.list.move_by(1, len),
            KeyCode::PageUp => self.list.move_by(-20, len),
            KeyCode::PageDown => self.list.move_by(20, len),
            KeyCode::Home => self.list.select(0),
            KeyCode::End => self.list.move_by(len as isize, len),
            KeyCode::Enter => return selected.map(Row::enter),
            KeyCode::Char(' ') => return selected.map(Row::action),
            KeyCode::Right if selected.is_some_and(|row| row.expanded == Some(false)) => return selected.map(Row::action),
            KeyCode::Left if selected.is_some_and(|row| row.expanded == Some(true)) => return selected.map(Row::action),
            KeyCode::Left => {
                let depth = selected?.depth;
                let parent = self.rows[..self.list.selected].iter().rposition(|row| row.depth < depth);
                self.list.select(parent.unwrap_or(0));
            }
            KeyCode::Char('c') if key.modifiers == KeyModifiers::CONTROL => {
                let file = selected.filter(|row| explorer::kind_of(&row.id) == NodeKind::File)?;
                return explorer::path_of(&file.id).map(Action::CopyFile);
            }
            KeyCode::Char('v') if key.modifiers == KeyModifiers::CONTROL => return selected.map(|row| Action::PasteAt(row.id.clone())),
            KeyCode::F(2) => return selected.and_then(|row| explorer::path_of(&row.id)).map(Action::RenamePath),
            KeyCode::Delete => return selected.and_then(|row| explorer::path_of(&row.id)).map(Action::DeletePath),
            _ => {}
        }
        None
    }

    pub fn draw(&mut self, painter: &mut Painter, area: Rect, has_keyboard: bool, state: &dyn WorkspaceState) {
        self.reconcile(state);
        if self.rows.is_empty() {
            let says = match state.project_info() {
                Some(_) => "Reading files...",
                None => "No project open",
            };
            painter.text(area.x + 1, area.y, area.width.saturating_sub(2), says, theme::MUTED);
            return;
        }
        let emphasized = state.emphasized_rows();
        let active = state.docs().active().filter(|document| !document.is_diff()).map(|document| explorer::file_id(&document.path));
        let shown = self.list.visible(self.rows.len(), area.height);
        painter.scrollbar(area, shown.start, self.rows.len());
        for (line, ix) in shown.enumerate() {
            let row = &self.rows[ix];
            let line = Rect { y: area.y + line as u16, height: 1, width: area.width.saturating_sub(1), ..area };
            if active.as_ref() == Some(&row.id) {
                painter.tint(line, theme::ACTIVE);
            } else if painter.is_hovered(line) {
                painter.tint(line, theme::HOVER);
            }
            if has_keyboard && self.list.selected == ix {
                painter.select_row(line);
            }
            row.draw(painter, line, emphasized.contains(&row.id));
        }
    }
}

impl Row {
    fn action(&self) -> Action {
        match self.expanded {
            Some(_) => Action::ToggleRow(self.id.clone()),
            None => Action::OpenRow(self.id.clone()),
        }
    }

    /// What Enter does: it opens a file, also one with others under it, and else what a click does.
    fn enter(&self) -> Action {
        match explorer::kind_of(&self.id) {
            NodeKind::File => Action::OpenRow(self.id.clone()),
            _ => self.action(),
        }
    }

    fn draw(&self, painter: &mut Painter, line: Rect, emphasized: bool) {
        let arrow = match self.expanded {
            Some(true) => "▾",
            Some(false) => "▸",
            None => " ",
        };
        let color = match explorer::kind_of(&self.id) {
            NodeKind::File => colors::FILE,
            NodeKind::Folder | NodeKind::Group => colors::FOLDER,
            NodeKind::Root | NodeKind::Project => theme::ACCENT,
        };
        let mut style = Style::new().fg(color);
        if emphasized {
            style = style.fg(theme::BRIGHT).add_modifier(Modifier::BOLD);
        }
        let x = line.x + 1 + self.depth * INDENT;
        let columns = line.right().saturating_sub(x);
        painter.text(x, line.y, columns.min(1), arrow, theme::MUTED);
        painter.text(x + 2, line.y, columns.saturating_sub(2), &self.label, style);
        let menu = Action::ShowMenu(MenuOf::Row(self.id.clone()), Position { x: x + 2, y: line.y + 1 });
        painter.hits.add_with_menu(line, self.action(), menu);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn enter_opens_a_file_with_others_under_it_and_space_unfolds_it() {
        let row = |id: String| Row { id, label: String::new(), depth: 0, expanded: Some(false) };
        let rows = vec![row(explorer::file_id(Path::new("/app/appsettings.json"))), row(explorer::dir_id(Path::new("/app/src")))];
        let mut explorer = Explorer { rows, ..Explorer::default() };
        let mut press = |code: KeyCode| explorer.key(KeyEvent::new(code, KeyModifiers::NONE));
        assert!(matches!(press(KeyCode::Enter), Some(Action::OpenRow(_))));
        assert!(matches!(press(KeyCode::Char(' ')), Some(Action::ToggleRow(_))));
        press(KeyCode::Down);
        assert!(matches!(press(KeyCode::Enter), Some(Action::ToggleRow(_))));
    }
}
