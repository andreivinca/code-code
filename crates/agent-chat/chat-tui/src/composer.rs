//! Where the user writes: the text as it wraps, the files with it, what can complete it and
//! the prompts sent before.

use std::ops::Range;
use std::path::Path;

use agent_chat_model::completion::{Kind, match_commands, trigger};
use agent_chat_model::recall::{Recall, Step};
use code_code_tui_kit::{Buffer, ListState, Motion, Place, text, theme};
use loft_protocol::{Attachment, SlashCommandInfo};
use ratatui::crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use ratatui::layout::{Position, Rect};
use ratatui::style::Style;

use crate::Painter;
use crate::action::Action;
use crate::store::{Delivery, Outgoing};

/// The most rows of text that show.
const MOST_ROWS: usize = 8;
/// The most completions that show.
const MOST_COMPLETIONS: usize = 8;
/// The largest file a message takes, in bytes, and how many of them, as the host does.
const LARGEST_FILE: u64 = 20 * 1024 * 1024;
const MOST_FILES: usize = 10;

/// What typing on could be.
struct Completion {
    kind: Kind,
    /// The bytes of the text it takes the place of.
    range: Range<usize>,
    query: String,
}

/// A completion as it is listed.
struct Offer {
    label: String,
    detail: String,
    /// What it puts in the composer.
    text: String,
}

/// A row of the text as it wraps: characters of a line of it.
struct Wrapped {
    line: usize,
    columns: Range<usize>,
}

/// What a key does besides editing.
#[derive(Debug, PartialEq)]
pub enum Typed {
    /// It edited, or moved the caret.
    Taken,
    Send(Delivery),
    /// Copy this.
    Copy(String),
    /// It is no key of the composer.
    Passed,
}

pub struct Composer {
    buffer: Buffer,
    files: Vec<Attachment>,
    recall: Recall,
    completion: Option<Completion>,
    offers: Vec<Offer>,
    list: ListState,
    /// The first row of the text that shows.
    top: usize,
    /// Where the text was drawn last.
    area: Rect,
}

impl Default for Composer {
    fn default() -> Self {
        Self { buffer: Buffer::new(""), files: Vec::new(), recall: Recall::default(), completion: None, offers: Vec::new(), list: ListState::default(), top: 0, area: Rect::default() }
    }
}

/// `line` in ranges of its characters that take at most `columns` columns, broken between
/// words where it can be.
fn wrap(line: &str, columns: usize) -> Vec<Range<usize>> {
    let chars: Vec<char> = line.chars().collect();
    let mut rows = Vec::new();
    let mut start = 0;
    loop {
        let (mut end, mut used) = (start, 0);
        while let Some(c) = chars.get(end) {
            used += text::char_width(*c, used);
            if used > columns.max(1) {
                break;
            }
            end += 1;
        }
        if end >= chars.len() {
            rows.push(start..chars.len());
            return rows;
        }
        let word = chars[start..end].iter().rposition(|c| *c == ' ').map(|space| start + space + 1);
        end = word.unwrap_or(end.max(start + 1));
        rows.push(start..end);
        start = end;
    }
}

impl Composer {
    pub fn text(&self) -> String {
        self.buffer.text()
    }

    pub fn is_empty(&self) -> bool {
        self.files.is_empty() && self.buffer.lines().iter().all(|line| line.trim().is_empty())
    }

    pub fn has_selection(&self) -> bool {
        self.buffer.selection().is_some()
    }

    /// Hold `message`, with the caret at its end.
    pub fn set(&mut self, message: Outgoing) {
        self.set_text(&message.text);
        self.files = message.files;
        self.recall.reset();
        self.completion = None;
    }

    fn set_text(&mut self, text: &str) {
        self.buffer = Buffer::new(text);
        self.buffer.go(Motion::End, false);
    }

    /// Put `message`, which was not sent, before what is typed.
    pub fn give_back(&mut self, message: Outgoing) {
        let typed = self.text();
        let text = match typed.trim().is_empty() {
            true => message.text,
            false => format!("{}\n\n{typed}", message.text),
        };
        self.set_text(&text);
        self.files.splice(0..0, message.files);
    }

    /// Take the message out.
    pub fn take(&mut self) -> Outgoing {
        let message = Outgoing { text: self.text().trim().to_string(), files: std::mem::take(&mut self.files) };
        self.set(Outgoing::default());
        message
    }

    /// Type what was pasted; the path of a picture, as a terminal gives a file dropped on
    /// it, attaches the picture.
    pub fn paste(&mut self, pasted: &str) -> Result<(), String> {
        match picture_at(pasted) {
            Some(path) => self.attach(path)?,
            None => self.buffer.insert(pasted),
        }
        self.after_edit();
        Ok(())
    }

    fn attach(&mut self, path: &Path) -> Result<(), String> {
        if self.files.len() >= MOST_FILES {
            return Err(format!("A message takes at most {MOST_FILES} files"));
        }
        let name = path.file_name().unwrap_or_default().to_string_lossy().into_owned();
        let failed = |error: std::io::Error| format!("Couldn't read {name}: {error}");
        if std::fs::metadata(path).map_err(failed)?.len() > LARGEST_FILE {
            return Err(format!("{name} is larger than 20 MB"));
        }
        let data = std::fs::read(path).map_err(failed)?;
        let mime = picture_type(path).unwrap_or_default().to_string();
        self.files.push(Attachment { name, mime, data: data.into(), path: None });
        Ok(())
    }

    pub fn detach(&mut self, ix: usize) {
        if ix < self.files.len() {
            self.files.remove(ix);
        }
    }

    // Completing.

    /// What is typed changed: see what could complete it.
    fn after_edit(&mut self) {
        let caret = self.buffer.caret();
        let before: usize = self.buffer.lines()[..caret.line].iter().map(|line| line.len() + 1).sum();
        let at = before + text::byte_of(self.buffer.line(), caret.column);
        self.completion = trigger(&self.text(), at).map(|(kind, range, query)| Completion { kind, range, query });
        self.list = ListState::default();
    }

    /// The part of a file's path typed after `@`, when that is being typed.
    pub fn file_wanted(&self) -> Option<&str> {
        self.completion.as_ref().filter(|completion| completion.kind == Kind::File).map(|completion| completion.query.as_str())
    }

    pub fn is_typing_command(&self) -> bool {
        self.completion.as_ref().is_some_and(|completion| completion.kind == Kind::Slash)
    }

    /// Offer what of `commands` and `files` completes what is typed.
    pub fn offer(&mut self, commands: &[SlashCommandInfo], files: &[String]) {
        self.offers = match &self.completion {
            Some(Completion { kind: Kind::Slash, query, .. }) => match_commands(commands, query)
                .into_iter()
                .map(|command| Offer { label: format!("/{} {}", command.name, command.argument_hint).trim_end().into(), detail: command.description.clone(), text: format!("/{} ", command.name) })
                .collect(),
            Some(Completion { kind: Kind::File, .. }) => files.iter().map(|path| Offer { label: path.clone(), detail: String::new(), text: format!("@{path} ") }).collect(),
            None => Vec::new(),
        };
    }

    /// Put the completion `ix` in place of what it completes.
    pub fn complete(&mut self, ix: usize) {
        let (Some(completion), Some(offer)) = (self.completion.take(), self.offers.get(ix)) else {
            return;
        };
        let caret = self.buffer.caret();
        let typed = self.text()[completion.range].chars().count();
        self.buffer.replace(Place::new(caret.line, caret.column.saturating_sub(typed))..caret, &offer.text);
        self.offers.clear();
    }

    pub fn is_completing(&self) -> bool {
        self.completion.is_some() && !self.offers.is_empty()
    }

    pub fn stop_completing(&mut self) {
        self.completion = None;
        self.offers.clear();
    }

    // Keys and the pointer.

    /// Edit as `key` says; `prompts` are those sent in the thread, the first one first.
    pub fn key(&mut self, key: KeyEvent, prompts: impl FnOnce() -> Vec<String>) -> Typed {
        let held = |modifier: KeyModifiers| key.modifiers.contains(modifier);
        let ctrl = held(KeyModifiers::CONTROL);
        if self.is_completing() && self.key_of_completion(key) {
            return Typed::Taken;
        }
        match key.code {
            KeyCode::Enter if ctrl => return Typed::Send(Delivery::Steering),
            KeyCode::Enter if key.modifiers.is_empty() => return Typed::Send(Delivery::Queued),
            KeyCode::Enter => self.buffer.insert("\n"),
            KeyCode::Char('j') if ctrl => self.buffer.insert("\n"),
            KeyCode::Char('c') if ctrl => return self.buffer.selected_text().map_or(Typed::Passed, Typed::Copy),
            KeyCode::Char('x') if ctrl => {
                return match self.has_selection() {
                    true => Typed::Copy(self.buffer.cut()),
                    false => Typed::Passed,
                };
            }
            KeyCode::Up | KeyCode::Down if key.modifiers.is_empty() => self.go_up_or_down(key.code == KeyCode::Up, prompts),
            KeyCode::PageUp | KeyCode::PageDown | KeyCode::Tab | KeyCode::BackTab | KeyCode::Esc => return Typed::Passed,
            _ if !self.buffer.key(key, 1) => return Typed::Passed,
            _ => {}
        }
        let moved = matches!(key.code, KeyCode::Up | KeyCode::Down | KeyCode::Left | KeyCode::Right | KeyCode::Home | KeyCode::End);
        match moved {
            true => self.stop_completing(),
            false => self.after_edit(),
        }
        Typed::Taken
    }

    fn key_of_completion(&mut self, key: KeyEvent) -> bool {
        match key.code {
            KeyCode::Up => self.list.move_by(-1, self.offers.len()),
            KeyCode::Down => self.list.move_by(1, self.offers.len()),
            KeyCode::Esc => self.stop_completing(),
            // A command typed whole is sent, not completed with itself.
            KeyCode::Enter if self.offers.get(self.list.selected).is_some_and(|offer| offer.text.trim_end() == self.text()) => return false,
            KeyCode::Tab | KeyCode::Enter if key.modifiers.is_empty() => self.complete(self.list.selected),
            _ => return false,
        }
        true
    }

    /// Go to the row above or below; from an empty composer, and from a prompt recalled,
    /// to the prompt sent before or after.
    fn go_up_or_down(&mut self, up: bool, prompts: impl FnOnce() -> Vec<String>) {
        let current = self.text();
        let step = match up {
            true => self.recall.back(&current, &prompts()),
            false => self.recall.forward(&current, &prompts()),
        };
        match step {
            Step::Show(prompt) => self.set_text(&prompt),
            Step::Stay => {}
            Step::Pass => {
                let rows = self.rows();
                let (row, column) = self.caret_in(&rows);
                match up {
                    true if row == 0 => self.buffer.go(Motion::Start, false),
                    false if row + 1 == rows.len() => self.buffer.go(Motion::End, false),
                    true => self.go_to(&rows[row - 1], column, false),
                    false => self.go_to(&rows[row + 1], column, false),
                }
            }
        }
    }

    /// Put the caret on the character of `row` drawn at `column`.
    fn go_to(&mut self, row: &Wrapped, column: usize, selecting: bool) {
        let shown: String = self.shown(row);
        let last = row.columns.start + text::char_at(&shown, column);
        self.buffer.move_to(Place::new(row.line, last), selecting);
    }

    fn shown(&self, row: &Wrapped) -> String {
        self.buffer.lines()[row.line].chars().skip(row.columns.start).take(row.columns.len()).collect()
    }

    /// Put the caret where the pointer is; `false` when it is not on the text.
    pub fn press(&mut self, position: Position, clicks: u8) -> bool {
        if !self.area.contains(position) {
            return false;
        }
        self.point(position, false);
        if clicks == 2 {
            self.buffer.select_word(self.buffer.caret());
        } else if clicks > 2 {
            self.buffer.select_all();
        }
        self.stop_completing();
        true
    }

    /// Move the caret to `position`, selecting what it goes over when `selecting`.
    pub fn point(&mut self, position: Position, selecting: bool) {
        let rows = self.rows();
        let row = self.top + usize::from(position.y.saturating_sub(self.area.y));
        if let Some(row) = rows.get(row.min(rows.len() - 1)) {
            self.go_to(row, position.x.saturating_sub(self.area.x).into(), selecting);
        }
    }

    // Drawing.

    fn rows(&self) -> Vec<Wrapped> {
        self.rows_in(self.area.width)
    }

    fn rows_in(&self, columns: u16) -> Vec<Wrapped> {
        // The caret after a full row takes a column too.
        let columns = usize::from(columns).saturating_sub(1).max(1);
        let lines = self.buffer.lines().iter().enumerate();
        lines.flat_map(|(line, content)| wrap(content, columns).into_iter().map(move |columns| Wrapped { line, columns })).collect()
    }

    /// The row of `rows` the caret is on, and the column of it.
    fn caret_in(&self, rows: &[Wrapped]) -> (usize, usize) {
        let caret = self.buffer.caret();
        let row = rows.iter().rposition(|row| row.line == caret.line && row.columns.start <= caret.column).unwrap_or_default();
        (row, text::column_of(&self.shown(&rows[row]), caret.column - rows[row].columns.start))
    }

    /// How many rows the text and its files take in `columns`.
    pub fn height(&self, columns: u16) -> u16 {
        (self.rows_in(columns).len().min(MOST_ROWS) + usize::from(!self.files.is_empty())) as u16
    }

    pub fn draw(&mut self, painter: &mut Painter, area: Rect, placeholder: &str, has_keyboard: bool) {
        let mut area = area;
        if !self.files.is_empty() && area.height > 1 {
            self.draw_files(painter, Rect { height: 1, ..area });
            area = Rect { y: area.y + 1, height: area.height - 1, ..area };
        }
        self.area = area;
        painter.hits.add(area, Action::Compose);
        let rows = self.rows();
        let (caret_row, caret_column) = self.caret_in(&rows);
        let height = usize::from(area.height).max(1);
        self.top = self.top.clamp((caret_row + 1).saturating_sub(height), caret_row).min(rows.len().saturating_sub(height));
        if self.text().is_empty() {
            painter.text(area.x, area.y, area.width, placeholder, theme::MUTED);
        }
        for (row, y) in rows.iter().skip(self.top).zip(area.y..area.bottom()) {
            painter.cells(Rect { y, height: 1, ..area }, 0, &self.shown(row), Style::new().fg(theme::FOREGROUND));
            self.tint_selection(painter, Rect { y, height: 1, ..area }, row);
        }
        if has_keyboard {
            painter.caret = Some(Position { x: area.x + caret_column as u16, y: area.y + (caret_row - self.top) as u16 });
        }
    }

    fn tint_selection(&self, painter: &mut Painter, line: Rect, row: &Wrapped) {
        let Some(selected) = self.buffer.selection() else {
            return;
        };
        let (start, end) = (Place::new(row.line, row.columns.start).max(selected.start), Place::new(row.line, row.columns.end).min(selected.end));
        if start >= end {
            return;
        }
        let shown = self.shown(row);
        let column = |place: Place| text::column_of(&shown, place.column - row.columns.start) as u16;
        painter.tint(Rect { x: line.x + column(start), width: column(end) - column(start), ..line }, theme::SELECTION);
    }

    fn draw_files(&self, painter: &mut Painter, line: Rect) {
        let mut x = line.x;
        for (ix, file) in self.files.iter().enumerate() {
            let label = format!(" ▣ {} × ", text::fit(&file.name, 24));
            if x + text::width(&label) as u16 > line.right() {
                return;
            }
            x += painter.button(x, line.y, &label, Style::new().fg(theme::ACCENT).bg(theme::ACTIVE), Action::Detach(ix)) + 1;
        }
    }

    /// Draw what could complete the text, in rows that end above `bottom`.
    pub fn draw_completions(&mut self, painter: &mut Painter, area: Rect, bottom: u16) {
        if !self.is_completing() {
            return;
        }
        let height = (self.offers.len().min(MOST_COMPLETIONS) as u16).min(bottom.saturating_sub(area.y));
        let list = Rect { y: bottom - height, height, ..area };
        painter.fill(list, theme::POPOVER);
        let shown = self.list.visible(self.offers.len(), height);
        for (ix, y) in shown.zip(list.y..) {
            let line = Rect { y, height: 1, ..list };
            if ix == self.list.selected {
                painter.select_row(line);
            } else if painter.is_hovered(line) {
                painter.fill(line, theme::ACTIVE);
            }
            let offer = &self.offers[ix];
            let used = painter.text(line.x + 1, y, line.width.saturating_sub(2), &offer.label, theme::FOREGROUND);
            painter.text(line.x + 3 + used, y, line.width.saturating_sub(4 + used), &offer.detail, theme::MUTED);
            painter.hits.add(line, Action::Complete(ix));
        }
    }
}

fn picture_type(path: &Path) -> Option<&'static str> {
    match path.extension()?.to_str()?.to_ascii_lowercase().as_str() {
        "png" => Some("image/png"),
        "jpg" | "jpeg" => Some("image/jpeg"),
        "gif" => Some("image/gif"),
        "webp" => Some("image/webp"),
        _ => None,
    }
}

/// The picture whose whole path `pasted` is, as terminals quote it.
fn picture_at(pasted: &str) -> Option<&Path> {
    let path = Path::new(pasted.trim().trim_matches(['\'', '"']));
    (path.is_absolute() && picture_type(path).is_some() && path.is_file()).then_some(path)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn press(composer: &mut Composer, code: KeyCode, modifiers: KeyModifiers) -> Typed {
        composer.key(KeyEvent::new(code, modifiers), || vec!["before".into()])
    }

    fn typed(text: &str) -> Composer {
        let mut composer = Composer::default();
        for c in text.chars() {
            press(&mut composer, KeyCode::Char(c), KeyModifiers::NONE);
        }
        composer
    }

    #[test]
    fn text_wraps_between_words() {
        assert_eq!(wrap("one two three", 8), [0..8, 8..13]);
        assert_eq!(wrap("abcdefgh", 3), [0..3, 3..6, 6..8]);
        assert_eq!(wrap("", 3).first(), Some(&(0..0)));
    }

    #[test]
    fn the_caret_goes_by_rows_as_they_wrap() {
        let mut composer = typed("one two three");
        composer.area = Rect::new(0, 0, 9, 4);
        press(&mut composer, KeyCode::Up, KeyModifiers::NONE);
        assert_eq!(composer.buffer.caret(), Place::new(0, 5));
        press(&mut composer, KeyCode::Down, KeyModifiers::NONE);
        assert_eq!(composer.buffer.caret(), Place::new(0, 13));
    }

    #[test]
    fn enter_sends_and_with_shift_breaks_the_line() {
        let mut composer = typed("a");
        assert_eq!(press(&mut composer, KeyCode::Enter, KeyModifiers::SHIFT), Typed::Taken);
        assert_eq!(press(&mut composer, KeyCode::Enter, KeyModifiers::NONE), Typed::Send(Delivery::Queued));
        assert_eq!(press(&mut composer, KeyCode::Enter, KeyModifiers::CONTROL), Typed::Send(Delivery::Steering));
        assert_eq!(composer.text(), "a\n");
    }

    #[test]
    fn up_recalls_what_was_sent_before() {
        let mut composer = Composer::default();
        press(&mut composer, KeyCode::Up, KeyModifiers::NONE);
        assert_eq!(composer.text(), "before");
        press(&mut composer, KeyCode::Down, KeyModifiers::NONE);
        assert_eq!(composer.text(), "");
    }

    #[test]
    fn a_completion_takes_the_place_of_what_it_completes() {
        let mut composer = typed("see @src/ma");
        assert_eq!(composer.file_wanted(), Some("src/ma"));
        composer.offer(&[], &["src/main.rs".into()]);
        press(&mut composer, KeyCode::Enter, KeyModifiers::NONE);
        assert_eq!(composer.text(), "see @src/main.rs ");
        let mut composer = typed("/mod");
        let commands = agent_chat_model::commands::offered(Vec::new());
        composer.offer(&commands, &[]);
        press(&mut composer, KeyCode::Tab, KeyModifiers::NONE);
        assert_eq!(composer.text(), "/model ");
    }

    #[test]
    fn a_command_typed_whole_is_sent() {
        let mut composer = typed("/new");
        composer.offer(&agent_chat_model::commands::offered(Vec::new()), &[]);
        assert_eq!(press(&mut composer, KeyCode::Enter, KeyModifiers::NONE), Typed::Send(Delivery::Queued));
    }

    #[test]
    fn the_path_of_a_picture_attaches_it() {
        let folder = tempfile::tempdir().unwrap();
        let path = folder.path().join("a b.png");
        std::fs::write(&path, b"png").unwrap();
        let mut composer = Composer::default();
        composer.paste(&format!("'{}' ", path.display())).unwrap();
        assert_eq!((composer.text().as_str(), composer.files[0].name.as_str()), ("", "a b.png"));
        composer.paste("/not/there.png").unwrap();
        assert_eq!(composer.take().text, "/not/there.png");
    }
}
