//! The Search panel: text found across the project's files, as it is typed.

use std::collections::HashSet;
use std::path::PathBuf;
use std::time::Duration;

use code_code_core::handle::WorkspaceHandle;
use code_code_core::runtime;
use code_code_core::search::{FileMatches, SearchOptions};
use code_code_core::workspace::{Command, Reply, SearchResults};
use code_code_tui_kit::theme;
use ratatui::crossterm::event::{KeyCode, KeyEvent};
use ratatui::layout::Rect;
use ratatui::style::Style;

use super::colors;
use crate::app::{Action, SearchOption};
use crate::ui::{ListState, Painter, TextField, text};

/// How long typing pauses before the files are searched.
const PAUSE: Duration = Duration::from_millis(150);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Row {
    File(usize),
    Match { file: usize, found: usize },
}

pub struct SearchPanel {
    field: TextField,
    /// Whether the list has the keyboard, rather than the box to type in.
    in_list: bool,
    options: SearchOptions,
    files: Vec<FileMatches>,
    truncated: bool,
    error: Option<String>,
    searching: bool,
    /// Grows with every search, so that a slower, older one does not replace its results.
    generation: u64,
    folded: HashSet<usize>,
    pub list: ListState,
}

impl Default for SearchPanel {
    fn default() -> Self {
        Self {
            field: TextField::new("Search"),
            in_list: false,
            options: SearchOptions::default(),
            files: Vec::new(),
            truncated: false,
            error: None,
            searching: false,
            generation: 0,
            folded: HashSet::new(),
            list: ListState::default(),
        }
    }
}

impl SearchPanel {
    pub fn query(&self) -> &str {
        self.field.text()
    }

    /// Give the box the keyboard, with `query` in it when given.
    pub fn focus(&mut self, query: Option<String>) {
        self.in_list = false;
        if let Some(query) = query.filter(|query| !query.contains('\n')) {
            self.field.set(query);
        }
    }

    pub fn paste(&mut self, text: &str) {
        self.field.insert(text);
        self.in_list = false;
    }

    pub fn toggle_option(&mut self, option: SearchOption) {
        let on = match option {
            SearchOption::MatchCase => &mut self.options.match_case,
            SearchOption::WholeWord => &mut self.options.whole_word,
            SearchOption::Regex => &mut self.options.regex,
        };
        *on = !*on;
    }

    pub fn toggle_file(&mut self, file: usize) {
        if !self.folded.remove(&file) {
            self.folded.insert(file);
        }
    }

    /// Search the files of `workspace` once typing pauses; what is found goes to
    /// [`Self::take`] with the number of the search.
    pub fn searching(&mut self, workspace: &WorkspaceHandle) -> impl Future<Output = (u64, anyhow::Result<Reply>)> + use<> {
        self.generation += 1;
        let (generation, query, options, workspace) = (self.generation, self.query().to_string(), self.options, workspace.downgrade());
        self.searching = !query.is_empty();
        async move {
            let nothing = Reply::Search(SearchResults { files: Vec::new(), truncated: false });
            if query.is_empty() {
                return (generation, Ok(nothing));
            }
            runtime::sleep(PAUSE).await;
            let answer = workspace.upgrade().map(|workspace| workspace.send(Command::Search { query, options }));
            match answer {
                Some(answer) => (generation, answer.await),
                None => (generation, Ok(nothing)),
            }
        }
    }

    /// Show what search `generation` found, unless another one started since.
    pub fn take(&mut self, generation: u64, found: anyhow::Result<Reply>) {
        if generation != self.generation {
            return;
        }
        self.searching = false;
        self.folded.clear();
        self.list = ListState::default();
        (self.files, self.truncated, self.error) = match found {
            Ok(Reply::Search(SearchResults { files, truncated })) => (files, truncated, None),
            Ok(_) => (Vec::new(), false, None),
            Err(error) => (Vec::new(), false, Some(format!("{error:#}"))),
        };
    }

    fn rows(&self) -> Vec<Row> {
        let mut rows = Vec::new();
        for (file, matches) in self.files.iter().enumerate() {
            rows.push(Row::File(file));
            if !self.folded.contains(&file) {
                rows.extend((0..matches.matches.len()).map(|found| Row::Match { file, found }));
            }
        }
        rows
    }

    /// Select match `found` of `file`; the place it is at.
    pub fn open(&mut self, file: usize, found: usize) -> Option<(PathBuf, usize, usize)> {
        let ix = self.rows().iter().position(|row| *row == Row::Match { file, found })?;
        self.list.select(ix);
        let matches = &self.files[file];
        let place = &matches.matches[found];
        Some((matches.path.clone(), place.line, place.column))
    }

    /// Select the match after the one selected, or before it; the place it is at.
    pub fn step(&mut self, forward: bool) -> Option<(PathBuf, usize, usize)> {
        let rows = self.rows();
        let (selected, len) = (self.list.selected, rows.len());
        let order: Vec<usize> = match forward {
            true => (selected + 1..len).chain(0..(selected + 1).min(len)).collect(),
            false => (0..selected.min(len)).rev().chain((selected..len).rev()).collect(),
        };
        order.into_iter().find_map(|ix| match rows[ix] {
            Row::Match { file, found } => Some((file, found)),
            Row::File(_) => None,
        }).and_then(|(file, found)| self.open(file, found))
    }

    pub fn key(&mut self, key: KeyEvent) -> Option<Action> {
        let rows = self.rows();
        if !self.in_list {
            match key.code {
                KeyCode::Down | KeyCode::Tab => self.in_list = true,
                KeyCode::Enter => return Some(Action::StepSearch(true)),
                _ => {
                    self.field.key(key);
                }
            }
            return None;
        }
        match key.code {
            KeyCode::Up if self.list.selected == 0 => self.in_list = false,
            KeyCode::Up => self.list.move_by(-1, rows.len()),
            KeyCode::Down => self.list.move_by(1, rows.len()),
            KeyCode::PageUp => self.list.move_by(-20, rows.len()),
            KeyCode::PageDown => self.list.move_by(20, rows.len()),
            KeyCode::Enter => return rows.get(self.list.selected).map(|row| row.action()),
            KeyCode::Tab | KeyCode::BackTab | KeyCode::Esc => self.in_list = false,
            KeyCode::Char(_) => {
                self.in_list = false;
                self.field.key(key);
            }
            _ => {}
        }
        None
    }

    fn status(&self) -> String {
        if let Some(error) = &self.error {
            return error.clone();
        }
        let total: usize = self.files.iter().map(|file| file.matches.len()).sum();
        match (self.query().is_empty(), self.searching, total) {
            (true, ..) => String::new(),
            (_, true, _) => "Searching...".into(),
            (_, _, 0) => "No results".into(),
            _ if self.truncated => format!("First {total} results in {} files", self.files.len()),
            _ => format!("{total} results in {} files", self.files.len()),
        }
    }

    pub fn draw(&mut self, painter: &mut Painter, area: Rect, has_keyboard: bool) {
        if area.height < 3 {
            return;
        }
        let options = [("Aa", self.options.match_case, SearchOption::MatchCase), ("ab", self.options.whole_word, SearchOption::WholeWord), (".*", self.options.regex, SearchOption::Regex)];
        let mut right = area.right();
        for (label, on, option) in options.into_iter().rev() {
            let style = match on {
                true => Style::new().fg(theme::BACKGROUND).bg(theme::ACCENT),
                false => Style::new().fg(theme::MUTED).bg(theme::INPUT),
            };
            right = painter.button_before(right, area.y, &format!(" {label} "), style, Action::SearchOption(option));
        }
        let field = Rect { width: right.saturating_sub(area.x), height: 1, ..area };
        self.field.draw(painter, field, has_keyboard && !self.in_list);
        painter.text(area.x + 1, area.y + 1, area.width.saturating_sub(2), &self.status(), theme::MUTED);
        let body = Rect { y: area.y + 2, height: area.height - 2, ..area };
        let rows = self.rows();
        let shown = self.list.visible(rows.len(), body.height);
        painter.scrollbar(body, shown.start, rows.len());
        for (line, ix) in shown.enumerate() {
            let line = Rect { y: body.y + line as u16, height: 1, width: body.width - 1, ..body };
            if self.list.selected == ix && self.in_list && has_keyboard {
                painter.select_row(line);
            } else if painter.is_hovered(line) {
                painter.tint(line, theme::HOVER);
            }
            self.draw_row(painter, line, rows[ix]);
            painter.hits.add(line, rows[ix].action());
        }
    }

    fn draw_row(&self, painter: &mut Painter, line: Rect, row: Row) {
        let columns = line.width.saturating_sub(2);
        match row {
            Row::File(ix) => {
                let file = &self.files[ix];
                let arrow = match self.folded.contains(&ix) {
                    true => "▸",
                    false => "▾",
                };
                painter.text(line.x + 1, line.y, 1, arrow, theme::MUTED);
                let count = painter.text_before(line.right(), line.y, &format!(" {}", file.matches.len()), theme::MUTED);
                let end = line.x + 3 + painter.text(line.x + 3, line.y, count.saturating_sub(line.x + 3), &file.name, colors::FILE);
                painter.text(end + 1, line.y, count.saturating_sub(end + 1), &file.dir, theme::MUTED);
            }
            Row::Match { file, found } => {
                let found = &self.files[file].matches[found];
                let (before, after) = found.preview.split_at(found.range.start);
                let (hit, after) = after.split_at(found.range.end - found.range.start);
                let area = Rect { x: line.x + 3, width: columns.saturating_sub(1), ..line };
                // The match stays in sight however long the line is.
                let skipped = (text::width(before) + text::width(hit)).saturating_sub(usize::from(area.width));
                let mut at = painter.cells_from(area, skipped, 0, before, Style::new().fg(theme::MUTED));
                at = painter.cells_from(area, skipped, at, hit, Style::new().fg(theme::BACKGROUND).bg(theme::WARNING));
                painter.cells_from(area, skipped, at, after, Style::new().fg(theme::MUTED));
            }
        }
    }
}

impl Row {
    fn action(self) -> Action {
        match self {
            Row::File(file) => Action::ToggleSearchFile(file),
            Row::Match { file, found } => Action::OpenMatch { file, found },
        }
    }
}

#[cfg(test)]
mod tests {
    use code_code_core::search::LineMatch;

    use super::*;

    fn found(name: &str, lines: &[usize]) -> FileMatches {
        let matches = lines.iter().map(|&line| LineMatch { line, column: 1, preview: "text".into(), range: 0..4 }).collect();
        FileMatches { path: name.into(), name: name.into(), dir: String::new(), matches }
    }

    #[test]
    fn results_step_from_file_to_file_and_around() {
        let mut panel = SearchPanel { files: vec![found("a", &[3, 9]), found("b", &[5])], ..SearchPanel::default() };
        let mut steps = |forward: bool| panel.step(forward).map(|(path, line, _)| (path.display().to_string(), line)).unwrap();
        assert_eq!([steps(true), steps(true), steps(true), steps(true)], [("a".into(), 3), ("a".into(), 9), ("b".into(), 5), ("a".into(), 3)]);
        assert_eq!([steps(false), steps(false)], [("b".into(), 5), ("a".into(), 9)]);
    }

    #[test]
    fn an_older_search_does_not_replace_a_newer_one() {
        let mut panel = SearchPanel { generation: 2, ..SearchPanel::default() };
        panel.take(1, Ok(Reply::Search(SearchResults { files: vec![found("a", &[1])], truncated: false })));
        assert!(panel.files.is_empty());
    }
}
