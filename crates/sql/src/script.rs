//! Splitting a script into what runs at once: PostgreSQL runs one statement at a time,
//! SQL Server one batch at a time (the text between `GO` lines). Ctrl+Enter runs the
//! statement under the caret, which for both ends at a `;`. Quotes, quoted names and
//! comments are skipped, so a `;` or a `GO` inside them splits nothing.

use std::ops::Range;

use crate::dialect::Dialect;

/// The statements PostgreSQL runs one by one, or the batches SQL Server does, as ranges of
/// `text`, without the blanks around them; pieces holding only comments are left out.
pub fn units(text: &str, dialect: Dialect) -> Vec<Range<usize>> {
    let ends = match dialect {
        Dialect::Postgres => Scanner::new(text, dialect).boundaries(true, false),
        Dialect::SqlServer => Scanner::new(text, dialect).boundaries(false, true),
    };
    pieces(text, dialect, &ends)
}

/// Every statement, split at each `;` (and, for SQL Server, at each `GO` line).
pub fn statements(text: &str, dialect: Dialect) -> Vec<Range<usize>> {
    let ends = Scanner::new(text, dialect).boundaries(true, dialect == Dialect::SqlServer);
    pieces(text, dialect, &ends)
}

/// The statement the caret at byte `offset` is in, or the one it just left: a caret past a
/// statement's `;`, on the same line or the blank lines after it, still means that one.
pub fn statement_at(text: &str, dialect: Dialect, offset: usize) -> Option<Range<usize>> {
    let all = statements(text, dialect);
    if let Some(inside) = all.iter().find(|range| range.start <= offset && offset <= range.end) {
        return Some(inside.clone());
    }
    let before = all.iter().rev().find(|range| range.end <= offset);
    let after = all.iter().find(|range| range.start >= offset);
    match (before, after) {
        (Some(before), Some(after)) => {
            let gap_before = &text[before.end..offset];
            if gap_before.contains("\n\n") || gap_before.contains("\r\n\r\n") {
                Some(after.clone())
            } else {
                Some(before.clone())
            }
        }
        (Some(only), None) | (None, Some(only)) => Some(only.clone()),
        (None, None) => None,
    }
}

/// The ranges between `ends`, trimmed, keeping those with more than comments.
fn pieces(text: &str, dialect: Dialect, ends: &[Boundary]) -> Vec<Range<usize>> {
    let mut ranges = Vec::new();
    let mut start = 0;
    for boundary in ends.iter().copied().chain(std::iter::once(Boundary { at: text.len(), resume: text.len() })) {
        let range = trim(text, start..boundary.at);
        if Scanner::new(&text[range.clone()], dialect).has_code() {
            ranges.push(range);
        }
        start = boundary.resume;
    }
    ranges
}

fn trim(text: &str, range: Range<usize>) -> Range<usize> {
    let piece = &text[range.clone()];
    let start = range.start + (piece.len() - piece.trim_start().len());
    let end = range.end - (piece.len() - piece.trim_end().len());
    if start > end {
        return range.start..range.start;
    }
    start..end
}

/// Where a piece ends (`at`, the `;` itself kept with it) and where the next begins.
#[derive(Clone, Copy, Debug)]
struct Boundary {
    at: usize,
    resume: usize,
}

/// Walks a script, skipping what is quoted or commented.
struct Scanner<'a> {
    text: &'a str,
    bytes: &'a [u8],
    dialect: Dialect,
}

impl<'a> Scanner<'a> {
    fn new(text: &'a str, dialect: Dialect) -> Self {
        Self { text, bytes: text.as_bytes(), dialect }
    }

    /// Where pieces end: at each `;` when `semicolons`, at each `GO` line when `go_lines`.
    fn boundaries(&self, semicolons: bool, go_lines: bool) -> Vec<Boundary> {
        let mut ends = Vec::new();
        let mut at = 0;
        let mut line_start = true;
        while at < self.bytes.len() {
            if go_lines
                && line_start
                && let Some(next_line) = self.go_line(at)
            {
                ends.push(Boundary { at, resume: next_line });
                at = next_line;
                continue;
            }
            let byte = self.bytes[at];
            if byte == b';' && semicolons {
                ends.push(Boundary { at: at + 1, resume: at + 1 });
                at += 1;
                line_start = false;
                continue;
            }
            let next = self.skip(at);
            line_start = byte == b'\n' || (line_start && next == at + 1 && (byte == b' ' || byte == b'\t' || byte == b'\r'));
            at = next;
        }
        ends
    }

    /// Whether anything but blanks and comments is there.
    fn has_code(&self) -> bool {
        let mut at = 0;
        while at < self.bytes.len() {
            let byte = self.bytes[at];
            let next = self.skip(at);
            let comment = self.starts_with(at, "--") || self.starts_with(at, "/*");
            if !comment && !byte.is_ascii_whitespace() && byte != b';' {
                return true;
            }
            at = next;
        }
        false
    }

    /// The end of the token starting at `at`: past a whole quote, quoted name or comment,
    /// else past one character.
    fn skip(&self, at: usize) -> usize {
        let byte = self.bytes[at];
        if self.starts_with(at, "--") {
            return self.text[at..].find('\n').map_or(self.bytes.len(), |end| at + end);
        }
        if self.starts_with(at, "/*") {
            return self.block_comment_end(at);
        }
        match (self.dialect, byte) {
            (_, b'\'') => self.quoted_end(at, b'\'', self.backslash_escapes(at)),
            (_, b'"') => self.quoted_end(at, b'"', false),
            (Dialect::SqlServer, b'[') => self.quoted_end(at, b']', false),
            (Dialect::Postgres, b'$') => self.dollar_quoted_end(at).unwrap_or(at + 1),
            _ => at + self.text[at..].chars().next().map_or(1, char::len_utf8),
        }
    }

    fn starts_with(&self, at: usize, prefix: &str) -> bool {
        self.bytes[at..].starts_with(prefix.as_bytes())
    }

    /// PostgreSQL's `E'...'` strings take backslash escapes.
    fn backslash_escapes(&self, quote: usize) -> bool {
        self.dialect == Dialect::Postgres
            && quote > 0
            && matches!(self.bytes[quote - 1], b'E' | b'e')
            && (quote == 1 || !(self.bytes[quote - 2].is_ascii_alphanumeric() || self.bytes[quote - 2] == b'_'))
    }

    /// Past the closing `close` of a quote opened at `at`; a doubled `close` is one inside it.
    fn quoted_end(&self, at: usize, close: u8, backslashes: bool) -> usize {
        let mut index = at + 1;
        while index < self.bytes.len() {
            let byte = self.bytes[index];
            if backslashes && byte == b'\\' {
                index += 2;
                continue;
            }
            if byte == close {
                if self.bytes.get(index + 1) == Some(&close) {
                    index += 2;
                    continue;
                }
                return index + 1;
            }
            index += 1;
        }
        self.bytes.len()
    }

    /// Past a `/* */` comment; PostgreSQL's and SQL Server's both nest.
    fn block_comment_end(&self, at: usize) -> usize {
        let mut depth = 0;
        let mut index = at;
        while index < self.bytes.len() {
            if self.starts_with(index, "/*") {
                depth += 1;
                index += 2;
                continue;
            }
            if self.starts_with(index, "*/") {
                depth -= 1;
                index += 2;
                if depth == 0 {
                    return index;
                }
                continue;
            }
            index += 1;
        }
        self.bytes.len()
    }

    /// Past a `$tag$ ... $tag$` string, when one starts at `at`.
    fn dollar_quoted_end(&self, at: usize) -> Option<usize> {
        if at > 0 && (self.bytes[at - 1].is_ascii_alphanumeric() || self.bytes[at - 1] == b'_') {
            return None;
        }
        let tag_length = self.bytes[at + 1..].iter().position(|&b| b == b'$')?;
        let tag = &self.text[at..at + tag_length + 2];
        let valid = tag[1..tag.len() - 1].bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_') && !tag[1..].starts_with(|c: char| c.is_ascii_digit());
        if !valid {
            return None;
        }
        let body = at + tag.len();
        Some(self.text[body..].find(tag).map_or(self.bytes.len(), |end| body + end + tag.len()))
    }

    /// When the line starting at `at` is a `GO` (optionally with a count, and a comment),
    /// where the next line starts.
    fn go_line(&self, at: usize) -> Option<usize> {
        let line_end = self.text[at..].find('\n').map_or(self.bytes.len(), |end| at + end);
        let line = self.text[at..line_end].trim();
        let line = line.split("--").next().unwrap_or_default().trim();
        let mut words = line.split_whitespace();
        let first = words.next()?;
        let count_ok = words.next().is_none_or(|count| count.bytes().all(|b| b.is_ascii_digit()));
        if first.eq_ignore_ascii_case("go") && count_ok && words.next().is_none() {
            return Some((line_end + 1).min(self.bytes.len()));
        }
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn texts(text: &str, ranges: Vec<Range<usize>>) -> Vec<&str> {
        ranges.into_iter().map(|range| &text[range]).collect()
    }

    #[test]
    fn postgres_runs_statement_by_statement() {
        let script = "SELECT 1;\n  -- a comment; not a split\nSELECT ';' AS a, \"x;y\";\n\n/* only; a comment */\n";
        assert_eq!(texts(script, units(script, Dialect::Postgres)), ["SELECT 1;", "-- a comment; not a split\nSELECT ';' AS a, \"x;y\";"]);
    }

    #[test]
    fn dollar_quotes_and_escapes_hide_semicolons() {
        let script = "CREATE FUNCTION f() RETURNS int AS $body$ BEGIN RETURN 1; END $body$ LANGUAGE plpgsql;\nSELECT E'it\\'s; ok', $$a;b$$;";
        assert_eq!(texts(script, units(script, Dialect::Postgres)).len(), 2);
    }

    #[test]
    fn sql_server_runs_batches_between_go_lines() {
        let script = "CREATE TABLE t (a int);\nINSERT t VALUES (1)\nGO\nSELECT [go;] FROM t; -- GO\n  go 2  \nPRINT 'GO'";
        assert_eq!(
            texts(script, units(script, Dialect::SqlServer)),
            ["CREATE TABLE t (a int);\nINSERT t VALUES (1)", "SELECT [go;] FROM t; -- GO", "PRINT 'GO'"]
        );
    }

    #[test]
    fn the_caret_picks_its_statement() {
        let script = "SELECT 1;  \nSELECT 2\n  FROM t;\n\n\nSELECT 3;";
        let at = |needle: &str| script.find(needle).unwrap();
        assert_eq!(&script[statement_at(script, Dialect::Postgres, at("FROM")).unwrap()], "SELECT 2\n  FROM t;");
        assert_eq!(&script[statement_at(script, Dialect::Postgres, at("SELECT 2") - 2).unwrap()], "SELECT 1;");
        assert_eq!(&script[statement_at(script, Dialect::Postgres, at("SELECT 3") - 1).unwrap()], "SELECT 3;");
        assert_eq!(statement_at("  -- nothing", Dialect::Postgres, 3), None);
    }

    #[test]
    fn ctrl_enter_splits_sql_server_at_semicolons_too() {
        let script = "SELECT 1; SELECT 2\nGO\nSELECT 3";
        assert_eq!(texts(script, statements(script, Dialect::SqlServer)), ["SELECT 1;", "SELECT 2", "SELECT 3"]);
    }
}
