//! What a command printed without the colors it printed it in, which some tools write also
//! when nobody can see them.

use std::borrow::Cow;

const ESCAPE: char = '\u{1b}';

/// `text` without its terminal escape sequences.
pub(super) fn plain_text(text: &str) -> Cow<'_, str> {
    if !text.contains(ESCAPE) {
        return Cow::Borrowed(text);
    }
    let mut plain = String::with_capacity(text.len());
    let mut chars = text.chars();
    while let Some(c) = chars.next() {
        if c != ESCAPE {
            plain.push(c);
            continue;
        }
        // A color or a movement ends at its first letter; a title or a link at a bell, or
        // at an escape and the `\` after it.
        match chars.next() {
            Some('[') => {
                chars.by_ref().find(|c| matches!(c, '@'..='~'));
            }
            Some(']') => {
                let end = chars.by_ref().find(|c| matches!(c, '\u{7}' | '\u{1b}'));
                if end == Some(ESCAPE) {
                    chars.next();
                }
            }
            _ => {}
        }
    }
    Cow::Owned(plain)
}

#[cfg(test)]
mod tests {
    use super::plain_text;

    #[test]
    fn colors_and_links_leave_only_their_text() {
        assert_eq!(plain_text(" \u{1b}[32m✓\u{1b}[39m adds\u{1b}[2m > \u{1b}[22mone"), " ✓ adds > one");
        assert_eq!(plain_text("\u{1b}]8;;https://x.test\u{1b}\\link\u{1b}]8;;\u{7} end"), "link end");
        assert_eq!(plain_text("plain\n"), "plain\n");
    }
}
