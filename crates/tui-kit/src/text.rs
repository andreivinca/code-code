//! Text as cells of the terminal: how wide it is, where it is cut.

use unicode_width::{UnicodeWidthChar as _, UnicodeWidthStr as _};

/// The columns between two tab stops.
const TAB: usize = 4;

/// How many columns `text` takes.
pub fn width(text: &str) -> usize {
    text.width()
}

/// How many columns `c` takes at column `at`: a tab reaches to the next stop, and a control
/// character takes none.
pub fn char_width(c: char, at: usize) -> usize {
    match c {
        '\t' => TAB - at % TAB,
        c => c.width().unwrap_or(0),
    }
}

/// `text` in at most `columns` columns, with "…" where it was cut.
pub fn fit(text: &str, columns: usize) -> String {
    if width(text) <= columns {
        return text.to_string();
    }
    let mut out = String::new();
    let mut used = 0;
    for c in text.chars() {
        let next = char_width(c, used);
        if used + next + 1 > columns {
            break;
        }
        used += next;
        out.push(c);
    }
    if columns > 0 {
        out.push('…');
    }
    out
}

/// `text` in lines of at most `columns` columns, broken between words where it can be.
pub fn wrap(text: &str, columns: usize) -> Vec<String> {
    let columns = columns.max(1);
    let mut lines = Vec::new();
    for paragraph in text.lines() {
        let mut line = String::new();
        let mut used = 0;
        for word in paragraph.split_inclusive(' ') {
            if used > 0 && used + width(word.trim_end()) > columns {
                lines.push(std::mem::take(&mut line));
                used = 0;
            }
            for c in word.chars() {
                let next = char_width(c, used);
                if used + next > columns {
                    if c == ' ' {
                        continue;
                    }
                    lines.push(std::mem::take(&mut line));
                    used = 0;
                }
                line.push(c);
                used += next;
            }
        }
        lines.push(line);
    }
    lines
}

/// The column character `ix` of `line` starts at.
pub fn column_of(line: &str, ix: usize) -> usize {
    line.chars().take(ix).fold(0, |at, c| at + char_width(c, at))
}

/// The column byte `byte` of `line` is drawn at.
pub fn width_to(line: &str, byte: usize) -> usize {
    line[..byte].chars().fold(0, |at, c| at + char_width(c, at))
}

/// The character of `line` drawn at `column`, or how many it has when it ends before.
pub fn char_at(line: &str, column: usize) -> usize {
    let mut at = 0;
    for (ix, c) in line.chars().enumerate() {
        at += char_width(c, at);
        if at > column {
            return ix;
        }
    }
    line.chars().count()
}

/// The byte character `ix` of `line` starts at; its end when it has fewer.
pub fn byte_of(line: &str, ix: usize) -> usize {
    line.char_indices().nth(ix).map_or(line.len(), |(byte, _)| byte)
}

/// What a character is to the moves and selections that go by words.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Class {
    Space,
    Word,
    Mark,
}

fn class_of(c: char) -> Class {
    match c {
        c if c.is_whitespace() => Class::Space,
        c if c.is_alphanumeric() || c == '_' => Class::Word,
        _ => Class::Mark,
    }
}

/// Where the word before character `ix` of `line` starts.
pub fn word_left(line: &str, ix: usize) -> usize {
    let before: Vec<char> = line.chars().take(ix).collect();
    let word_end = before.iter().rposition(|c| class_of(*c) != Class::Space).map_or(0, |last| last + 1);
    let Some(class) = word_end.checked_sub(1).map(|last| class_of(before[last])) else {
        return 0;
    };
    before[..word_end].iter().rposition(|c| class_of(*c) != class).map_or(0, |last| last + 1)
}

/// Where the word after character `ix` of `line` starts.
pub fn word_right(line: &str, ix: usize) -> usize {
    let after: Vec<char> = line.chars().skip(ix).collect();
    let Some(class) = after.first().map(|c| class_of(*c)) else {
        return ix;
    };
    let word = after.iter().take_while(|c| class_of(**c) == class).count();
    ix + word + after[word..].iter().take_while(|c| class_of(**c) == Class::Space).count()
}

/// The characters of the word at character `ix` of `line`.
pub fn word_at(line: &str, ix: usize) -> std::ops::Range<usize> {
    let chars: Vec<char> = line.chars().collect();
    let Some(class) = chars.get(ix).or(chars.last()).map(|c| class_of(*c)) else {
        return 0..0;
    };
    let ix = ix.min(chars.len() - 1);
    let start = chars[..ix].iter().rposition(|c| class_of(*c) != class).map_or(0, |last| last + 1);
    let end = chars[ix..].iter().position(|c| class_of(*c) != class).map_or(chars.len(), |first| ix + first);
    start..end
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cut_text_says_so_and_wide_characters_are_not_halved() {
        assert_eq!(fit("Projects", 8), "Projects");
        assert_eq!(fit("Projects", 5), "Proj…");
        assert_eq!(fit("日本語", 4), "日…");
        assert_eq!(fit("x", 0), "");
    }

    #[test]
    fn lines_break_between_words_and_inside_those_too_long() {
        assert_eq!(wrap("one two three", 8), ["one two ", "three"]);
        assert_eq!(wrap("a abcdefghij\n\nb", 4), ["a ", "abcd", "efgh", "ij", "", "b"]);
    }

    #[test]
    fn tabs_reach_their_stops() {
        assert_eq!(column_of("a\tb", 2), 4);
        assert_eq!((char_at("a\tb", 3), char_at("a\tb", 4), char_at("a\tb", 40)), (1, 2, 3));
    }

    #[test]
    fn words_end_where_their_kind_of_character_does() {
        let line = "let  name = f(x);";
        assert_eq!((word_right(line, 0), word_right(line, 5), word_right(line, 12)), (5, 10, 13));
        assert_eq!((word_left(line, 9), word_left(line, 5), word_left(line, 0)), (5, 0, 0));
        assert_eq!((word_at(line, 6), word_at(line, 99), word_at("", 0)), (5..9, 15..17, 0..0));
    }
}
