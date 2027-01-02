//! The threads of every project and Lead, to go to one: the active ones, each
//! over those its agent started, then those closed.

use agent_chat_tui::{branches, dot_of};
use code_code_tui_kit::theme;
use ratatui::crossterm::event::{KeyCode, KeyEvent};
use ratatui::layout::Rect;

use crate::app::Action;
use crate::chats::{Chats, ThreadRow};
use crate::overlays::MenuOf;
use crate::ui::Painter;

const MAX_WIDTH: u16 = 90;
/// The most rows it takes, its frame and its search included.
const MAX_HEIGHT: u16 = 26;

const ACTIVE: &str = "Active threads";
const CLOSED: &str = "Closed threads";

type Choice = code_code_tui_kit::Choice<Action>;

pub struct ThreadList {
    list: code_code_tui_kit::ChoiceList,
}

impl ThreadList {
    pub fn new() -> Self {
        Self { list: code_code_tui_kit::ChoiceList::new("Search threads") }
    }

    /// The rows, as the threads of `chats` stand now.
    fn choices(&self, chats: &Chats) -> Vec<Choice> {
        let active = chats.active_threads();
        let closed = chats.closed_threads(&active);
        self.rows(active, closed)
    }

    fn rows(&self, active: Vec<ThreadRow>, closed: Vec<ThreadRow>) -> Vec<Choice> {
        let has_idle = active.iter().any(|row| row.dot.state.can_close_as_idle());
        let active = branches::listed(active, self.list.is_searching(), |row| (&row.dot.id, row.dot.started_by.as_ref()));
        let mut rows = self.list.found(active.into_iter().map(|(branch, row)| active_row(row).branched(branch)).collect());
        if has_idle && !self.list.is_searching() {
            rows.push(Choice::new("Close idle", Action::CloseIdleThreads).under(ACTIVE).marked(("×", theme::MUTED)));
        }
        let closed = closed.into_iter().map(|row| thread_row(&row).detail(row.owner).under(CLOSED));
        rows.extend(self.list.first_found(closed.collect(), Action::LoadMoreThreads));
        if rows.is_empty() {
            rows.push(Choice::says("No threads found"));
        }
        rows
    }

    pub fn load_more(&mut self) {
        self.list.load_more();
    }

    pub fn paste(&mut self, text: &str) {
        self.list.paste(text);
    }

    pub fn scroll(&mut self, rows: isize) {
        self.list.scroll(rows);
    }

    pub fn key(&mut self, key: KeyEvent, chats: &Chats) -> Option<Action> {
        match key.code {
            KeyCode::Esc => Some(Action::Dismiss),
            _ => self.list.key(key, &self.choices(chats)),
        }
    }

    pub fn draw(&mut self, painter: &mut Painter, window: Rect, chats: &Chats) {
        let choices = self.choices(chats);
        let width = MAX_WIDTH.min(window.width);
        let height = (self.list.height(&choices) + 2).min(MAX_HEIGHT);
        let area = Rect { x: window.x + (window.width - width) / 2, y: window.y + 1, width, height }.intersection(window);
        painter.hits.add(window, Action::Dismiss);
        painter.hits.add(area, Action::Nothing);
        painter.fill(area, theme::POPOVER);
        painter.frame(area, theme::BORDER);
        let inside = Rect { x: area.x + 1, y: area.y + 1, width: area.width.saturating_sub(2), height: area.height.saturating_sub(2) };
        self.list.draw(painter, inside, &choices, true);
    }
}

/// The row of a thread, with its menu.
fn thread_row(row: &ThreadRow) -> Choice {
    let menu = MenuOf::Thread(row.of.clone(), row.dot.id.clone());
    Choice::new(&row.dot.title, Action::ShowThread(row.of.clone(), row.dot.id.clone())).with_menu(move |at| Action::ShowMenu(menu.clone(), at))
}

fn active_row(row: ThreadRow) -> Choice {
    let detail = match row.dot.says() {
        // What it waits for can be long: only that is cut then.
        Some(says) if row.dot.state.waits => format!("{} · {says}", row.owner),
        Some(word) => format!("{word} · {}", row.owner),
        None => row.owner.clone(),
    };
    let close = Action::CloseThread(row.of.clone(), row.dot.id.clone());
    thread_row(&row).detail(detail).under(ACTIVE).marked(dot_of(row.dot.state)).deletes(close)
}

#[cfg(test)]
mod tests {
    use agent_chat_model::active::{ActiveDot, ActiveThread, LeadOf};
    use loft_protocol::Thread;
    use ratatui::buffer::Buffer;
    use ratatui::crossterm::event::KeyModifiers;
    use ratatui::layout::Position;

    use super::*;
    use crate::chats::ChatOf;
    use crate::ui::{Hits, Target};

    fn row(title: &str) -> ThreadRow {
        let thread: Thread = serde_json::from_value(serde_json::json!({
            "id": title, "project_id": "p", "title": title, "harness": "claude", "cwd": "/src",
            "model": null, "permission_mode": null, "native_session_id": null,
            "status": "idle", "created_at_ms": 0, "updated_at_ms": 0,
        }))
        .unwrap();
        let active = ActiveThread { id: thread.id.clone(), unread: false, touched_at_ms: 0 };
        ThreadRow { of: ChatOf::Lead(None), owner: "Lead".into(), dot: ActiveDot::of(&active, &thread, None) }
    }

    /// The lines of the list with one active thread and `closed` closed ones.
    fn drawn(threads: &mut ThreadList, closed: usize) -> Vec<String> {
        let area = Rect::new(0, 0, 40, 30);
        let mut buffer = Buffer::empty(area);
        let mut hits = Hits::default();
        let mut painter = Painter { buffer: &mut buffer, hits: &mut hits, pointer: Position::new(99, 99), caret: None };
        let choices = threads.rows(vec![row("Active one")], (0..closed).map(|ix| row(&format!("Closed {ix}"))).collect());
        threads.list.draw(&mut painter, area, &choices, true);
        let line = |y: u16| (0..area.width).map(|x| buffer[(x, y)].symbol()).collect::<String>().trim().to_string();
        (0..area.height).map(line).filter(|line| !line.is_empty()).collect()
    }

    #[test]
    fn the_closed_threads_come_a_few_at_a_time_after_the_active_ones() {
        let mut threads = ThreadList::new();
        let lines = drawn(&mut threads, 8);
        let at = |lines: &[String], says: &str| lines.iter().position(|line| line.contains(says));
        assert!(at(&lines, ACTIVE) < at(&lines, "Active one") && at(&lines, "Close idle") < at(&lines, CLOSED), "{lines:#?}");
        assert!(at(&lines, "Closed 5").is_some() && at(&lines, "Closed 6").is_none() && at(&lines, "Load more").is_some(), "{lines:#?}");
        threads.load_more();
        let lines = drawn(&mut threads, 8);
        assert!(at(&lines, "Closed 7").is_some() && at(&lines, "Load more").is_none(), "{lines:#?}");
    }

    #[test]
    fn a_thread_that_waits_has_a_turning_ring_and_says_for_what() {
        let waits = |lead: Option<LeadOf>, waiting_on: &[&str]| {
            let thread: Thread = serde_json::from_value(serde_json::json!({
                "id": "t", "project_id": "p", "title": "t", "harness": "claude", "cwd": "/src",
                "status": "idle", "created_at_ms": 0, "updated_at_ms": 0, "waiting_on": waiting_on,
            }))
            .unwrap();
            let active = ActiveThread { id: thread.id.clone(), unread: false, touched_at_ms: 0 };
            let mut row = ThreadRow { dot: ActiveDot::of(&active, &thread, None), ..row("t") };
            row.dot.state.lead = lead;
            row
        };
        assert_eq!(dot_of(waits(None, &[]).dot.state), ("○", theme::MUTED));
        for (lead, expected) in [(None, theme::MUTED), (Some(LeadOf::Machine), theme::GOLD), (Some(LeadOf::TestMachine), theme::TEST_MACHINE)] {
            let (mark, color) = dot_of(waits(lead, &["cargo test"]).dot.state);
            assert!("◜◝◞◟".contains(mark) && color == expected, "{mark}");
        }
        let mut threads = ThreadList::new();
        let mut buffer = Buffer::empty(Rect::new(0, 0, 60, 10));
        let mut hits = Hits::default();
        let mut painter = Painter { buffer: &mut buffer, hits: &mut hits, pointer: Position::new(99, 99), caret: None };
        let choices = threads.rows(vec![waits(None, &["cargo test"])], Vec::new());
        threads.list.draw(&mut painter, Rect::new(0, 0, 60, 10), &choices, true);
        let shown: String = buffer.content().iter().map(|cell| cell.symbol()).collect();
        assert!(shown.contains("Lead · Waiting on cargo"), "{shown}");
    }

    #[test]
    fn the_right_button_opens_the_menu_of_an_active_and_of_a_closed_thread() {
        let area = Rect::new(0, 0, 40, 30);
        let mut buffer = Buffer::empty(area);
        let mut hits = Hits::default();
        let mut painter = Painter { buffer: &mut buffer, hits: &mut hits, pointer: Position::new(99, 99), caret: None };
        let mut threads = ThreadList::new();
        let choices = threads.rows(vec![row("Active one")], vec![row("Closed one")]);
        threads.list.draw(&mut painter, area, &choices, true);
        for title in ["Active one", "Closed one"] {
            let places = hits.places(|target| matches!(target, Target::Does(Action::ShowThread(_, id)) if id.0 == title));
            let menu = hits.menu(places[0]);
            assert!(matches!(menu, Some(Target::Does(Action::ShowMenu(MenuOf::Thread(_, id), _))) if id.0 == title), "{title}");
        }
    }

    #[test]
    fn the_search_finds_closed_threads_that_do_not_show_yet() {
        let mut threads = ThreadList::new();
        threads.paste("closed 7");
        let lines = drawn(&mut threads, 8);
        assert!(lines.iter().any(|line| line.contains("Closed 7")) && !lines.iter().any(|line| line.contains("Active one") || line.contains("Close idle")), "{lines:#?}");
        let choices = threads.rows(Vec::new(), vec![row("Closed 7")]);
        let chosen = threads.list.key(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE), &choices);
        assert!(matches!(chosen, Some(Action::ShowThread(_, id)) if id.0 == "Closed 7"));
    }
}
