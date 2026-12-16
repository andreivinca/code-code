//! Changes of a document's text as they travel: the part of the old text that was
//! replaced and what replaced it, instead of the whole text after each key.

use serde::{Deserialize, Serialize};

/// Bytes `start..end` of a text replaced by `insert`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct TextDelta {
    pub start: usize,
    pub end: usize,
    pub insert: String,
}

impl TextDelta {
    /// The change that makes `old` into `new`: what lies between their common start and end.
    pub fn between(old: &str, new: &str) -> Self {
        let mut start = old.bytes().zip(new.bytes()).take_while(|(a, b)| a == b).count();
        while !old.is_char_boundary(start) || !new.is_char_boundary(start) {
            start -= 1;
        }
        let longest_suffix = old.len().min(new.len()) - start;
        let mut suffix = old.bytes().rev().zip(new.bytes().rev()).take(longest_suffix).take_while(|(a, b)| a == b).count();
        while !old.is_char_boundary(old.len() - suffix) || !new.is_char_boundary(new.len() - suffix) {
            suffix -= 1;
        }
        Self { start, end: old.len() - suffix, insert: new[start..new.len() - suffix].to_string() }
    }

    /// Make the change to `text`; fails when it does not fit it.
    pub fn apply(&self, text: &mut String) -> anyhow::Result<()> {
        let fits = self.start <= self.end && self.end <= text.len() && text.is_char_boundary(self.start) && text.is_char_boundary(self.end);
        anyhow::ensure!(fits, "The change does not fit the text");
        text.replace_range(self.start..self.end, &self.insert);
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::TextDelta;

    fn round_trip(old: &str, new: &str) -> TextDelta {
        let delta = TextDelta::between(old, new);
        let mut text = old.to_string();
        delta.apply(&mut text).unwrap();
        assert_eq!(text, new);
        delta
    }

    #[test]
    fn a_typed_character_is_all_that_travels() {
        let delta = round_trip("fn main() {}", "fn main() { }");
        assert_eq!(delta, TextDelta { start: 11, end: 11, insert: " ".into() });
    }

    #[test]
    fn deletions_and_replacements_round_trip() {
        round_trip("hello world", "hello");
        round_trip("hello", "");
        round_trip("", "hello");
        round_trip("aaaa", "aa");
        round_trip("same", "same");
    }

    #[test]
    fn changes_keep_to_whole_characters() {
        round_trip("caffé", "caffè");
        round_trip("ééé", "éé");
        round_trip("a€b", "a£b");
    }

    #[test]
    fn a_change_that_does_not_fit_fails() {
        let mut text = "short".to_string();
        assert!(TextDelta { start: 2, end: 9, insert: String::new() }.apply(&mut text).is_err());
        let mut text = "é".to_string();
        assert!(TextDelta { start: 1, end: 1, insert: "x".into() }.apply(&mut text).is_err());
    }
}
