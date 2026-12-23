//! Markdown as lines of styled text, for the preview of a file and the messages of a chat.

use pulldown_cmark::{Alignment, CodeBlockKind, Event, Options, Parser, Tag, TagEnd};
use ratatui::style::{Color, Modifier, Style};

use crate::highlight::{LineState, syntax_named};
use crate::text;
use crate::theme::{self, rgb};

/// A part of a line in one style.
pub type Span = (Style, String);
pub type Line = Vec<Span>;

const CODE: Color = rgb(0x8cb4d8);
const LINK: Color = rgb(0x6fa8dc);
/// The background of blocks of code.
const CODE_BACKGROUND: Color = rgb(0x252526);
/// The narrowest a table's column gets.
const MIN_COLUMN: usize = 4;

/// How many columns `line` takes.
pub fn width_of(line: &[Span]) -> usize {
    line.iter().map(|(_, part)| text::width(part)).sum()
}

/// `line` in lines of at most `columns` columns, broken between words where it can be.
pub fn wrap(line: &[Span], columns: usize) -> Vec<Line> {
    let columns = columns.max(1);
    let cells: Vec<(Style, char)> = line.iter().flat_map(|(style, part)| part.chars().map(|c| (*style, c))).collect();
    let (mut lines, mut start) = (Vec::new(), 0);
    while start < cells.len() {
        let (mut end, mut used, mut space) = (start, 0, None);
        while end < cells.len() {
            let width = text::char_width(cells[end].1, used);
            if used + width > columns && cells[end].1 != ' ' {
                break;
            }
            used += width;
            end += 1;
            if cells[end - 1].1 == ' ' {
                space = Some(end);
            }
        }
        if end < cells.len() {
            end = space.unwrap_or(end.max(start + 1));
        }
        lines.push(join(&cells[start..end]));
        start = end;
    }
    if lines.is_empty() {
        lines.push(Vec::new());
    }
    lines
}

/// The parts of `cells` that are in one style, without the spaces at the end.
fn join(cells: &[(Style, char)]) -> Line {
    let end = cells.iter().rposition(|(_, c)| *c != ' ').map_or(0, |last| last + 1);
    let mut line = Line::new();
    for (style, c) in &cells[..end] {
        match line.last_mut() {
            Some((last, part)) if last == style => part.push(*c),
            _ => line.push((*style, c.to_string())),
        }
    }
    line
}

/// `source` in lines of at most `columns` columns.
pub fn render(source: &str, columns: usize, base: Style) -> Vec<Line> {
    let options = Options::ENABLE_TABLES | Options::ENABLE_STRIKETHROUGH | Options::ENABLE_TASKLISTS;
    let mut writer = Writer { columns, base, lines: Vec::new(), inline: Vec::new(), styles: vec![base], indents: Vec::new(), lists: Vec::new(), code: None, table: None, link: None };
    for event in Parser::new_ext(source, options) {
        writer.take(event);
    }
    while writer.lines.last().is_some_and(Vec::is_empty) {
        writer.lines.pop();
    }
    writer.lines
}

/// What every line of a block starts with: its first line, and the others.
struct Indent {
    first: Option<Span>,
    rest: Span,
}

struct Table {
    alignments: Vec<Alignment>,
    rows: Vec<Vec<Line>>,
}

struct Writer {
    columns: usize,
    base: Style,
    lines: Vec<Line>,
    /// The text of the paragraph, heading or cell being read.
    inline: Line,
    /// The styles open, the one in use last.
    styles: Vec<Style>,
    indents: Vec<Indent>,
    /// The next number of each list open; `None` for bullets.
    lists: Vec<Option<u64>>,
    /// The language and text of the block of code being read.
    code: Option<(String, String)>,
    table: Option<Table>,
    /// Where the link being read goes, and its text so far starts.
    link: Option<(String, usize)>,
}

impl Writer {
    fn style(&self) -> Style {
        self.styles.last().copied().unwrap_or(self.base)
    }

    fn open(&mut self, change: impl FnOnce(Style) -> Style) {
        self.styles.push(change(self.style()));
    }

    fn add(&mut self, style: Style, part: impl Into<String>) {
        self.inline.push((style, part.into()));
    }

    /// The columns left beside what the lines start with.
    fn room(&self) -> usize {
        let indent: usize = self.indents.iter().map(|indent| text::width(&indent.rest.1)).sum();
        self.columns.saturating_sub(indent).max(8)
    }

    /// Add `line` after what the blocks it is in start their lines with.
    fn push(&mut self, line: Line) {
        let mut out: Line = self.indents.iter_mut().map(|indent| indent.first.take().unwrap_or_else(|| indent.rest.clone())).collect();
        out.extend(line);
        self.lines.push(out);
    }

    /// Add the paragraph read, if any.
    fn flush(&mut self) {
        if self.inline.is_empty() {
            return;
        }
        let inline = std::mem::take(&mut self.inline);
        for part in inline.split(|(_, part)| part == "\n") {
            for line in wrap(part, self.room()) {
                self.push(line);
            }
        }
    }

    /// An empty line between two blocks.
    fn gap(&mut self) {
        let is_first = self.indents.iter().any(|indent| indent.first.is_some());
        if !is_first && self.lines.last().is_some_and(|line| !line.is_empty()) && self.lists.is_empty() {
            self.lines.push(Vec::new());
        }
    }

    fn take(&mut self, event: Event) {
        match event {
            Event::Start(tag) => self.start(tag),
            Event::End(tag) => self.end(tag),
            Event::Text(part) | Event::Html(part) | Event::InlineHtml(part) => match &mut self.code {
                Some((_, code)) => code.push_str(&part),
                None => self.add(self.style(), part.trim_end_matches('\n')),
            },
            Event::Code(part) => self.add(self.style().fg(CODE), part.to_string()),
            Event::SoftBreak => self.add(self.style(), " "),
            Event::HardBreak => self.add(self.style(), "\n"),
            Event::Rule => {
                self.gap();
                self.push(vec![(Style::new().fg(theme::BORDER), "─".repeat(self.room()))]);
            }
            Event::TaskListMarker(done) => {
                let mark = match done {
                    true => "☑ ",
                    false => "☐ ",
                };
                self.add(self.style(), mark);
            }
            Event::FootnoteReference(_) | Event::InlineMath(_) | Event::DisplayMath(_) => {}
        }
    }

    fn start(&mut self, tag: Tag) {
        match tag {
            Tag::Paragraph => self.gap(),
            Tag::Heading { .. } => {
                self.gap();
                self.open(|style| style.fg(theme::BRIGHT).add_modifier(Modifier::BOLD));
            }
            Tag::BlockQuote(_) => {
                self.gap();
                self.indents.push(Indent { first: None, rest: (Style::new().fg(theme::BORDER), "▎ ".into()) });
                self.open(|style| style.fg(theme::MUTED));
            }
            Tag::CodeBlock(kind) => {
                self.flush();
                self.gap();
                let language = match kind {
                    CodeBlockKind::Fenced(info) => info.split([' ', ',']).next().unwrap_or_default().to_string(),
                    CodeBlockKind::Indented => String::new(),
                };
                self.code = Some((language, String::new()));
            }
            Tag::List(first) => {
                self.flush();
                self.gap();
                self.lists.push(first);
            }
            Tag::Item => {
                let mark = match self.lists.last_mut() {
                    Some(Some(number)) => {
                        *number += 1;
                        format!("{}. ", *number - 1)
                    }
                    _ => "• ".into(),
                };
                let rest = (self.base, " ".repeat(text::width(&mark)));
                self.indents.push(Indent { first: Some((Style::new().fg(theme::MUTED), mark)), rest });
            }
            Tag::Table(alignments) => {
                self.gap();
                self.table = Some(Table { alignments, rows: Vec::new() });
            }
            Tag::TableHead | Tag::TableRow => {
                if let Some(table) = &mut self.table {
                    table.rows.push(Vec::new());
                }
            }
            Tag::Emphasis => self.open(|style| style.add_modifier(Modifier::ITALIC)),
            Tag::Strong => self.open(|style| style.add_modifier(Modifier::BOLD)),
            Tag::Strikethrough => self.open(|style| style.add_modifier(Modifier::CROSSED_OUT)),
            Tag::Link { dest_url, .. } | Tag::Image { dest_url, .. } => {
                self.link = Some((dest_url.to_string(), self.inline.len()));
                self.open(|style| style.fg(LINK).add_modifier(Modifier::UNDERLINED));
            }
            _ => {}
        }
    }

    fn end(&mut self, tag: TagEnd) {
        match tag {
            TagEnd::Paragraph | TagEnd::HtmlBlock => self.flush(),
            TagEnd::Heading(_) => {
                self.flush();
                self.styles.pop();
            }
            TagEnd::BlockQuote(_) => {
                self.flush();
                self.indents.pop();
                self.styles.pop();
            }
            TagEnd::CodeBlock => {
                if let Some((language, code)) = self.code.take() {
                    self.push_code(&language, &code);
                }
            }
            TagEnd::List(_) => {
                self.lists.pop();
            }
            TagEnd::Item => {
                self.flush();
                // An item with nothing in it still shows its mark.
                if self.indents.last().is_some_and(|indent| indent.first.is_some()) {
                    self.push(Vec::new());
                }
                self.indents.pop();
            }
            TagEnd::TableCell => {
                let cell = std::mem::take(&mut self.inline);
                if let Some(row) = self.table.as_mut().and_then(|table| table.rows.last_mut()) {
                    row.push(cell);
                }
            }
            TagEnd::Table => {
                if let Some(table) = self.table.take() {
                    self.push_table(&table);
                }
            }
            TagEnd::Emphasis | TagEnd::Strong | TagEnd::Strikethrough => {
                self.styles.pop();
            }
            TagEnd::Link | TagEnd::Image => self.end_link(),
            _ => {}
        }
    }

    /// Say where the link read goes, unless its text does: a terminal shows no tooltip.
    fn end_link(&mut self) {
        self.styles.pop();
        let Some((url, from)) = self.link.take() else {
            return;
        };
        let shown: String = self.inline[from.min(self.inline.len())..].iter().map(|(_, part)| part.as_str()).collect();
        if url.starts_with("http") && shown != url {
            self.add(Style::new().fg(theme::MUTED), format!(" ({url})"));
        }
    }

    fn push_code(&mut self, language: &str, code: &str) {
        let columns = self.room();
        let mut state = LineState::start(syntax_named(language));
        for line in code.trim_end_matches('\n').split('\n') {
            let (mut spans, mut byte) = (Line::new(), 0);
            let line = line.replace('\t', "    ");
            for (style, len) in state.parts(&line) {
                spans.push((style.bg(CODE_BACKGROUND), line[byte..byte + len].to_string()));
                byte += len;
            }
            for part in wrap(&spans, columns.saturating_sub(2)) {
                let background = Style::new().bg(CODE_BACKGROUND);
                let after = columns.saturating_sub(width_of(&part) + 1);
                let mut out = vec![(background, " ".to_string())];
                out.extend(part);
                out.push((background, " ".repeat(after)));
                self.push(out);
            }
        }
    }

    /// Add `table`, its widest columns narrowed until it fits.
    fn push_table(&mut self, table: &Table) {
        let count = table.rows.iter().map(Vec::len).max().unwrap_or_default();
        let mut widths: Vec<usize> = (0..count).map(|ix| table.rows.iter().filter_map(|row| row.get(ix)).map(|cell| width_of(cell)).max().unwrap_or_default().max(1)).collect();
        let room = self.room().saturating_sub(3 * count.saturating_sub(1));
        while widths.iter().sum::<usize>() > room {
            let Some(widest) = widths.iter_mut().max().filter(|width| **width > MIN_COLUMN) else {
                break;
            };
            *widest -= 1;
        }
        let border = Style::new().fg(theme::BORDER);
        for (ix, row) in table.rows.iter().enumerate() {
            let cells: Vec<Vec<Line>> = widths.iter().enumerate().map(|(ix, width)| wrap(row.get(ix).map_or(&[], Vec::as_slice), *width)).collect();
            for line in 0..cells.iter().map(Vec::len).max().unwrap_or_default() {
                let mut out = Line::new();
                for (column, cell) in cells.iter().enumerate() {
                    if column > 0 {
                        out.push((border, " │ ".into()));
                    }
                    let part = cell.get(line).cloned().unwrap_or_default();
                    let spare = widths[column].saturating_sub(width_of(&part));
                    let before = match table.alignments.get(column) {
                        Some(Alignment::Right) => spare,
                        Some(Alignment::Center) => spare / 2,
                        _ => 0,
                    };
                    out.push((self.base, " ".repeat(before)));
                    out.extend(part.into_iter().map(|(style, part)| match ix {
                        0 => (style.add_modifier(Modifier::BOLD), part),
                        _ => (style, part),
                    }));
                    out.push((self.base, " ".repeat(spare - before)));
                }
                self.push(out);
            }
            if ix == 0 {
                let rule: Vec<String> = widths.iter().map(|width| "─".repeat(*width)).collect();
                self.push(vec![(border, rule.join("─┼─"))]);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn lines(source: &str, columns: usize) -> Vec<String> {
        render(source, columns, Style::new()).iter().map(|line| line.iter().map(|(_, part)| part.as_str()).collect::<String>().trim_end().to_string()).collect()
    }

    #[test]
    fn paragraphs_wrap_and_blocks_stand_apart() {
        assert_eq!(lines("# Title\none two\nthree **four**\n\nend", 9), ["Title", "", "one two", "three", "four", "", "end"]);
    }

    #[test]
    fn lists_hang_under_their_marks() {
        assert_eq!(lines("3. one two\n   - in\n4. b\n\nafter", 10), ["3. one two", "   • in", "4. b", "", "after"]);
        assert_eq!(lines("- one two three\n- [x] done", 9), ["• one two", "  three", "• ☑ done"]);
    }

    #[test]
    fn code_keeps_its_lines_and_quotes_their_bar() {
        assert_eq!(lines("a\n```rust\nfn a() {\n\n}\n```\n> q", 20), ["a", "", " fn a() {", "", " }", "", "▎ q"]);
    }

    #[test]
    fn a_table_too_wide_wraps_its_cells() {
        assert_eq!(lines("|a|long|\n|-|-:|\n|1|two three|", 11), ["a │    long", "──┼────────", "1 │     two", "  │   three"]);
    }

    #[test]
    fn a_link_says_where_it_goes() {
        assert_eq!(lines("[docs](https://a.b) <https://c.d>", 60), ["docs (https://a.b) https://c.d"]);
    }
}
