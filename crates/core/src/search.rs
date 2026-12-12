//! Searching the files of a project for text: a literal, a whole word or a
//! regular expression, line by line, with a preview of each matching line.

use std::ops::Range;
use std::path::{Path, PathBuf};

use regex::{Regex, RegexBuilder};
use serde::{Deserialize, Serialize};

use crate::paths;

/// Stop collecting after this many matches; past it the list is no help anyway.
const MAX_MATCHES: usize = 5000;
/// Skip files larger than this (generated or minified, rarely what you look for).
const MAX_FILE_BYTES: u64 = 4 * 1024 * 1024;
/// Characters of context kept before a match in its preview line.
const PREVIEW_LEAD: usize = 40;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct SearchOptions {
    pub match_case: bool,
    pub whole_word: bool,
    pub regex: bool,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct LineMatch {
    pub line: usize,
    pub column: usize,
    /// The line, trimmed around the match, and the match's byte range in it.
    pub preview: String,
    pub range: Range<usize>,
}

#[derive(Debug, Serialize, Deserialize)]
pub struct FileMatches {
    pub path: PathBuf,
    pub name: String,
    pub dir: String,
    pub matches: Vec<LineMatch>,
}

pub fn build_regex(query: &str, options: SearchOptions) -> Result<Regex, String> {
    let mut pattern = if options.regex {
        query.to_string()
    } else {
        regex::escape(query)
    };
    if options.whole_word {
        pattern = format!(r"\b(?:{pattern})\b");
    }
    RegexBuilder::new(&pattern)
        .case_insensitive(!options.match_case)
        .build()
        .map_err(|e| e.to_string().lines().last().unwrap_or("Invalid regular expression").trim().to_string())
}

/// The matches of `pattern` in `files`, and whether the search stopped at the most matches it collects.
pub fn search(files: &[PathBuf], base: &Path, pattern: &Regex) -> (Vec<FileMatches>, bool) {
    let mut results = Vec::new();
    let mut total = 0;
    for path in files {
        if std::fs::metadata(path).map(|m| m.len() > MAX_FILE_BYTES).unwrap_or(true) {
            continue;
        }
        let Ok(bytes) = std::fs::read(path) else {
            continue;
        };
        if bytes.contains(&0) {
            continue; // binary
        }
        let text = String::from_utf8_lossy(&bytes);
        let mut matches = Vec::new();
        for (i, line) in text.lines().enumerate() {
            let Some(found) = pattern.find(line).filter(|m| !m.is_empty()) else {
                continue;
            };
            let column = line[..found.start()].chars().count() + 1;
            let (preview, range) = preview(line, found.range());
            matches.push(LineMatch { line: i + 1, column, preview, range });
            total += 1;
            if total >= MAX_MATCHES {
                break;
            }
        }
        if !matches.is_empty() {
            let (name, dir) = (paths::file_name(path), paths::relative_dir(path, base));
            results.push(FileMatches { path: path.clone(), name, dir, matches });
        }
        if total >= MAX_MATCHES {
            return (results, true);
        }
    }
    (results, false)
}

/// The line without leading indentation and long lead-in, and the match's range in it.
fn preview(line: &str, found: Range<usize>) -> (String, Range<usize>) {
    let indent = line.len() - line.trim_start().len();
    let mut start = indent.min(found.start);
    let lead = line[start..found.start].chars().count();
    if lead > PREVIEW_LEAD {
        start = line[..found.start].char_indices().rev().nth(PREVIEW_LEAD - 1).map(|(i, _)| i).unwrap_or(start);
    }
    let prefix = if start > indent {
        "…"
    } else {
        ""
    };
    let text = format!("{prefix}{}", line[start..].trim_end());
    let offset = prefix.len() as isize - start as isize;
    let range = (found.start as isize + offset) as usize..(found.end as isize + offset) as usize;
    let range = range.start.min(text.len())..range.end.min(text.len());
    (text, range)
}

#[cfg(test)]
mod tests {
    use super::{SearchOptions, build_regex, preview};

    #[test]
    fn builds_patterns_from_options() {
        let re = build_regex("foo.bar", SearchOptions::default()).unwrap();
        assert!(re.is_match("x FOO.BAR y") && !re.is_match("fooXbar"));
        let re = build_regex("foo", SearchOptions { match_case: true, whole_word: true, regex: false }).unwrap();
        assert!(re.is_match("a foo b") && !re.is_match("food") && !re.is_match("Foo"));
        assert!(build_regex("(", SearchOptions { regex: true, ..SearchOptions::default() }).is_err());
    }

    #[test]
    fn previews_trim_indentation_and_long_lead_ins() {
        let (text, range) = preview("        var x = Find();", 16..20);
        assert_eq!(text, "var x = Find();");
        assert_eq!(&text[range], "Find");
        let long = format!("{}needle", "a".repeat(100));
        let (text, range) = preview(&long, 100..106);
        assert!(text.starts_with('…'));
        assert_eq!(&text[range], "needle");
    }
}
