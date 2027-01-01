//! The conversation of the thread shown: what of it is unfolded, which rows of it show, and
//! what is selected in it.

mod blocks;
mod rows;

pub use blocks::is_subagent;
pub use rows::{agent_title, changes_of, command_of, first_line, time_of_agent};

use std::collections::HashMap;
use std::rc::Rc;

use agent_chat_model::active::now_ms;
use agent_chat_model::outbox::Unsent;
use code_code_tui_kit::{text, theme};
use loft_client::model::ThreadModel;
use loft_protocol::{Item, ItemId, Thread, ThreadId};
use ratatui::layout::{Position, Rect};
use ratatui::style::Style;

use crate::Painter;
use crate::action::Action;
use blocks::{Block, What, blocks};
use rows::{Look, Row, said_in};

/// The columns left free before every row.
const MARGIN: usize = 1;

/// A block as it was last made into rows.
struct Placed {
    key: String,
    /// Its first row among all of them.
    start: usize,
    rows: Rc<Vec<Row>>,
}

/// The rows of an item, which are made again only when what they show changes.
struct Cached {
    item: Item,
    rows: Rc<Vec<Row>>,
}

/// What the rows were made of: made of the same, they are the same.
#[derive(Clone, Copy, PartialEq)]
struct MadeOf {
    revision: u64,
    columns: u16,
    /// Counts what the user folded and unfolded.
    folds: u64,
    /// The second it was, while something shows how long it takes.
    second: i64,
}

/// A character on the rows: its row, and the column it is drawn at.
type Spot = (usize, usize);

#[derive(Default)]
pub struct Transcript {
    thread: Option<ThreadId>,
    /// What the user folded or unfolded, by key.
    folds: HashMap<String, bool>,
    fold_count: u64,
    cache: HashMap<String, Cached>,
    placed: Vec<Placed>,
    made_of: Option<MadeOf>,
    /// Where each message of the user's starts, and what it says.
    said: Vec<(usize, String)>,
    /// The first row that shows; `None` follows the end.
    top: Option<usize>,
    /// The subagent to show once the conversation has it here.
    wanted: Option<ItemId>,
    /// Where the conversation was drawn last.
    area: Rect,
    /// How many rows there were when the end last showed.
    seen: usize,
    /// Where a selection started and where it ends.
    selection: Option<(Spot, Spot)>,
}

impl Transcript {
    /// How many rows there are.
    fn len(&self) -> usize {
        self.placed.last().map_or(0, |last| last.start + last.rows.len())
    }

    /// The first row that shows when the end does.
    fn end(&self) -> usize {
        self.len().saturating_sub(self.area.height.into())
    }

    fn first(&self) -> usize {
        self.top.unwrap_or(usize::MAX).min(self.end())
    }

    fn row(&self, row: usize) -> Option<&Row> {
        let block = self.placed.partition_point(|block| block.start <= row).checked_sub(1)?;
        self.placed[block].rows.get(row - self.placed[block].start)
    }

    /// Show the rows `by` further down (up when negative); at the end, follow it.
    pub fn scroll(&mut self, by: isize) {
        self.wanted = None;
        let top = self.first().saturating_add_signed(by);
        self.top = (top < self.end()).then_some(top);
    }

    pub fn scroll_page(&mut self, pages: isize) {
        self.scroll(pages * (self.area.height as isize - 2).max(1));
    }

    pub fn scroll_to(&mut self, row: usize) {
        self.top = (row < self.end()).then_some(row);
    }

    pub fn follow_end(&mut self) {
        self.wanted = None;
        self.top = None;
    }

    /// Unfold `agent` and the work it is in, and show it once the conversation has it here.
    pub fn show_agent(&mut self, agent: &Item) {
        let turn = agent.turn_id.as_ref().map(|turn| blocks::work_key(&turn.0));
        self.folds.extend(turn.into_iter().chain([agent.id.0.clone()]).map(|key| (key, true)));
        self.fold_count += 1;
        self.wanted = Some(agent.id.clone());
    }

    /// Scroll to the subagent wanted; it, once the conversation has it.
    pub fn reach_wanted(&mut self) -> Option<ItemId> {
        let wanted = self.wanted.as_ref()?;
        let start = self.placed.iter().find(|block| block.key == wanted.0)?.start;
        // The row before it is where the message it answers is kept in view.
        self.scroll_to(start.saturating_sub(1));
        self.wanted.take()
    }

    /// Whether the turns before the first one here are wanted.
    pub fn wants_older(&self) -> bool {
        self.first() == 0 || self.wanted.is_some()
    }

    /// Fold or unfold the part `key`, unfolded by `default`; whether it is unfolded now.
    pub fn toggle(&mut self, key: &str, default: bool) -> bool {
        let open = !self.folds.get(key).copied().unwrap_or(default);
        self.folds.insert(key.to_string(), open);
        self.fold_count += 1;
        // What was clicked stays where it is, rather than the end.
        self.top = Some(self.first());
        open
    }

    // Selecting text.

    /// What is drawn at `position`, moved into the conversation.
    fn spot_at(&self, position: Position) -> Spot {
        let area = self.area;
        let y = position.y.clamp(area.y, area.bottom().saturating_sub(1).max(area.y));
        (self.first() + usize::from(y - area.y), usize::from(position.x.saturating_sub(area.x)))
    }

    pub fn holds(&self, position: Position) -> bool {
        self.area.contains(position)
    }

    /// Start a selection at `position`: of its word when `word`.
    pub fn press(&mut self, position: Position, word: bool) {
        let (row, column) = self.spot_at(position);
        self.selection = Some(((row, column), (row, column)));
        if word && let Some(line) = self.row(row).map(Row::text) {
            let word = text::word_at(&line, text::char_at(&line, column));
            let last = word.end.saturating_sub(1).max(word.start);
            self.selection = Some(((row, text::column_of(&line, word.start)), (row, text::column_of(&line, last))));
        }
    }

    pub fn drag(&mut self, position: Position) {
        if position.y < self.area.y {
            self.scroll(-1);
        } else if position.y >= self.area.bottom() {
            self.scroll(1);
        }
        let to = self.spot_at(position);
        if let Some((_, end)) = &mut self.selection {
            *end = to;
        }
    }

    pub fn clear_selection(&mut self) {
        self.selection = None;
    }

    /// The first and last characters selected; `None` when the pointer did not move.
    fn selected(&self) -> Option<(Spot, Spot)> {
        let (from, to) = self.selection.filter(|(from, to)| from != to)?;
        Some((from.min(to), from.max(to)))
    }

    /// The columns of `row` that are selected, the end excluded.
    fn selected_columns(&self, row: usize) -> Option<(usize, usize)> {
        let ((first, from), (last, to)) = self.selected()?;
        let start = match row == first {
            true => from,
            false => MARGIN,
        };
        let end = match row == last {
            true => to + 1,
            false => usize::MAX,
        };
        (first..=last).contains(&row).then_some((start, end))
    }

    pub fn selected_text(&self) -> Option<String> {
        let ((first, _), (last, _)) = self.selected()?;
        let lines = (first..=last).filter_map(|row| {
            let line = self.row(row)?.text();
            let (from, to) = self.selected_columns(row)?;
            let mut at = 0;
            let part: String = line
                .chars()
                .filter(|c| {
                    let column = at;
                    at += text::char_width(*c, at);
                    (from..to).contains(&column)
                })
                .collect();
            Some(part.trim_end().to_string())
        });
        let text = lines.collect::<Vec<_>>().join("\n");
        (!text.trim().is_empty()).then_some(text)
    }

    // Drawing.

    /// Follow the conversation `model`, which counts `revision` changes, those of how the
    /// ones of `threads` its agent started stand included, then the messages `unsent`, in
    /// `area`.
    pub fn update(&mut self, model: &ThreadModel, unsent: &[Unsent], revision: u64, threads: &[Thread], area: Rect) {
        self.area = area;
        if self.thread.as_ref() != Some(&model.thread.id) {
            *self = Self { thread: Some(model.thread.id.clone()), folds: std::mem::take(&mut self.folds), area, ..Self::default() };
        }
        let counts = model.running_turn().is_some() || model.thread.limit.is_some();
        let second = match counts {
            true => now_ms() / 1000,
            false => 0,
        };
        let made_of = MadeOf { revision, columns: area.width, folds: self.fold_count, second };
        if self.made_of.replace(made_of) == Some(made_of) {
            return;
        }
        let shown = self.top.and_then(|top| {
            let block = self.placed.iter().rfind(|block| block.start <= top)?;
            Some((block.key.clone(), top - block.start))
        });
        self.place(model, unsent, threads, area.width);
        // What shows stays where it is when rows come before it.
        if let Some((key, offset)) = shown
            && let Some(block) = self.placed.iter().find(|block| block.key == key)
        {
            self.top = Some(block.start + offset.min(block.rows.len().saturating_sub(1)));
        }
    }

    fn place(&mut self, model: &ThreadModel, unsent: &[Unsent], threads: &[Thread], columns: u16) {
        let folds = &self.folds;
        let is_open = |key: &str, default: bool| folds.get(key).copied().unwrap_or(default);
        let look = Look { model, unsent, threads, columns: columns.into(), is_open: &is_open };
        let mut cache = HashMap::new();
        let mut start = 0;
        self.placed.clear();
        self.said.clear();
        for block in blocks(model, unsent, is_open) {
            // The rows also depend on these, so a change of one makes them all again.
            let key = format!("{}/{columns}/{}/{}/{}", block.key, block.depth, is_open(&block.key, false), is_open(&format!("all:{}", block.key), false));
            let item = lasting_item(model, &block);
            let known = item.and_then(|item| self.cache.remove(&key).filter(|cached| cached.item == *item));
            let rows = known.map_or_else(|| Rc::new(look.rows(&block)), |cached| cached.rows);
            if let Some(item) = item {
                cache.insert(key, Cached { item: item.clone(), rows: rows.clone() });
            }
            if let Some(said) = said_in(model, &block) {
                self.said.push((start, first_line(said)));
            }
            let len = rows.len();
            self.placed.push(Placed { key: block.key, start, rows });
            start += len;
        }
        self.cache = cache;
    }

    pub fn draw(&mut self, painter: &mut Painter) {
        let (area, first) = (self.area, self.first());
        for y in 0..area.height {
            let line = Rect { y: area.y + y, height: 1, ..area };
            if let Some(row) = self.row(first + usize::from(y)) {
                draw_row(painter, line, row);
            }
            if let Some((from, to)) = self.selected_columns(first + usize::from(y)) {
                let from = from.min(line.width.into()) as u16;
                let to = to.min(line.width.into()) as u16;
                painter.tint(Rect { x: line.x + from, width: to.saturating_sub(from), ..line }, theme::SELECTION);
            }
        }
        painter.scrollbar(area, first, self.len());
        self.draw_message_above(painter, first);
        self.draw_news(painter);
    }

    /// Keep in view the message that what shows answers.
    fn draw_message_above(&self, painter: &mut Painter, first: usize) {
        let Some((row, says)) = self.said.iter().rfind(|(row, _)| row + 1 < first) else {
            return;
        };
        // The next message pushes it away as it comes.
        if self.said.iter().any(|(next, _)| (first..first + 2).contains(next)) || self.area.height < 6 {
            return;
        }
        let line = Rect { height: 1, ..self.area };
        painter.fill(line, theme::INPUT);
        painter.text(line.x + 1, line.y, 2, "┃", theme::ACCENT);
        painter.text(line.x + 3, line.y, line.width.saturating_sub(4), says, theme::MUTED);
        painter.hits.add(line, Action::ScrollTo(*row));
    }

    /// Say that more came while the end does not show.
    fn draw_news(&mut self, painter: &mut Painter) {
        if self.top.is_none() {
            self.seen = self.len();
            return;
        }
        let label = match self.len() > self.seen {
            true => " ↓ New below ",
            false => " ↓ ",
        };
        let style = Style::new().fg(theme::BRIGHT).bg(theme::ACTIVE);
        let right = self.area.right().saturating_sub(2);
        painter.button_before(right, self.area.bottom().saturating_sub(1), label, style, Action::ToEnd);
    }
}

/// The item `block` shows, when nothing else changes its rows: not the clock, its steps, the
/// thread it started or the user's answer.
fn lasting_item<'a>(model: &'a ThreadModel, block: &Block) -> Option<&'a Item> {
    let What::Item(ix) = block.what else {
        return None;
    };
    let item = &model.items[ix];
    (!blocks::is_subagent(item) && !blocks::is_started_thread(item) && !blocks::is_record(item)).then_some(item)
}

fn draw_row(painter: &mut Painter, line: Rect, row: &Row) {
    if let Some(background) = row.background {
        painter.fill(Rect { x: line.x + 1, width: line.width.saturating_sub(2), ..line }, background);
    }
    let whole = row.actions.first().is_some_and(|(columns, _)| columns.end == u16::MAX);
    if whole && painter.is_hovered(line) {
        painter.tint(line, theme::HOVER);
    }
    painter.line(line, &row.line);
    for (columns, action) in &row.actions {
        let start = columns.start.min(line.width);
        let area = Rect { x: line.x + start, width: columns.end.min(line.width) - start, ..line };
        if columns.end != u16::MAX && painter.is_hovered(area) {
            painter.tint(area, theme::ACTIVE);
        }
        painter.hits.add(area, action.clone());
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use code_code_tui_kit::Hits;
    use loft_protocol::{ItemBody, ItemStatus};
    use ratatui::buffer::Buffer;
    use serde_json::json;

    use super::*;

    fn item(id: &str, body: serde_json::Value) -> Item {
        serde_json::from_value(json!({ "id": id, "thread_id": "t", "turn_id": "turn", "ordinal": id.parse::<u64>().unwrap(), "status": "completed", "updated_at_ms": 0, "body": body })).unwrap()
    }

    pub fn said(id: &str, text: &str) -> Item {
        item(id, json!({ "kind": "user_message", "text": text }))
    }

    pub fn wrote(id: &str, text: &str) -> Item {
        item(id, json!({ "kind": "assistant_message", "text": text }))
    }

    pub fn thought(id: &str) -> Item {
        item(id, json!({ "kind": "reasoning", "text": "**Hm**" }))
    }

    pub fn step(id: &str) -> Item {
        item(id, json!({ "kind": "tool_call", "tool": "Bash", "tool_kind": "command", "title": "Bash", "input": { "command": "ls" }, "output": "a\nb", "is_error": false }))
    }

    pub fn published(id: &str, title: &str, version: u64) -> Item {
        let answer = json!({ "name": title, "version": version }).to_string();
        item(id, json!({ "kind": "tool_call", "tool": "mcp__code-code__publish_artifact", "tool_kind": "mcp", "title": "Publish", "input": { "title": title }, "output": answer, "is_error": false }))
    }

    pub fn subagent(id: &str, title: &str) -> Item {
        item(id, json!({ "kind": "tool_call", "tool": "Agent", "tool_kind": "subagent", "title": title, "input": {}, "output": "Fine", "is_error": false }))
    }

    /// The agent starting the thread `id`.
    pub fn starting(of: &str, id: &str) -> Item {
        let answer = json!({ "thread_id": id }).to_string();
        item(of, json!({ "kind": "tool_call", "tool": "mcp__code-code__send_chat_message", "tool_kind": "mcp", "title": "Send", "input": { "text": "Write the tests", "new_thread": true }, "output": answer, "is_error": false }))
    }

    pub fn conversation(status: &str, items: Vec<Item>) -> ThreadModel {
        ThreadModel {
            seq: 0,
            thread: serde_json::from_value(json!({ "id": "t", "project_id": "p", "title": "t", "harness": "claude", "cwd": "/src", "status": "idle", "created_at_ms": 0, "updated_at_ms": 0 })).unwrap(),
            turns: vec![serde_json::from_value(json!({ "id": "turn", "thread_id": "t", "ordinal": 1, "status": status, "started_at_ms": 0, "ended_at_ms": 2000 })).unwrap()],
            items,
            requests: Vec::new(),
            queue: Vec::new(),
            older: false,
            outline: Vec::new(),
        }
    }

    fn drawn(transcript: &mut Transcript) -> (Vec<String>, Hits<Action>) {
        let mut buffer = Buffer::empty(transcript.area);
        let mut hits = Hits::default();
        transcript.draw(&mut Painter { buffer: &mut buffer, hits: &mut hits, pointer: Position::new(99, 99), caret: None });
        let area = transcript.area;
        let line = |y: u16| (0..area.width).map(|x| buffer[(x, y)].symbol()).collect::<String>().trim_end().to_string();
        ((0..area.height).map(line).collect(), hits)
    }

    #[test]
    fn a_step_unfolds_where_it_was_clicked() {
        let model = conversation("running", vec![said("1", "go"), step("2")]);
        let mut transcript = Transcript::default();
        let area = Rect::new(0, 0, 30, 12);
        transcript.update(&model, &[], 1, &[], area);
        let (lines, hits) = drawn(&mut transcript);
        assert_eq!(lines[1], " ┃ go");
        assert_eq!(lines[4], " $ ls");
        let Some((Action::Toggle(key, default), _)) = hits.target(Position::new(5, 4)) else {
            panic!("the step takes no click");
        };
        assert!(transcript.toggle(&key, default));
        transcript.update(&model, &[], 1, &[], area);
        assert_eq!(drawn(&mut transcript).0[4..7], [" $ ls", "   a", "   b"]);
    }

    #[test]
    fn a_message_shows_when_it_was_written_not_when_it_left_the_queue() {
        let mut message = said("1", "go");
        message.started_at_ms = Some(1_000_000_000_000);
        message.updated_at_ms = 1_000_003_600_000;
        let mut transcript = Transcript::default();
        transcript.update(&conversation("running", vec![message]), &[], 1, &[], Rect::new(0, 0, 40, 12));
        let written = agent_chat_model::reports::local_time_ms(1_000_000_000_000).unwrap();
        assert_eq!(drawn(&mut transcript).0[2], format!(" ┃ {written} ✓✓"));
    }

    #[test]
    fn what_shows_stays_while_more_comes_and_older_turns_are_read() {
        let long = (0..30).map(|line| format!("line {line}")).collect::<Vec<_>>().join("\n\n");
        let mut model = conversation("completed", vec![said("5", "go"), wrote("6", &long)]);
        let mut transcript = Transcript::default();
        let area = Rect::new(0, 0, 30, 10);
        transcript.update(&model, &[], 1, &[], area);
        transcript.scroll(-20);
        let before = drawn(&mut transcript).0;
        model.items.insert(0, said("1", "earlier"));
        model.items.push(wrote("7", "more"));
        // The turn's last message is its answer now, and the long one folds: keep it open.
        transcript.toggle("work:turn", false);
        transcript.update(&model, &[], 2, &[], area);
        let said = |lines: &[String]| -> Vec<String> { lines[1..8].iter().map(|line| line.trim_matches([' ', '▐']).to_string()).collect() };
        assert_eq!(said(&drawn(&mut transcript).0), said(&before));
    }

    #[test]
    fn selected_text_is_what_the_pointer_went_over() {
        let model = conversation("completed", vec![wrote("1", "one two\n\nthree")]);
        let mut transcript = Transcript::default();
        transcript.update(&model, &[], 1, &[], Rect::new(0, 0, 30, 10));
        transcript.press(Position::new(5, 0), false);
        assert_eq!(transcript.selected_text(), None);
        transcript.drag(Position::new(3, 2));
        assert_eq!(transcript.selected_text().as_deref(), Some("two\n\nthr"));
        transcript.press(Position::new(2, 0), true);
        assert_eq!(transcript.selected_text().as_deref(), Some("one"));
    }

    #[test]
    fn an_item_that_grows_is_made_again() {
        let mut model = conversation("running", vec![wrote("1", "one")]);
        let mut transcript = Transcript::default();
        let area = Rect::new(0, 0, 30, 10);
        transcript.update(&model, &[], 1, &[], area);
        model.items[0].body = ItemBody::AssistantMessage { text: "one two".into() };
        model.items[0].status = ItemStatus::InProgress;
        transcript.update(&model, &[], 2, &[], area);
        assert_eq!(drawn(&mut transcript).0[0], " one two");
    }

    #[test]
    fn a_message_not_confirmed_shows_after_the_others_with_its_checks() {
        use agent_chat_model::outbox::{Courier, Outbox};
        let model = conversation("completed", vec![said("1", "go"), wrote("2", "Done")]);
        let outbox = Outbox::default();
        outbox.write(&model.thread.id, Some(&model.thread), false, "again".into(), Vec::new(), loft_protocol::Delivery::NextTurn);
        let mut transcript = Transcript::default();
        let area = Rect::new(0, 0, 90, 24);
        let mut shown = |outbox: &Outbox| {
            transcript.update(&model, &outbox.of(&model.thread.id), outbox.revision(), &[], area);
            let rows = drawn(&mut transcript).0;
            let at = rows.iter().position(|row| row == " ┃ again").expect("it does not show");
            rows[at + 1..at + 4].to_vec()
        };
        let written = agent_chat_model::reports::local_time_ms(outbox.of(&model.thread.id)[0].written_at_ms).unwrap();
        let waits = shown(&outbox);
        assert_eq!(waits[0], format!(" ┃ {written}"));
        assert!(waits[1].contains("Not sent yet") && waits[2].contains("Edit") && waits[2].contains("Remove"), "{waits:?}");
        let mut courier = Courier::sharing(outbox.clone());
        let (id, _) = courier.next(std::slice::from_ref(&model.thread)).unwrap();
        let sent = shown(&outbox);
        assert_eq!((sent[0].as_str(), sent[1].trim()), (format!(" ┃ {written} ✓").as_str(), ""));
        courier.answered(&id, Ok(loft_protocol::Response::Ok));
        assert_eq!(shown(&outbox)[0], format!(" ┃ {written} ✓✓"));
    }
}
