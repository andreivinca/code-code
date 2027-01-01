//! A list to choose from: the rows that have what is typed over them, under their headings,
//! and what choosing each does.

use std::borrow::Cow;

use ratatui::crossterm::event::{KeyCode, KeyEvent};
use ratatui::layout::{Position, Rect};
use ratatui::style::Color;

use crate::{ListState, Painter, TextField, text, theme};

/// The rows a page up or down moves by.
const PAGE_ROWS: isize = 8;
/// How many rows of a long section show until more are asked for, and how many come then.
const MORE_ROWS: usize = 6;
/// The rows over the list: the search and the space under it.
const SEARCH_ROWS: u16 = 2;

/// A row of a list; `A` says what choosing it does.
pub struct Choice<A> {
    /// The heading it is under; a new one is drawn before it.
    section: Cow<'static, str>,
    /// The lines that lead to it from the row it is under.
    branch: String,
    mark: (&'static str, Color),
    label: String,
    detail: String,
    /// What choosing it does; `None` for one that cannot be chosen.
    action: Option<A>,
    /// What Delete does to it.
    delete: Option<A>,
    /// What the right button does to it, which opens a menu at the place given.
    menu: Option<Box<dyn Fn(Position) -> A>>,
    /// It is what is chosen now.
    is_chosen: bool,
    /// It only says something: it stays whatever is searched.
    is_note: bool,
}

impl<A> Choice<A> {
    pub fn new(label: impl Into<String>, action: A) -> Self {
        Self { action: Some(action), is_note: false, ..Self::says(label) }
    }

    /// A row that only says something.
    pub fn says(label: impl Into<String>) -> Self {
        Self { section: "".into(), branch: String::new(), mark: (" ", theme::MUTED), label: label.into(), detail: String::new(), action: None, delete: None, menu: None, is_chosen: false, is_note: true }
    }

    pub fn under(self, section: impl Into<Cow<'static, str>>) -> Self {
        Self { section: section.into(), ..self }
    }

    pub fn branched(self, branch: String) -> Self {
        Self { branch, ..self }
    }

    pub fn marked(self, mark: (&'static str, Color)) -> Self {
        Self { mark, ..self }
    }

    pub fn chosen(self, is_chosen: bool) -> Self {
        match is_chosen {
            true => Self { is_chosen, ..self.marked(("✓", theme::ACCENT)) },
            false => self,
        }
    }

    pub fn detail(self, detail: impl Into<String>) -> Self {
        Self { detail: detail.into(), ..self }
    }

    pub fn deletes(self, delete: A) -> Self {
        Self { delete: Some(delete), ..self }
    }

    pub fn with_menu(self, menu: impl Fn(Position) -> A + 'static) -> Self {
        Self { menu: Some(Box::new(menu)), ..self }
    }

    /// It, to be chosen only when it `can`.
    pub fn only_if(self, can: bool) -> Self {
        Self { action: self.action.filter(|_| can), ..self }
    }

    fn matches(&self, words: &str) -> bool {
        let says = format!("{} {} {}", self.section, self.label, self.detail).to_lowercase();
        words.to_lowercase().split_whitespace().all(|word| says.contains(word))
    }
}

/// A line of the list drawn.
enum Line<'a> {
    Heading(&'a str),
    /// The choice at this index.
    Choice(usize),
}

/// The search over a list of choices, and which of them is selected.
pub struct ChoiceList {
    field: TextField,
    /// The lines, headings included; a choice that can be chosen is selected.
    lines: ListState,
    /// The selection is what is chosen now, until the user moves it or searches.
    follows_chosen: bool,
    /// How many rows of a long section show.
    limit: usize,
}

impl ChoiceList {
    pub fn new(placeholder: &str) -> Self {
        Self { field: TextField::new(placeholder), lines: ListState::default(), follows_chosen: true, limit: MORE_ROWS }
    }

    pub fn is_searching(&self) -> bool {
        !self.field.is_empty()
    }

    /// Those of `choices` that have what is typed, or a row that says none has.
    pub fn matching<A>(&self, choices: Vec<Choice<A>>) -> Vec<Choice<A>> {
        let mut found = self.found(choices);
        if self.is_searching() && found.iter().all(|choice| choice.is_note) {
            found.push(Choice::says("Nothing matches"));
        }
        found
    }

    /// The first [`Self::found`] of `choices`, a section of the list, then a row that does
    /// `more`, which is to call [`Self::load_more`], when there are others.
    pub fn first_found<A>(&self, choices: Vec<Choice<A>>, more: A) -> Vec<Choice<A>> {
        let mut found = self.found(choices);
        if found.len() > self.limit {
            let section = found[self.limit].section.clone();
            found.truncate(self.limit);
            found.push(Choice::new("Load more", more).under(section).marked(("↓", theme::ACCENT)));
        }
        found
    }

    /// Those of `choices` that have what is typed.
    pub fn found<A>(&self, mut choices: Vec<Choice<A>>) -> Vec<Choice<A>> {
        choices.retain(|choice| choice.is_note || choice.matches(self.field.text()));
        choices
    }

    pub fn load_more(&mut self) {
        self.limit += MORE_ROWS;
    }

    pub fn paste(&mut self, pasted: &str) {
        self.field.insert(pasted);
        self.start_over();
    }

    pub fn scroll(&mut self, rows: isize) {
        self.lines.scroll(rows);
    }

    /// Select the first of the choices, found anew.
    fn start_over(&mut self) {
        self.lines = ListState::default();
        self.follows_chosen = false;
        self.limit = MORE_ROWS;
    }

    /// What `key` does to `choices`.
    pub fn key<A: Clone>(&mut self, key: KeyEvent, choices: &[Choice<A>]) -> Option<A> {
        self.settle(choices);
        match key.code {
            KeyCode::Up => self.step(-1, choices),
            KeyCode::Down => self.step(1, choices),
            KeyCode::PageUp => self.step(-PAGE_ROWS, choices),
            KeyCode::PageDown => self.step(PAGE_ROWS, choices),
            KeyCode::Enter => return self.selected(choices)?.action.clone(),
            KeyCode::Delete => return self.selected(choices)?.delete.clone(),
            _ => {
                let typed = self.field.text().to_string();
                self.field.key(key);
                if self.field.text() != typed {
                    self.start_over();
                }
            }
        }
        None
    }

    fn selected<'a, A>(&self, choices: &'a [Choice<A>]) -> Option<&'a Choice<A>> {
        match lines_of(choices).get(self.lines.selected)? {
            Line::Choice(ix) => choices.get(*ix),
            Line::Heading(_) => None,
        }
    }

    /// Select the choice `by` further down (up when negative) of those that can be chosen.
    fn step<A>(&mut self, by: isize, choices: &[Choice<A>]) {
        let can = lines_to_choose(choices);
        let at = can.iter().position(|line| *line == self.lines.selected).unwrap_or_default();
        let to = at.saturating_add_signed(by).min(can.len().saturating_sub(1));
        if to == 0 {
            // What is over the first choice shows with it.
            self.lines.scroll(isize::MIN);
        }
        if let Some(line) = can.get(to) {
            self.lines.select(*line);
            self.follows_chosen = false;
        }
    }

    /// Have the selection on a choice that can be chosen, as the choices are now.
    fn settle<A>(&mut self, choices: &[Choice<A>]) {
        let can = lines_to_choose(choices);
        let is_chosen = |line: &&Line| matches!(line, Line::Choice(ix) if choices[*ix].is_chosen);
        let chosen = lines_of(choices).iter().position(|line| is_chosen(&line)).filter(|line| self.follows_chosen && can.contains(line));
        let near = || can.iter().find(|line| **line >= self.lines.selected).or(can.last()).copied();
        if let Some(line) = chosen.or_else(near).filter(|line| *line != self.lines.selected) {
            self.lines.select(line);
        }
    }

    /// The rows it takes to show all of `choices`.
    pub fn height<A>(&self, choices: &[Choice<A>]) -> u16 {
        lines_of(choices).len() as u16 + SEARCH_ROWS
    }

    pub fn draw<A: Clone, T: Clone + From<A>>(&mut self, painter: &mut Painter<T>, area: Rect, choices: &[Choice<A>], has_keyboard: bool) {
        self.field.draw(painter, Rect { height: 1, ..area }, has_keyboard);
        let body = Rect { y: area.y + SEARCH_ROWS, height: area.height.saturating_sub(SEARCH_ROWS), ..area };
        self.settle(choices);
        let lines = lines_of(choices);
        let shown = self.lines.visible(lines.len(), body.height);
        painter.scrollbar(body, shown.start, lines.len());
        for (ix, y) in shown.zip(body.y..) {
            let row = Rect { y, height: 1, width: body.width.saturating_sub(1), ..body };
            match lines[ix] {
                Line::Heading(section) => drop(painter.text(row.x + 1, y, row.width, section, theme::MUTED)),
                Line::Choice(choice) => choices[choice].draw(painter, row, ix == self.lines.selected),
            }
        }
    }
}

/// The lines of `choices`, each section after its heading.
fn lines_of<A>(choices: &[Choice<A>]) -> Vec<Line<'_>> {
    let mut lines = Vec::new();
    let mut section = "";
    for (ix, choice) in choices.iter().enumerate() {
        if choice.section != section && !choice.section.is_empty() {
            lines.push(Line::Heading(&choice.section));
        }
        section = &choice.section;
        lines.push(Line::Choice(ix));
    }
    lines
}

/// Which of the lines of `choices` can be chosen.
fn lines_to_choose<A>(choices: &[Choice<A>]) -> Vec<usize> {
    let can = |line: &Line| matches!(line, Line::Choice(ix) if choices[*ix].action.is_some());
    lines_of(choices).iter().enumerate().filter(|(_, line)| can(line)).map(|(ix, _)| ix).collect()
}

impl<A: Clone> Choice<A> {
    fn draw<T: Clone + From<A>>(&self, painter: &mut Painter<T>, row: Rect, selected: bool) {
        let mut color = theme::MUTED;
        if let Some(action) = &self.action {
            color = theme::FOREGROUND;
            match &self.menu {
                Some(menu) => painter.hits.add_with_menu(row, action.clone(), menu(Position { x: row.x + 3, y: row.y + 1 })),
                None => painter.hits.add(row, action.clone()),
            }
            if selected {
                painter.select_row(row);
            } else if painter.is_hovered(row) {
                painter.fill(row, theme::ACTIVE);
            }
        }
        let mark = row.x + 1 + painter.text(row.x + 1, row.y, row.width.saturating_sub(4), &self.branch, theme::FAINT);
        painter.text(mark, row.y, 1, self.mark.0, self.mark.1);
        let mut right = row.right().saturating_sub(1);
        if let Some(delete) = &self.delete {
            right = painter.button_before(row.right(), row.y, " × ", theme::MUTED, delete.clone());
        }
        let x = mark + 2;
        let room = right.saturating_sub(x);
        let detail = text::fit(&self.detail, usize::from(room / 2));
        let taken = match text::width(&detail) as u16 {
            0 => 0,
            detail => detail + 2,
        };
        painter.text(x, row.y, room.saturating_sub(taken), &self.label, color);
        painter.text_before(right, row.y, &detail, theme::MUTED);
    }
}

#[cfg(test)]
mod tests {
    use ratatui::crossterm::event::KeyModifiers;

    use super::*;

    fn press(list: &mut ChoiceList, code: KeyCode, choices: &[Choice<u8>]) -> Option<u8> {
        list.key(KeyEvent::new(code, KeyModifiers::NONE), choices)
    }

    fn labels(choices: &[Choice<u8>]) -> Vec<&str> {
        choices.iter().map(|choice| choice.label.as_str()).collect()
    }

    #[test]
    fn the_selection_starts_on_what_is_chosen_and_skips_what_cannot_be() {
        let choices = [Choice::says("Note"), Choice::new("main", 1).under("Branches"), Choice::new("taken", 2).under("Branches").only_if(false), Choice::new("next", 3).under("Branches").chosen(true)];
        let mut list = ChoiceList::new("Search");
        assert_eq!(press(&mut list, KeyCode::Enter, &choices), Some(3));
        press(&mut list, KeyCode::Up, &choices);
        assert_eq!(press(&mut list, KeyCode::Enter, &choices), Some(1));
        press(&mut list, KeyCode::Up, &choices);
        assert_eq!(press(&mut list, KeyCode::Enter, &choices), Some(1));
    }

    #[test]
    fn what_is_typed_selects_the_first_found_even_when_another_is_chosen() {
        let all = || vec![Choice::new("main", 1), Choice::new("maintenance", 2).chosen(true), Choice::new("other", 3)];
        let mut list = ChoiceList::new("Search");
        list.paste("mai");
        let found = list.matching(all());
        assert_eq!((labels(&found), press(&mut list, KeyCode::Enter, &found)), (vec!["main", "maintenance"], Some(1)));
        list.paste("zz");
        assert_eq!(labels(&list.matching(all())), ["Nothing matches"]);
    }

    #[test]
    fn a_long_section_shows_more_when_asked() {
        let all = || (0..10).map(|ix| Choice::new(format!("thread {ix}"), ix).under("Closed")).collect::<Vec<_>>();
        let mut list = ChoiceList::new("Search");
        let first = list.first_found(all(), 99);
        assert_eq!((first.len(), first.last().unwrap().label.as_str()), (7, "Load more"));
        press(&mut list, KeyCode::PageDown, &first);
        assert_eq!(press(&mut list, KeyCode::Enter, &first), Some(99));
        list.load_more();
        let more = list.first_found(all(), 99);
        assert_eq!((more.len(), press(&mut list, KeyCode::Enter, &more)), (10, Some(6)));
    }
}
