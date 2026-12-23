//! The colors of code, from the grammars and the theme that come with the app.

use std::ffi::OsStr;
use std::path::Path;
use std::sync::LazyLock;
use std::time::{Duration, Instant};

use ratatui::style::{Color, Style};
use syntect::highlighting::{self as code, HighlightIterator, HighlightState, Highlighter, StyleModifier, Theme, ThemeItem, ThemeSettings};
use syntect::parsing::{ParseState, ScopeStack, SyntaxReference, SyntaxSet};

use crate::theme;

static SYNTAXES: LazyLock<SyntaxSet> = LazyLock::new(two_face::syntax::extra_newlines);
static THEME: LazyLock<Theme> = LazyLock::new(theme_of_code);

/// The colors of Visual Studio's dark theme, by the scopes of the grammars.
const COLORS: &[(&str, u32)] = &[
    ("comment, punctuation.definition.comment", 0x6a9955),
    ("string, punctuation.definition.string, meta.embedded.assembly", 0xce9178),
    ("constant.character.escape", 0xd7ba7d),
    ("string.regexp", 0xd16969),
    ("constant.numeric", 0xb5cea8),
    ("constant.language, keyword, storage, variable.language, keyword.operator.word", 0x569cd6),
    ("keyword.operator", 0xd4d4d4),
    ("keyword.control", 0xc586c0),
    ("entity.name.function, support.function, variable.function", 0xdcdcaa),
    ("entity.name.class, entity.name.struct, entity.name.enum, entity.name.interface, entity.name.trait, entity.name.type, entity.name.namespace, entity.other.inherited-class, support.class, support.type", 0x4ec9b0),
    ("variable, variable.parameter, meta.object-literal.key, support.type.property-name, meta.mapping.key string", 0x9cdcfe),
    ("entity.name.tag, meta.tag.preprocessor", 0x569cd6),
    ("entity.other.attribute-name", 0x9cdcfe),
    ("entity.name.tag.css, entity.other.attribute-name.class.css, entity.other.attribute-name.id.css", 0xd7ba7d),
    ("markup.heading, entity.name.section", 0x569cd6),
    ("markup.raw", 0xce9178),
    ("markup.inserted", 0xb5cea8),
    ("markup.deleted", 0xce9178),
];

fn theme_of_code() -> Theme {
    let color = |hex: u32| code::Color { r: (hex >> 16) as u8, g: (hex >> 8) as u8, b: hex as u8, a: 0xff };
    let item = |(scopes, hex): &(&str, u32)| ThemeItem {
        scope: scopes.parse().expect("the scopes above are well formed"),
        style: StyleModifier { foreground: Some(color(*hex)), background: None, font_style: None },
    };
    let settings = ThemeSettings { foreground: Some(color(0xdcdcdc)), ..ThemeSettings::default() };
    Theme { settings, scopes: COLORS.iter().map(item).collect(), ..Theme::default() }
}

/// A longer line is drawn plain: it is data, and coloring it would take long.
const LONGEST: usize = 4000;

/// A part of a line in one style, and how many bytes it has.
pub type Part = (Style, usize);

/// The syntax of the file at `path`; plain text for one no grammar is for.
pub fn syntax_of(path: &Path) -> &'static SyntaxReference {
    let part = |part: Option<&OsStr>| part.unwrap_or_default().to_string_lossy().into_owned();
    let extension = part(path.extension()).to_ascii_lowercase();
    let known = match extension.as_str() {
        "csproj" | "fsproj" | "vbproj" | "slnx" | "props" | "targets" | "resx" | "xaml" | "axaml" | "nuspec" => "xml",
        "razor" | "cshtml" => "html",
        "jsonc" | "webmanifest" => "json",
        "mjs" | "cjs" => "js",
        other => other,
    };
    let name = part(path.file_name());
    SYNTAXES.find_syntax_by_extension(&name).or_else(|| SYNTAXES.find_syntax_by_extension(known)).unwrap_or_else(|| SYNTAXES.find_syntax_plain_text())
}

/// The syntax of code marked as `language` (a fenced block of Markdown).
pub fn syntax_named(language: &str) -> &'static SyntaxReference {
    match language {
        "" => SYNTAXES.find_syntax_plain_text(),
        "csharp" => SYNTAXES.find_syntax_by_extension("cs").unwrap_or_else(|| SYNTAXES.find_syntax_plain_text()),
        name => SYNTAXES.find_syntax_by_token(name).unwrap_or_else(|| SYNTAXES.find_syntax_plain_text()),
    }
}

/// What is open where a line starts: strings, comments, blocks.
#[derive(Clone)]
pub struct LineState {
    parsing: ParseState,
    highlighting: HighlightState,
}

impl LineState {
    /// The state at the start of a text of `syntax`.
    pub fn start(syntax: &SyntaxReference) -> Self {
        Self { parsing: ParseState::new(syntax), highlighting: HighlightState::new(&Highlighter::new(&THEME), ScopeStack::new()) }
    }

    /// The parts of `line`, which comes next; the state goes on after it.
    pub fn parts(&mut self, line: &str) -> Vec<Part> {
        let plain = vec![(Style::new().fg(theme::FOREGROUND), line.len())];
        if line.len() > LONGEST {
            return plain;
        }
        let ended = format!("{line}\n");
        let Ok(operations) = self.parsing.parse_line(&ended, &SYNTAXES) else {
            return plain;
        };
        let highlighter = Highlighter::new(&THEME);
        let mut parts: Vec<Part> = HighlightIterator::new(&mut self.highlighting, &operations, &ended, &highlighter)
            .map(|(style, part)| (Style::new().fg(Color::Rgb(style.foreground.r, style.foreground.g, style.foreground.b)), part.len()))
            .collect();
        if let Some((_, last)) = parts.last_mut() {
            *last -= 1;
        }
        parts
    }
}

/// The colors of a text's lines, found as they are needed.
pub struct Highlighting {
    start: LineState,
    /// The parts of each line known, and the state after it.
    known: Vec<(Vec<Part>, LineState)>,
}

impl Highlighting {
    pub fn new(path: &Path) -> Self {
        Self { start: LineState::start(syntax_of(path)), known: Vec::new() }
    }

    /// Forget the lines from `line` on, which changed.
    pub fn forget_from(&mut self, line: usize) {
        self.known.truncate(line);
    }

    /// Find the colors of `lines` up to `end`, for `budget` at most; `false` when some are
    /// still to be found.
    pub fn advance(&mut self, lines: &[String], end: usize, budget: Duration) -> bool {
        let started = Instant::now();
        while self.known.len() < end.min(lines.len()) {
            if started.elapsed() > budget {
                return false;
            }
            let mut state = self.known.last().map_or_else(|| self.start.clone(), |(_, state)| state.clone());
            let parts = state.parts(&lines[self.known.len()]);
            self.known.push((parts, state));
        }
        true
    }

    /// The parts of line `line`, once they are known.
    pub fn parts(&self, line: usize) -> Option<&[Part]> {
        self.known.get(line).map(|(parts, _)| parts.as_slice())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_languages_of_the_projects_have_colors() {
        for name in ["a.cs", "b.rs", "c.ts", "d.tsx", "e.json", "f.csproj", "g.slnx", "h.razor", "i.sql", "j.toml", "k.yml", "l.md", "Dockerfile", "m.sh", "n.css"] {
            assert_ne!(syntax_of(Path::new(name)).name, "Plain Text", "{name}");
        }
        assert_eq!(syntax_named("csharp").name, "C#");
    }

    #[test]
    fn a_comment_goes_on_over_lines_until_it_changes() {
        let mut lines: Vec<String> = ["/* a", "b", "let c = 1;"].map(String::from).to_vec();
        let mut highlighting = Highlighting::new(Path::new("a.rs"));
        assert!(highlighting.advance(&lines, 3, Duration::from_secs(60)));
        let comment = highlighting.parts(2).unwrap().to_vec();
        assert_eq!(comment.iter().map(|(_, len)| len).sum::<usize>(), 10);
        lines[1] = "b */".into();
        highlighting.forget_from(1);
        assert!(highlighting.parts(1).is_none());
        assert!(highlighting.advance(&lines, 3, Duration::from_secs(60)));
        assert_ne!(highlighting.parts(2).unwrap(), comment);
    }
}
