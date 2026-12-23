//! A label on everything a click does something with, so that typing the label clicks it:
//! what no key of its own does is reached without the mouse.

use code_code_tui_kit::theme;
use ratatui::crossterm::event::{KeyCode, KeyEvent};
use ratatui::layout::Position;
use ratatui::style::{Modifier, Style};

use crate::app::Action;
use crate::ui::Painter;

/// The letters of the labels, those under the fingers first.
const LETTERS: &[u8; 26] = b"asdfghjklqwertyuiopzxcvbnm";

pub struct Labels {
    /// Each label, and where typing it clicks.
    places: Vec<(String, Position)>,
    typed: String,
}

impl Labels {
    /// Label `places`, as many as there are labels for.
    pub fn new(places: Vec<Position>) -> Self {
        let labels = labels(places.len());
        Self { places: labels.into_iter().zip(places).collect(), typed: String::new() }
    }

    pub fn key(&mut self, key: KeyEvent) -> Option<Action> {
        match key.code {
            KeyCode::Char(c) if key.modifiers.is_empty() => self.typed.push(c),
            KeyCode::Backspace if !self.typed.is_empty() => drop(self.typed.pop()),
            _ => return Some(Action::Dismiss),
        }
        if let Some((_, position)) = self.places.iter().find(|(label, _)| *label == self.typed) {
            return Some(Action::ClickAt(*position));
        }
        let goes_on = self.places.iter().any(|(label, _)| label.starts_with(&self.typed));
        (!goes_on).then_some(Action::Dismiss)
    }

    /// Draw the labels that go on from what is typed, over what they click.
    pub fn draw(&self, painter: &mut Painter) {
        let style = Style::new().fg(theme::BACKGROUND).bg(theme::GOLD).add_modifier(Modifier::BOLD);
        for (label, position) in &self.places {
            if let Some(rest) = label.strip_prefix(&self.typed) {
                painter.text(position.x, position.y, rest.len() as u16, rest, style);
            }
        }
    }
}

/// The labels for `count` places: a letter each while there are enough, else two.
fn labels(count: usize) -> Vec<String> {
    let letters = || LETTERS.iter().map(|letter| char::from(*letter));
    match count <= LETTERS.len() {
        true => letters().map(String::from).collect(),
        false => letters().flat_map(|first| letters().map(move |second| String::from_iter([first, second]))).collect(),
    }
}

#[cfg(test)]
mod tests {
    use ratatui::crossterm::event::KeyModifiers;

    use super::*;

    fn typed(labels: &mut Labels, text: &str) -> Option<Action> {
        text.chars().filter_map(|c| labels.key(KeyEvent::new(KeyCode::Char(c), KeyModifiers::NONE))).next()
    }

    fn places(count: u16) -> Vec<Position> {
        (0..count).map(|x| Position::new(x, 0)).collect()
    }

    #[test]
    fn typing_a_label_clicks_its_place() {
        assert!(matches!(typed(&mut Labels::new(places(3)), "s"), Some(Action::ClickAt(Position { x: 1, .. }))));
        let mut many = Labels::new(places(30));
        assert!(typed(&mut many, "s").is_none());
        assert!(matches!(typed(&mut many, "d"), Some(Action::ClickAt(Position { x: 28, .. }))));
    }

    #[test]
    fn what_starts_no_label_dismisses_them() {
        assert!(matches!(typed(&mut Labels::new(places(3)), "f"), Some(Action::Dismiss)));
    }
}
