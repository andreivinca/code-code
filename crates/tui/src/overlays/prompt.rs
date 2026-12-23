//! A question over the window: a choice of buttons, or something to type.

use code_code_core::events::Question;
use code_code_tui_kit::theme;
use ratatui::crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use ratatui::layout::Rect;
use ratatui::style::{Modifier, Style};

use crate::app::{Action, App};
use crate::ui::{Painter, TextField, text};

const MAX_WIDTH: u16 = 70;

/// What is done with the answer.
type Then = Box<dyn FnOnce(&mut App, Answer)>;

/// What the user answered: the button, and what they typed.
struct Answer {
    /// `None` when they turned the question down.
    button: Option<usize>,
    text: String,
}

pub struct Prompt {
    title: String,
    detail: String,
    field: Option<TextField>,
    buttons: Vec<&'static str>,
    selected: usize,
    then: Then,
}

impl Prompt {
    /// Ask to choose one of `buttons`; `then` runs with the index of the one chosen, not
    /// when the question is turned down.
    pub fn confirm(title: impl Into<String>, detail: &str, buttons: &[&'static str], then: impl FnOnce(&mut App, usize) + 'static) -> Self {
        let then = Box::new(move |app: &mut App, answer: Answer| {
            if let Some(button) = answer.button {
                then(app, button);
            }
        });
        Self { title: title.into(), detail: detail.into(), field: None, buttons: buttons.to_vec(), selected: 0, then }
    }

    /// Ask for a line of text, starting from `text`; `then` runs with it unless it is empty.
    pub fn text(title: impl Into<String>, text: &str, then: impl FnOnce(&mut App, String) + 'static) -> Self {
        let mut field = TextField::default();
        field.set(text);
        let then = Box::new(move |app: &mut App, answer: Answer| {
            let text = answer.text.trim();
            if answer.button == Some(0) && !text.is_empty() {
                then(app, text.to_string());
            }
        });
        Self { title: title.into(), detail: String::new(), field: Some(field), buttons: vec!["OK", "Cancel"], selected: 0, then }
    }

    /// Ask what a plugin asks.
    pub fn question(question: Question) -> Self {
        let field = TextField::default().hiding(question.secret);
        let (title, detail) = (question.title.clone(), question.prompt.trim().to_string());
        let then = Box::new(move |_: &mut App, answer: Answer| question.answer((answer.button == Some(0)).then_some(answer.text)));
        Self { title, detail, field: Some(field), buttons: vec!["OK", "Cancel"], selected: 0, then }
    }

    pub fn answer(self, app: &mut App, button: Option<usize>) {
        let text = self.field.map(|field| field.text().to_string()).unwrap_or_default();
        (self.then)(app, Answer { button, text });
    }

    pub fn paste(&mut self, text: &str) {
        if let Some(field) = &mut self.field {
            field.insert(text);
        }
    }

    /// The answer `key` gives, if it gives one: a button, or `None` to turn it down.
    pub fn key(&mut self, key: KeyEvent) -> Option<Option<usize>> {
        let count = self.buttons.len();
        match key.code {
            KeyCode::Esc => return Some(None),
            KeyCode::Char('c') if key.modifiers == KeyModifiers::CONTROL => return Some(None),
            KeyCode::Enter => return Some(Some(self.selected)),
            KeyCode::Tab => self.selected = (self.selected + 1) % count,
            KeyCode::BackTab => self.selected = (self.selected + count - 1) % count,
            _ => match &mut self.field {
                Some(field) => {
                    field.key(key);
                }
                None => match key.code {
                    KeyCode::Right => self.selected = (self.selected + 1) % count,
                    KeyCode::Left => self.selected = (self.selected + count - 1) % count,
                    KeyCode::Char(c) => return self.button_starting_with(c).map(Some),
                    _ => {}
                },
            },
        }
        None
    }

    fn button_starting_with(&self, c: char) -> Option<usize> {
        self.buttons.iter().position(|button| button.chars().next().is_some_and(|first| first.eq_ignore_ascii_case(&c)))
    }

    pub fn draw(&self, painter: &mut Painter, window: Rect) {
        let width = MAX_WIDTH.min(window.width);
        let inside = usize::from(width.saturating_sub(4));
        let title = text::wrap(&self.title, inside);
        let detail = text::wrap(&self.detail, inside);
        let field = u16::from(self.field.is_some()) * 2;
        let height = (title.len() + detail.len()) as u16 + field + 5;
        let area = Rect { x: window.x + (window.width - width) / 2, y: window.y + window.height.saturating_sub(height) / 3, width, height }.intersection(window);
        painter.hits.add(window, Action::Nothing);
        painter.fill(area, theme::POPOVER);
        painter.frame(area, theme::ACCENT);
        let (x, columns) = (area.x + 2, area.width.saturating_sub(4));
        let mut y = area.y + 1;
        let bold = Style::new().fg(theme::BRIGHT).add_modifier(Modifier::BOLD);
        let lines = title.iter().map(|line| (line, bold)).chain(detail.iter().map(|line| (line, Style::new().fg(theme::MUTED))));
        for (line, style) in lines {
            painter.text(x, y, columns, line, style);
            y += 1;
        }
        if let Some(field) = &self.field {
            field.draw(painter, Rect { x, y: y + 1, width: columns, height: 1 }, true);
            y += 2;
        }
        let mut right = area.right().saturating_sub(2);
        for (ix, button) in self.buttons.iter().enumerate().rev() {
            let style = match ix == self.selected {
                true => Style::new().bg(theme::ACCENT).fg(theme::BACKGROUND),
                false => Style::new().bg(theme::ACTIVE).fg(theme::FOREGROUND),
            };
            right = painter.button_before(right, y + 1, &format!(" {button} "), style, Action::Answer(ix)).saturating_sub(1);
        }
    }
}
