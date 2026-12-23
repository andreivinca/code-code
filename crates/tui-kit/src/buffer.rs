//! Text of many lines as it is edited: its lines, the caret and selection, and what
//! undoing takes back.

use std::ops::Range;

use ratatui::crossterm::event::{KeyCode, KeyEvent, KeyModifiers};

use crate::text;

/// One step of the indentation typed with Tab, in a file that uses spaces.
const INDENT: &str = "    ";

/// A line and a character of it, both zero-based.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord)]
pub struct Place {
    pub line: usize,
    pub column: usize,
}

impl Place {
    pub fn new(line: usize, column: usize) -> Self {
        Self { line, column }
    }
}

/// `old`, which was at `start`, became `new`.
#[derive(Clone, Debug)]
struct Edit {
    start: Place,
    old: String,
    new: String,
}

/// The lines an edit changed: the text of `range` was replaced, and what replaced it ends in
/// `last_line`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Replaced {
    pub range: Range<Place>,
    pub last_line: usize,
}

/// The edits undone together, and where the caret was before them.
#[derive(Clone, Debug)]
struct Step {
    edits: Vec<Edit>,
    caret: Place,
    anchor: Option<Place>,
    /// Whether it is characters typed one after the other, which more can join.
    typed: bool,
}

/// Where a key moves the caret.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Motion {
    Left,
    Right,
    WordLeft,
    WordRight,
    /// Rows down, or up when negative.
    Rows(isize),
    LineStart,
    LineEnd,
    Start,
    End,
}

#[derive(Debug)]
pub struct Buffer {
    /// Never empty.
    lines: Vec<String>,
    caret: Place,
    /// Where the selection started; `None` without one.
    anchor: Option<Place>,
    /// The column the caret keeps to as it moves over shorter lines, as drawn.
    kept_column: Option<usize>,
    undo: Vec<Step>,
    redo: Vec<Step>,
    /// The edits not asked for yet.
    edits: Vec<Replaced>,
    /// The first line that changed since it was last asked.
    changed_from: Option<usize>,
}

fn split(text: &str) -> Vec<String> {
    text.split('\n').map(str::to_string).collect()
}

/// Where text that starts at `start` ends.
fn end_of(start: Place, text: &str) -> Place {
    match text.rsplit_once('\n') {
        Some((before, last)) => Place::new(start.line + before.matches('\n').count() + 1, last.chars().count()),
        None => Place::new(start.line, start.column + text.chars().count()),
    }
}

impl Buffer {
    pub fn new(text: &str) -> Self {
        Self {
            lines: split(text),
            caret: Place::default(),
            anchor: None,
            kept_column: None,
            undo: Vec::new(),
            redo: Vec::new(),
            edits: Vec::new(),
            changed_from: Some(0),
        }
    }

    pub fn text(&self) -> String {
        self.lines.join("\n")
    }

    pub fn lines(&self) -> &[String] {
        &self.lines
    }

    pub fn caret(&self) -> Place {
        self.caret
    }

    /// The line the caret is on.
    pub fn line(&self) -> &str {
        &self.lines[self.caret.line]
    }

    /// Hold `text`, which someone else changed it to; the caret stays where it was as far
    /// as it can.
    pub fn replace_all(&mut self, text: &str) {
        self.lines = split(text);
        self.caret = self.clamp(self.caret);
        self.anchor = None;
        self.undo.clear();
        self.redo.clear();
        self.edits.clear();
        self.changed_from = Some(0);
    }

    /// The edits since the last time.
    pub fn take_edits(&mut self) -> Vec<Replaced> {
        std::mem::take(&mut self.edits)
    }

    /// The first line that changed since the last time.
    pub fn take_changed_from(&mut self) -> Option<usize> {
        self.changed_from.take()
    }

    /// `place`, moved to the nearest one there is.
    pub fn clamp(&self, place: Place) -> Place {
        let line = place.line.min(self.lines.len() - 1);
        Place::new(line, place.column.min(self.len_of(line)))
    }

    fn len_of(&self, line: usize) -> usize {
        self.lines[line].chars().count()
    }

    pub fn selection(&self) -> Option<Range<Place>> {
        let anchor = self.anchor.filter(|anchor| *anchor != self.caret)?;
        Some(anchor.min(self.caret)..anchor.max(self.caret))
    }

    pub fn selected_text(&self) -> Option<String> {
        self.selection().map(|range| self.text_in(range))
    }

    fn text_in(&self, range: Range<Place>) -> String {
        let part = |line: usize, from: usize, to: Option<usize>| {
            let text = &self.lines[line];
            let end = to.map_or(text.len(), |to| text::byte_of(text, to));
            &text[text::byte_of(text, from)..end]
        };
        if range.start.line == range.end.line {
            return part(range.start.line, range.start.column, Some(range.end.column)).to_string();
        }
        let mut out = part(range.start.line, range.start.column, None).to_string();
        for line in &self.lines[range.start.line + 1..range.end.line] {
            out.push('\n');
            out.push_str(line);
        }
        out.push('\n');
        out.push_str(part(range.end.line, 0, Some(range.end.column)));
        out
    }

    /// Put the caret at `place`; what is between it and where it was is selected when
    /// `selecting`.
    pub fn move_to(&mut self, place: Place, selecting: bool) {
        self.anchor = match selecting {
            true => self.anchor.or(Some(self.caret)),
            false => None,
        };
        self.caret = self.clamp(place);
        self.kept_column = None;
        self.stop_typing();
    }

    pub fn select(&mut self, range: Range<Place>) {
        self.move_to(range.start, false);
        self.move_to(range.end, true);
    }

    pub fn select_all(&mut self) {
        self.select(Place::default()..self.end());
    }

    pub fn select_word(&mut self, at: Place) {
        let at = self.clamp(at);
        let word = text::word_at(&self.lines[at.line], at.column);
        self.select(Place::new(at.line, word.start)..Place::new(at.line, word.end));
    }

    pub fn select_line(&mut self, line: usize) {
        self.select(Place::new(line, 0)..self.after_line(line));
    }

    /// The start of the line after `line`, or the end of the text.
    fn after_line(&self, line: usize) -> Place {
        match line + 1 < self.lines.len() {
            true => Place::new(line + 1, 0),
            false => self.end(),
        }
    }

    fn end(&self) -> Place {
        let last = self.lines.len() - 1;
        Place::new(last, self.len_of(last))
    }

    pub fn go(&mut self, motion: Motion, selecting: bool) {
        if let (Motion::Left | Motion::Right, false, Some(range)) = (motion, selecting, self.selection()) {
            let to = match motion {
                Motion::Left => range.start,
                _ => range.end,
            };
            return self.move_to(to, false);
        }
        let kept = self.kept_column.unwrap_or_else(|| text::column_of(self.line(), self.caret.column));
        self.move_to(self.after(motion, kept), selecting);
        if let Motion::Rows(_) = motion {
            self.kept_column = Some(kept);
        }
    }

    /// Where `motion` leads from the caret, which keeps to column `kept` between lines.
    fn after(&self, motion: Motion, kept: usize) -> Place {
        let Place { line, column } = self.caret;
        match motion {
            Motion::Left | Motion::WordLeft if column == 0 => match line.checked_sub(1) {
                Some(before) => Place::new(before, self.len_of(before)),
                None => self.caret,
            },
            Motion::Right | Motion::WordRight if column == self.len_of(line) => match line + 1 < self.lines.len() {
                true => Place::new(line + 1, 0),
                false => self.caret,
            },
            Motion::Left => Place::new(line, column - 1),
            Motion::Right => Place::new(line, column + 1),
            Motion::WordLeft => Place::new(line, text::word_left(self.line(), column)),
            Motion::WordRight => Place::new(line, text::word_right(self.line(), column)),
            Motion::Rows(rows) => {
                let to = line as isize + rows;
                if to < 0 {
                    return Place::default();
                }
                if to as usize >= self.lines.len() {
                    return self.end();
                }
                Place::new(to as usize, text::char_at(&self.lines[to as usize], kept))
            }
            Motion::LineStart => {
                let indent = self.line().chars().take_while(|c| c.is_whitespace()).count();
                match column == indent {
                    true => Place::new(line, 0),
                    false => Place::new(line, indent),
                }
            }
            Motion::LineEnd => Place::new(line, self.len_of(line)),
            Motion::Start => Place::default(),
            Motion::End => self.end(),
        }
    }

    /// Characters typed from now on are undone apart from those before.
    fn stop_typing(&mut self) {
        if let Some(step) = self.undo.last_mut() {
            step.typed = false;
        }
    }

    /// Replace the text of `range` with `new`, without a step to undo it.
    fn splice(&mut self, range: Range<Place>, new: &str) -> Edit {
        let old = self.text_in(range.clone());
        let (first, last) = (&self.lines[range.start.line], &self.lines[range.end.line]);
        let (before, after) = (&first[..text::byte_of(first, range.start.column)], &last[text::byte_of(last, range.end.column)..]);
        let lines = split(&format!("{before}{new}{after}"));
        self.lines.splice(range.start.line..=range.end.line, lines);
        self.edits.push(Replaced { range: range.clone(), last_line: end_of(range.start, new).line });
        self.changed_from = Some(self.changed_from.map_or(range.start.line, |from| from.min(range.start.line)));
        Edit { start: range.start, old, new: new.to_string() }
    }

    /// Replace the text of each of `edits`, which lie after each other from the last to
    /// the first, as one step to undo.
    fn apply(&mut self, edits: Vec<(Range<Place>, String)>, typed: bool) {
        let (caret, anchor) = (self.caret, self.anchor);
        let mut done: Vec<Edit> = edits.into_iter().map(|(range, new)| self.splice(range, &new)).collect();
        self.redo.clear();
        match self.undo.last_mut() {
            Some(step) if typed && step.typed => step.edits.append(&mut done),
            _ => self.undo.push(Step { edits: done, caret, anchor, typed }),
        }
        self.kept_column = None;
    }

    /// Put `new` in place of `range`, with the caret after it.
    pub fn replace(&mut self, range: Range<Place>, new: &str) {
        self.replace_as(range, new, false);
    }

    fn replace_as(&mut self, range: Range<Place>, new: &str, typed: bool) {
        let end = end_of(range.start, new);
        self.apply(vec![(range, new.to_string())], typed);
        self.caret = end;
        self.anchor = None;
    }

    /// Put `new` at the caret, in place of what is selected.
    pub fn insert(&mut self, new: &str) {
        let new = new.replace("\r\n", "\n").replace('\r', "\n");
        self.replace(self.selection().unwrap_or(self.caret..self.caret), &new);
    }

    pub fn type_char(&mut self, c: char) {
        let typed = self.selection().is_none();
        self.replace_as(self.selection().unwrap_or(self.caret..self.caret), c.encode_utf8(&mut [0; 4]), typed);
    }

    /// Break the line, going on as far in as it is; a step further after an open bracket.
    pub fn break_line(&mut self) {
        let start = self.selection().map_or(self.caret, |range| range.start);
        let line = &self.lines[start.line];
        let before = &line[..text::byte_of(line, start.column)];
        let mut new: String = std::iter::once('\n').chain(before.chars().take_while(|c| c.is_whitespace())).collect();
        if before.trim_end().ends_with(['{', '(', '[']) {
            new.push_str(self.indent());
        }
        self.insert(&new);
    }

    /// What the file is indented with: tabs when a line of it starts with one.
    fn indent(&self) -> &'static str {
        match self.lines.iter().find(|line| line.starts_with([' ', '\t'])) {
            Some(line) if line.starts_with('\t') => "\t",
            _ => INDENT,
        }
    }

    /// Delete what is selected, or up to where `motion` leads.
    pub fn delete(&mut self, motion: Motion) {
        let range = self.selection().unwrap_or_else(|| {
            let to = self.after(motion, 0);
            self.caret.min(to)..self.caret.max(to)
        });
        if range.start != range.end {
            self.replace(range, "");
        }
    }

    /// Take the selection out, or the whole line without one.
    pub fn cut(&mut self) -> String {
        let range = self.selection().unwrap_or(Place::new(self.caret.line, 0)..self.after_line(self.caret.line));
        let text = self.text_in(range.clone());
        self.replace(range, "");
        text
    }

    /// Indent the lines selected, or go to the next step of the line.
    pub fn indent_more(&mut self) {
        let indent = self.indent();
        let Some(range) = self.selection().filter(|range| range.start.line != range.end.line) else {
            return self.insert(indent);
        };
        let edits = self.lines_of(range).rev().filter(|line| !self.lines[*line].is_empty()).map(|line| (Place::new(line, 0)..Place::new(line, 0), indent.to_string())).collect();
        self.shift_lines(edits, indent.chars().count() as isize);
    }

    /// Take a step of indentation from the lines selected, or the caret's.
    pub fn indent_less(&mut self) {
        let range = self.selection().unwrap_or(self.caret..self.caret);
        let edits = self.lines_of(range).rev().filter_map(|line| {
            let text = &self.lines[line];
            let columns = match text.starts_with('\t') {
                true => 1,
                false => text.chars().take(INDENT.len()).take_while(|c| *c == ' ').count(),
            };
            (columns > 0).then(|| (Place::new(line, 0)..Place::new(line, columns), String::new()))
        });
        let edits: Vec<_> = edits.collect();
        let shift = edits.last().map_or(0, |(range, _)| range.end.column);
        self.shift_lines(edits, -(shift as isize));
    }

    /// The lines `range` touches; not the last when it ends before its first character.
    fn lines_of(&self, range: Range<Place>) -> Range<usize> {
        let end = match range.end.column == 0 && range.end.line > range.start.line {
            true => range.end.line,
            false => range.end.line + 1,
        };
        range.start.line..end
    }

    /// Apply `edits` to the starts of lines, moving the caret and selection by `by` with them.
    fn shift_lines(&mut self, edits: Vec<(Range<Place>, String)>, by: isize) {
        if edits.is_empty() {
            return;
        }
        self.apply(edits, false);
        let shift = |place: Place| match place.column {
            0 => place,
            column => Place::new(place.line, column.saturating_add_signed(by)),
        };
        self.caret = self.clamp(shift(self.caret));
        self.anchor = self.anchor.map(|anchor| self.clamp(shift(anchor)));
    }

    /// Edit or move as `key` says, a page of it having `page` rows; `false` when it is no key
    /// of text. What Enter, Tab and the clipboard's keys do is the caller's.
    pub fn key(&mut self, key: KeyEvent, page: isize) -> bool {
        let held = |modifier: KeyModifiers| key.modifiers.contains(modifier);
        let (ctrl, shift) = (held(KeyModifiers::CONTROL), held(KeyModifiers::SHIFT));
        match key.code {
            KeyCode::Char('a') if ctrl => self.select_all(),
            KeyCode::Char('z') if ctrl && shift => drop(self.redo()),
            KeyCode::Char('y') if ctrl => drop(self.redo()),
            KeyCode::Char('z') if ctrl => drop(self.undo()),
            KeyCode::Char(c) if !ctrl && !held(KeyModifiers::ALT) => self.type_char(c),
            KeyCode::Backspace if ctrl => self.delete(Motion::WordLeft),
            KeyCode::Backspace => self.delete(Motion::Left),
            KeyCode::Delete if ctrl => self.delete(Motion::WordRight),
            KeyCode::Delete => self.delete(Motion::Right),
            KeyCode::Left if ctrl => self.go(Motion::WordLeft, shift),
            KeyCode::Right if ctrl => self.go(Motion::WordRight, shift),
            KeyCode::Left => self.go(Motion::Left, shift),
            KeyCode::Right => self.go(Motion::Right, shift),
            KeyCode::Up => self.go(Motion::Rows(-1), shift),
            KeyCode::Down => self.go(Motion::Rows(1), shift),
            KeyCode::PageUp => self.go(Motion::Rows(-page), shift),
            KeyCode::PageDown => self.go(Motion::Rows(page), shift),
            KeyCode::Home if ctrl => self.go(Motion::Start, shift),
            KeyCode::End if ctrl => self.go(Motion::End, shift),
            KeyCode::Home => self.go(Motion::LineStart, shift),
            KeyCode::End => self.go(Motion::LineEnd, shift),
            _ => return false,
        }
        true
    }

    /// Take back the last step; `false` when there is none.
    pub fn undo(&mut self) -> bool {
        let Some(step) = self.undo.pop() else {
            return false;
        };
        for edit in step.edits.iter().rev() {
            self.splice(edit.start..end_of(edit.start, &edit.new), &edit.old);
        }
        let (caret, anchor) = (std::mem::replace(&mut self.caret, step.caret), std::mem::replace(&mut self.anchor, step.anchor));
        self.redo.push(Step { edits: step.edits, caret, anchor, typed: false });
        self.kept_column = None;
        true
    }

    /// Do again what was undone last; `false` when there is nothing.
    pub fn redo(&mut self) -> bool {
        let Some(step) = self.redo.pop() else {
            return false;
        };
        for edit in &step.edits {
            self.splice(edit.start..end_of(edit.start, &edit.old), &edit.new);
        }
        let (caret, anchor) = (std::mem::replace(&mut self.caret, step.caret), std::mem::replace(&mut self.anchor, step.anchor));
        self.undo.push(Step { edits: step.edits, caret, anchor, typed: false });
        self.kept_column = None;
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn typed(text: &str, at: Place, typing: &str) -> Buffer {
        let mut buffer = Buffer::new(text);
        buffer.move_to(at, false);
        typing.chars().for_each(|c| buffer.type_char(c));
        buffer
    }

    #[test]
    fn typing_is_undone_together_and_done_again() {
        let mut buffer = typed("añb\ncd", Place::new(0, 2), "xy");
        assert_eq!((buffer.text().as_str(), buffer.caret()), ("añxyb\ncd", Place::new(0, 4)));
        assert!(buffer.undo());
        assert_eq!((buffer.text().as_str(), buffer.caret()), ("añb\ncd", Place::new(0, 2)));
        assert!(!buffer.undo());
        assert!(buffer.redo());
        assert_eq!((buffer.text().as_str(), buffer.caret()), ("añxyb\ncd", Place::new(0, 4)));
    }

    #[test]
    fn a_new_line_keeps_the_indentation() {
        let mut buffer = Buffer::new("fn a() {\n    b();\n}");
        buffer.move_to(Place::new(1, 8), false);
        buffer.break_line();
        buffer.move_to(Place::new(0, 8), false);
        buffer.break_line();
        assert_eq!(buffer.text(), "fn a() {\n    \n    b();\n    \n}");
        assert_eq!(buffer.caret(), Place::new(1, 4));
    }

    #[test]
    fn a_selection_over_lines_is_replaced_and_told_as_one_edit() {
        let mut buffer = Buffer::new("one\ntwo\nthree");
        buffer.select(Place::new(0, 1)..Place::new(2, 2));
        assert_eq!(buffer.selected_text().unwrap(), "ne\ntwo\nth");
        buffer.insert("X\nY");
        assert_eq!((buffer.text().as_str(), buffer.caret()), ("oX\nYree", Place::new(1, 1)));
        assert_eq!(buffer.take_edits(), [Replaced { range: Place::new(0, 1)..Place::new(2, 2), last_line: 1 }]);
        assert!(buffer.undo());
        assert_eq!(buffer.selected_text().unwrap(), "ne\ntwo\nth");
    }

    #[test]
    fn lines_selected_move_in_and_out() {
        let mut buffer = Buffer::new("a\n\n  b\nc");
        buffer.select(Place::new(0, 0)..Place::new(3, 0));
        buffer.indent_more();
        assert_eq!(buffer.text(), "  a\n\n    b\nc".replace("  a", "    a").replace("    b", "      b"));
        buffer.indent_less();
        assert_eq!(buffer.text(), "a\n\n  b\nc");
        assert!(buffer.undo() && buffer.undo());
        assert_eq!(buffer.text(), "a\n\n  b\nc");
    }

    #[test]
    fn the_caret_keeps_its_column_over_a_shorter_line() {
        let mut buffer = Buffer::new("a long line\nx\n\tanother");
        buffer.move_to(Place::new(0, 6), false);
        buffer.go(Motion::Rows(1), false);
        assert_eq!(buffer.caret(), Place::new(1, 1));
        buffer.go(Motion::Rows(1), false);
        assert_eq!(buffer.caret(), Place::new(2, 3));
        buffer.go(Motion::Rows(-9), true);
        assert_eq!(buffer.selected_text().unwrap(), "a long line\nx\n\tan");
    }
}
