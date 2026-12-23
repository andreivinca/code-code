//! What shows in place of the editors while the workspace of the thread shown cannot.

use code_code_tui_kit::theme;
use ratatui::layout::Rect;
use ratatui::style::{Modifier, Style};

use crate::app::Action;
use crate::ui::{Painter, text};

#[derive(Clone)]
pub struct Notice {
    pub title: String,
    pub detail: String,
    /// What its buttons say, and do.
    pub actions: Vec<(&'static str, Action)>,
}

impl Notice {
    /// What Enter does while the notice has the keyboard: its first button.
    pub fn first_action(&self) -> Option<Action> {
        self.actions.first().map(|(_, action)| action.clone())
    }

    pub fn draw(&self, painter: &mut Painter, area: Rect, has_keyboard: bool) {
        painter.fill(area, theme::BACKGROUND);
        let columns = area.width.saturating_sub(4).min(80);
        let left = area.x + (area.width - columns) / 2;
        let bold = Style::new().fg(theme::BRIGHT).add_modifier(Modifier::BOLD);
        let title = text::wrap(&self.title, usize::from(columns)).into_iter().map(|line| (line, bold));
        let detail = text::wrap(&self.detail, usize::from(columns)).into_iter().map(|line| (line, Style::new().fg(theme::MUTED)));
        let mut y = area.y + area.height / 3;
        for (line, style) in title.chain(detail) {
            if y + 2 >= area.bottom() {
                break;
            }
            painter.text(left, y, columns, &line, style);
            y += 1;
        }
        let mut x = left;
        for (ix, (label, action)) in self.actions.iter().enumerate() {
            let style = match ix == 0 && has_keyboard {
                true => Style::new().fg(theme::BRIGHT).bg(theme::STATUS),
                false => Style::new().fg(theme::FOREGROUND).bg(theme::ACTIVE),
            };
            x += painter.button(x, y + 1, &format!(" {label} "), style, action.clone()) + 1;
        }
    }
}

#[cfg(test)]
mod tests {
    use ratatui::buffer::Buffer;
    use ratatui::layout::Position;

    use super::*;
    use crate::ui::Hits;

    #[test]
    fn a_notice_says_why_and_offers_its_buttons() {
        let area = Rect::new(0, 0, 60, 12);
        let (mut buffer, mut hits) = (Buffer::empty(area), Hits::default());
        let actions = vec![("Retry", Action::Nothing), ("Open Original", Action::Quit)];
        let notice = Notice { title: "It cannot be opened".into(), detail: "The branch is gone".into(), actions };
        let mut painter = Painter { buffer: &mut buffer, hits: &mut hits, pointer: Position::default(), caret: None };
        notice.draw(&mut painter, area, true);
        let rows: Vec<String> = (0..area.height).map(|y| (0..area.width).map(|x| buffer[(x, y)].symbol()).collect()).collect();
        let row = |says: &str| rows.iter().position(|row| row.contains(says)).unwrap();
        assert_eq!((row("The branch is gone"), row(" Open Original ")), (row("It cannot be opened") + 1, row("It cannot be opened") + 3));
        assert!(hits.target(Position { x: 3, y: row("Retry") as u16 }).is_some());
        assert!(matches!(notice.first_action(), Some(Action::Nothing)));
    }

    #[test]
    fn a_notice_fits_an_area_too_small_for_it() {
        let area = Rect::new(0, 0, 3, 2);
        let (mut buffer, mut hits) = (Buffer::empty(area), Hits::default());
        let notice = Notice { title: "It cannot be opened".into(), detail: String::new(), actions: vec![("Retry", Action::Nothing)] };
        notice.draw(&mut Painter { buffer: &mut buffer, hits: &mut hits, pointer: Position::default(), caret: None }, area, true);
    }
}
