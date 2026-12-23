//! The switch between the active threads of every project and Lead, in the title bar: a dot
//! for each, how many more there are, and a button that starts a thread.

use agent_chat_model::active::{DotState, shown_dots};
use agent_chat_tui::{NO_THREADS, dot_of};
use code_code_tui_kit::theme;
use ratatui::layout::Rect;
use ratatui::style::Style;

use crate::app::Action;
use crate::ui::{Painter, text};

const NEW_THREAD: &str = " + ";

/// What the switch shows.
pub struct ThreadSwitch {
    /// How many agents work now, on all the machines reached.
    pub working: usize,
    /// The dots of the active threads, the one used last first.
    pub dots: Vec<DotState>,
}

/// The switch as it fits: which dots show, and what is written before and after them.
struct Fitted {
    working: String,
    dots: Vec<usize>,
    more: String,
}

impl Fitted {
    /// The columns it takes with the button that starts a thread.
    fn width(&self) -> u16 {
        (text::width(&self.working) + 1 + self.dots.len() * 2 + text::width(&self.more) + 1 + text::width(NEW_THREAD)) as u16
    }
}

impl ThreadSwitch {
    /// It in `room` columns: without the count of agents, then with fewer dots, when they
    /// do not fit; `None` when not even one does.
    fn fitted(&self, room: u16) -> Option<Fitted> {
        let working = match self.working {
            0 => String::new(),
            working => format!("{working} working "),
        };
        let shown = shown_dots(&self.dots);
        let all = std::iter::once((working, shown.len()));
        let fewer = (1..=shown.len().max(1)).rev().map(|dots| (String::new(), dots));
        let fitted = |(working, dots): (String, usize)| {
            let dots: Vec<usize> = shown.iter().copied().take(dots).collect();
            let more = match (self.dots.len(), self.dots.len() - dots.len()) {
                (0, _) => format!("{NO_THREADS} "),
                (_, 0) => String::new(),
                (_, more) => format!("+{more} "),
            };
            Fitted { working, dots, more }
        };
        all.chain(fewer).map(fitted).find(|fitted| fitted.width() <= room)
    }

    /// Draw it in row `y` before column `right`, in `room` columns at most; the column it
    /// starts at.
    pub fn draw(&self, painter: &mut Painter, right: u16, y: u16, room: u16) -> u16 {
        let Some(fitted) = self.fitted(room) else {
            return right;
        };
        let start = right - fitted.width();
        let mut x = start + painter.text(start, y, room, &fitted.working, theme::ACCENT);
        let new_thread = right - text::width(NEW_THREAD) as u16;
        let button = |painter: &mut Painter, area: Rect, action: Action| {
            let color = match painter.is_hovered(area) {
                true => theme::BORDER,
                false => theme::ACTIVE,
            };
            painter.fill(area, color);
            painter.hits.add(area, action);
            Style::new().bg(color)
        };
        let pill = Rect { x, y, width: new_thread - 1 - x, height: 1 };
        let style = button(painter, pill, Action::SwitchThread);
        x += 1;
        for ix in fitted.dots {
            let (mark, color) = dot_of(self.dots[ix]);
            x += painter.text(x, y, 2, &format!("{mark} "), style.fg(color));
        }
        painter.text(x, y, pill.right() - x, &fitted.more, style.fg(theme::FOREGROUND));
        let style = button(painter, Rect { x: new_thread, y, width: right - new_thread, height: 1 }, Action::NewThreadInShown);
        painter.text(new_thread, y, right - new_thread, NEW_THREAD, style.fg(theme::FOREGROUND));
        start
    }
}

#[cfg(test)]
mod tests {
    use agent_chat_model::active::{ActiveDot, ActiveThread};
    use loft_protocol::{Thread, ThreadStatus};

    use super::*;

    /// The dot of a thread in `status`.
    fn dot(status: ThreadStatus) -> DotState {
        let thread: Thread = serde_json::from_value(serde_json::json!({
            "id": "t", "project_id": "p", "title": "t", "harness": "claude", "cwd": "/src",
            "model": null, "permission_mode": null, "native_session_id": null,
            "status": status, "created_at_ms": 0, "updated_at_ms": 0,
        }))
        .unwrap();
        let active = ActiveThread { id: thread.id.clone(), unread: false, touched_at_ms: 0 };
        ActiveDot::of(&active, &thread, None).state
    }

    #[test]
    fn the_dots_that_do_not_fit_are_counted() {
        let mut dots = vec![dot(ThreadStatus::Idle); 10];
        dots[9] = dot(ThreadStatus::Running);
        let switch = ThreadSwitch { working: 1, dots };
        let at = |room: u16| switch.fitted(room).map(|fitted| (fitted.working, fitted.dots, fitted.more));
        let all = vec![0, 1, 2, 3, 4, 9];
        assert_eq!(at(60), Some(("1 working ".into(), all.clone(), "+4 ".into())));
        assert_eq!(at(20), Some((String::new(), all, "+4 ".into())));
        assert_eq!(at(14), Some((String::new(), vec![0, 1, 2], "+7 ".into())));
        assert_eq!(at(9), None);
    }

    #[test]
    fn without_threads_only_the_buttons_show() {
        let switch = ThreadSwitch { working: 0, dots: Vec::new() };
        assert!(switch.fitted(10).unwrap().dots.is_empty());
    }
}
