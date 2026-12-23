//! The Debug tab: the call stack of the paused program, the variables of the frame chosen
//! in it, and the watch expressions, one of them at a time.

use code_code_core::paths;
use code_code_core::workspace::{Command, DebugSection, DebugView, VariableTree};
use code_code_tui_kit::theme;
use ratatui::crossterm::event::{KeyCode, KeyEvent};
use ratatui::layout::Rect;
use ratatui::style::{Modifier, Style};

use crate::app::Action;
use crate::ui::{ListState, Painter};

#[derive(Default)]
pub struct DebugPanel {
    lists: [ListState; 3],
    /// Where the lists were drawn, by section.
    section: DebugSection,
}

/// How many rows `section` has.
fn len(view: &DebugView, section: DebugSection) -> usize {
    match tree_of(section) {
        Some(tree) => view.rows(tree).len(),
        None => view.frames().len(),
    }
}

/// The variables `section` shows; `None` for the call stack.
fn tree_of(section: DebugSection) -> Option<VariableTree> {
    match section {
        DebugSection::CallStack => None,
        DebugSection::Locals => Some(VariableTree::Locals),
        DebugSection::Watch => Some(VariableTree::Watch),
    }
}

impl DebugPanel {
    fn list(&mut self, section: DebugSection) -> &mut ListState {
        &mut self.lists[section as usize]
    }

    pub fn scroll(&mut self, rows: isize) {
        let section = self.section;
        self.list(section).scroll(rows);
    }

    pub fn key(&mut self, key: KeyEvent, view: &DebugView) -> Option<Action> {
        let section = view.section();
        let len = len(view, section);
        let sections = DebugSection::ALL;
        let at = section as usize;
        let show = |ix: usize| Some(Action::send(Command::SelectDebugSection { section: sections[ix % sections.len()] }));
        match key.code {
            KeyCode::Up => self.list(section).move_by(-1, len),
            KeyCode::Down => self.list(section).move_by(1, len),
            KeyCode::Tab => return show(at + 1),
            KeyCode::BackTab => return show(at + sections.len() - 1),
            KeyCode::Char('+' | 'a') => return Some(Action::AddWatch),
            KeyCode::Enter | KeyCode::Char(' ') if len > 0 => return Some(choose(section, self.list(section).selected)),
            KeyCode::Delete if section == DebugSection::Watch && len > 0 => {
                let ix = self.list(section).selected;
                return Some(Action::send(Command::RemoveWatchRow { ix }));
            }
            _ => {}
        }
        None
    }

    pub fn draw(&mut self, painter: &mut Painter, area: Rect, has_keyboard: bool, view: &DebugView) {
        self.section = view.section();
        let section = self.section;
        let mut x = area.x + 1;
        for choice in DebugSection::ALL {
            let style = match choice == section {
                true => Style::new().fg(theme::BRIGHT).bg(theme::ACTIVE),
                false => Style::new().fg(theme::MUTED),
            };
            x += painter.button(x, area.y, &format!(" {} ", choice.title()), style, Action::send(Command::SelectDebugSection { section: choice }));
        }
        painter.button(x + 1, area.y, " + Watch ", theme::ACCENT, Action::AddWatch);
        let body = Rect { y: area.y + 1, height: area.height.saturating_sub(1), ..area };
        let len = len(view, section);
        if len == 0 {
            let says = match section {
                DebugSection::Watch => "No watch expressions",
                _ => view.message(),
            };
            painter.text(body.x + 1, body.y, body.width.saturating_sub(2), says, theme::MUTED);
            return;
        }
        let shown = self.list(section).visible(len, body.height);
        let selected = self.list(section).selected;
        painter.scrollbar(body, shown.start, len);
        for (line, ix) in shown.enumerate() {
            let line = Rect { y: body.y + line as u16, height: 1, width: body.width.saturating_sub(1), ..body };
            if has_keyboard && selected == ix {
                painter.select_row(line);
            } else if painter.is_hovered(line) {
                painter.tint(line, theme::HOVER);
            }
            painter.hits.add(line, choose(section, ix));
            match tree_of(section) {
                Some(tree) => draw_variable(painter, line, view, tree, ix),
                None => draw_frame(painter, line, view, ix),
            }
        }
    }
}

/// What choosing row `ix` of `section` does: shows the frame, or opens the variable.
fn choose(section: DebugSection, ix: usize) -> Action {
    Action::send(match tree_of(section) {
        Some(tree) => Command::ToggleVariable { tree, ix },
        None => Command::SelectFrame { ix },
    })
}

fn draw_frame(painter: &mut Painter, line: Rect, view: &DebugView, ix: usize) {
    let frame = &view.frames()[ix];
    let place = frame.path().map(|path| format!("{}:{}", paths::file_name(path), frame.line));
    // Frames without source (framework code) are dimmed, as in Visual Studio.
    let mut style = match place {
        Some(_) => Style::new().fg(theme::FOREGROUND),
        None => Style::new().fg(theme::MUTED),
    };
    if view.selected_frame() == Some(ix) {
        painter.text(line.x, line.y, 1, "▶", theme::GOLD);
        style = style.add_modifier(Modifier::BOLD);
    }
    let right = painter.text_before(line.right(), line.y, &place.unwrap_or_default(), theme::MUTED);
    painter.text(line.x + 2, line.y, right.saturating_sub(line.x + 3), &frame.name, style);
}

fn draw_variable(painter: &mut Painter, line: Rect, view: &DebugView, tree: VariableTree, ix: usize) {
    let row = &view.rows(tree)[ix];
    let arrow = match (row.variable.variables_reference != 0, row.expanded) {
        (false, _) => " ",
        (true, true) => "▾",
        (true, false) => "▸",
    };
    let x = line.x + 1 + 2 * row.depth as u16;
    painter.text(x, line.y, 1, arrow, theme::MUTED);
    let mut right = line.right();
    if tree == VariableTree::Watch && row.depth == 0 {
        right = painter.button_before(right, line.y, " × ", theme::MUTED, Action::send(Command::RemoveWatchRow { ix }));
    }
    let columns = right.saturating_sub(x + 2);
    let end = x + 2 + painter.text(x + 2, line.y, columns * 9 / 20, &row.variable.name, theme::FOREGROUND);
    let mut value = row.variable.value.replace('\n', " ");
    if let Some(type_name) = &row.variable.type_name {
        value.push_str(&format!("  {type_name}"));
    }
    painter.text(end + 2, line.y, right.saturating_sub(end + 2), &value, theme::MUTED);
}
