//! The Changes panel: the git working tree's changed files, as a tree of their folders or
//! as a list. Choosing one shows what changed in it.

use std::path::PathBuf;

use code_code_core::git::{Change, ChangeKind, ChangeNode, change_tree};
use code_code_core::handle::WorkspaceHandle;
use code_code_core::state::ChangesLayout;
use code_code_core::workspace::{Command, Pending, RepoChanges, Reply};
use code_code_tui_kit::theme::{self, rgb};
use ratatui::crossterm::event::{KeyCode, KeyEvent};
use ratatui::layout::{Position, Rect};
use ratatui::style::{Color, Modifier, Style};

use super::colors;
use crate::app::Action;
use crate::overlays::MenuOf;
use crate::ui::{ListState, Painter};

/// The columns a row is drawn further in than the folder it is in.
const INDENT: u16 = 2;

struct Row {
    label: String,
    /// Beside the label: the folder of a file in the list.
    detail: String,
    depth: u16,
    /// The changed files it stands for: itself, or those in the folder.
    files: Vec<usize>,
    is_folder: bool,
}

#[derive(Default)]
pub struct ChangesPanel {
    root: Option<PathBuf>,
    changes: Vec<Change>,
    loaded: bool,
    is_reading: bool,
    rows: Vec<Row>,
    layout: ChangesLayout,
    pub list: ListState,
}

/// The color of a file's change.
pub fn color_of(kind: ChangeKind) -> Color {
    match kind {
        ChangeKind::Modified => rgb(0xe2c08d),
        ChangeKind::Added | ChangeKind::Untracked => rgb(0x73c991),
        ChangeKind::Deleted => rgb(0xc74e39),
        ChangeKind::Renamed => rgb(0x6fa8dc),
        ChangeKind::Conflicted => theme::ERROR,
    }
}

impl ChangesPanel {
    pub fn count(&self) -> usize {
        self.changes.len()
    }

    /// Whether the files read are of a git repository.
    pub fn is_repo(&self) -> bool {
        self.root.is_some()
    }

    /// Read the changes of `workspace` again; `None` while they are being read.
    pub fn reading(&mut self, workspace: &WorkspaceHandle) -> Option<Pending> {
        if self.is_reading {
            return None;
        }
        self.is_reading = true;
        Some(workspace.send(Command::GitChanges))
    }

    /// Show the changes read; what was read last stays when the workspace could not be asked.
    pub fn take(&mut self, answer: anyhow::Result<Reply>) {
        self.is_reading = false;
        let Ok(Reply::Changes(repository)) = answer else {
            return;
        };
        self.loaded = true;
        (self.root, self.changes) = match repository {
            Some(RepoChanges { root, changes }) => (Some(root), changes),
            None => (None, Vec::new()),
        };
        self.lay_out();
    }

    /// Make the rows of the changes, in the panel's layout.
    fn lay_out(&mut self) {
        self.rows = match self.layout {
            ChangesLayout::Tree => {
                let mut rows = Vec::new();
                add_nodes(change_tree(self.changes.iter().map(|change| change.rel.as_str()).enumerate()), 0, &mut rows);
                rows
            }
            ChangesLayout::List => self.changes.iter().enumerate().map(|(ix, change)| {
                let (folder, name) = change.rel.rsplit_once('/').unwrap_or(("", &change.rel));
                Row { label: name.into(), detail: folder.into(), depth: 0, files: vec![ix], is_folder: false }
            }).collect(),
        };
    }

    /// Select the changed file `ix`; what shows its changes.
    pub fn open(&mut self, ix: usize) -> Option<(Change, PathBuf)> {
        if let Some(row) = self.rows.iter().position(|row| !row.is_folder && row.files == [ix]) {
            self.list.select(row);
        }
        Some((self.changes.get(ix)?.clone(), self.root.clone()?))
    }

    pub fn at(&self, files: &[usize]) -> Vec<Change> {
        files.iter().filter_map(|ix| self.changes.get(*ix)).cloned().collect()
    }

    pub fn key(&mut self, key: KeyEvent) -> Option<Action> {
        let len = self.rows.len();
        match key.code {
            KeyCode::Up => self.list.move_by(-1, len),
            KeyCode::Down => self.list.move_by(1, len),
            KeyCode::PageUp => self.list.move_by(-20, len),
            KeyCode::PageDown => self.list.move_by(20, len),
            KeyCode::Char('r') => return Some(Action::RefreshChanges),
            KeyCode::Enter | KeyCode::Char(' ') => return self.rows.get(self.list.selected).and_then(Row::action),
            KeyCode::Delete => return self.rows.get(self.list.selected).map(|row| Action::Revert(self.at(&row.files))),
            _ => {}
        }
        None
    }

    pub fn draw(&mut self, painter: &mut Painter, area: Rect, has_keyboard: bool, layout: ChangesLayout) {
        if self.layout != layout {
            self.layout = layout;
            self.lay_out();
        }
        let mut x = area.x + 1;
        let mut hint = None;
        for (icon, name, choice) in [(" ≡ ", "Show as List", ChangesLayout::List), (" ⊢ ", "Show as Tree", ChangesLayout::Tree)] {
            let style = match choice == layout {
                true => Style::new().fg(theme::BRIGHT).bg(theme::ACTIVE),
                false => Style::new().fg(theme::MUTED),
            };
            let button = Rect { x, width: painter.button(x, area.y, icon, style, Action::SetChangesLayout(choice)), height: 1, ..area };
            hint = hint.or(painter.is_hovered(button).then_some(name));
            x += button.width + 1;
        }
        let refresh = painter.button_before(area.right(), area.y, " ↻ ", theme::MUTED, Action::RefreshChanges);
        let status = match (&self.root, self.changes.len()) {
            (None, _) if !self.loaded => "Reading changes...",
            (None, _) => "Not a git repository",
            (Some(_), 0) => "No changes",
            (Some(_), _) => "",
        };
        painter.text(x + 1, area.y, refresh.saturating_sub(x + 1), hint.unwrap_or(status), theme::MUTED);
        let body = Rect { y: area.y + 1, height: area.height.saturating_sub(1), ..area };
        let shown = self.list.visible(self.rows.len(), body.height);
        painter.scrollbar(body, shown.start, self.rows.len());
        for (line, ix) in shown.enumerate() {
            let line = Rect { y: body.y + line as u16, height: 1, width: body.width.saturating_sub(1), ..body };
            if has_keyboard && self.list.selected == ix {
                painter.select_row(line);
            } else if painter.is_hovered(line) {
                painter.tint(line, theme::HOVER);
            }
            self.draw_row(painter, line, &self.rows[ix]);
        }
    }

    fn draw_row(&self, painter: &mut Painter, line: Rect, row: &Row) {
        let x = line.x + 1 + row.depth * INDENT;
        let columns = line.right().saturating_sub(x + 3);
        let menu = Action::ShowMenu(MenuOf::Changes(row.files.clone()), Position { x: x + 2, y: line.y + 1 });
        painter.hits.add_with_menu(line, row.action().unwrap_or(Action::Nothing), menu);
        if row.is_folder {
            painter.text(x, line.y, 1, "▾", theme::MUTED);
            painter.text(x + 2, line.y, columns, &row.label, colors::FOLDER);
            return;
        }
        let Some(change) = row.files.first().and_then(|ix| self.changes.get(*ix)) else {
            return;
        };
        let mut style = Style::new().fg(colors::FILE);
        if change.kind == ChangeKind::Deleted {
            style = style.fg(theme::MUTED).add_modifier(Modifier::CROSSED_OUT);
        }
        let end = x + 2 + painter.text(x + 2, line.y, columns, &row.label, style);
        painter.text(end + 1, line.y, line.right().saturating_sub(end + 4), &row.detail, theme::MUTED);
        painter.text_before(line.right() - 1, line.y, change.kind.letter(), color_of(change.kind));
    }
}

impl Row {
    fn action(&self) -> Option<Action> {
        match (self.is_folder, self.files.as_slice()) {
            (false, [ix]) => Some(Action::OpenChange(*ix)),
            _ => None,
        }
    }
}

/// Add the rows of `nodes` and what is in them; the changed files they stand for.
fn add_nodes(nodes: Vec<ChangeNode>, depth: u16, rows: &mut Vec<Row>) -> Vec<usize> {
    let mut all = Vec::new();
    for node in nodes {
        match node {
            ChangeNode::Folder { label, children, .. } => {
                let at = rows.len();
                rows.push(Row { label, detail: String::new(), depth, files: Vec::new(), is_folder: true });
                let files = add_nodes(children, depth + 1, rows);
                all.extend(&files);
                rows[at].files = files;
            }
            ChangeNode::File { ix, name } => {
                all.push(ix);
                rows.push(Row { label: name, detail: String::new(), depth, files: vec![ix], is_folder: false });
            }
        }
    }
    all
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_folder_stands_for_every_file_in_it() {
        let mut rows = Vec::new();
        add_nodes(change_tree(["src/ui/a.rs", "src/b.rs", "README.md"].into_iter().enumerate()), 0, &mut rows);
        let shown: Vec<_> = rows.iter().map(|row| (row.label.as_str(), row.depth, row.files.clone())).collect();
        assert_eq!(shown, [("src", 0, vec![0, 1]), ("ui", 1, vec![0]), ("a.rs", 2, vec![0]), ("b.rs", 1, vec![1]), ("README.md", 0, vec![2])]);
    }
}
