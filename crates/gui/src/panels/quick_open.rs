//! Go to File (Ctrl+P): a fuzzy file finder over the solution's files, like VS Code's.
//!
//! The file list comes from the Solution Explorer's scan, so it skips the same
//! build output and tool folders. Matching is ours (the palette's own filter is a
//! plain substring match); the palette only draws the rows and handles the keys.

use std::ops::Range;
use std::path::{Path, PathBuf};
use std::rc::Rc;

use gpui_kit::component::command::CommandItem;
use gpui_kit::component::{ActiveTheme as _, Icon, Sizable as _, h_flex};
use gpui_kit::*;

use code_code_core::explorer::{self, Node};
use code_code_core::fuzzy::fuzzy_match;
use code_code_core::paths;
use crate::ui::icons;
use crate::ui::palette::{PaletteDelegate, PaletteRow};

/// Rows shown at most; more would only slow typing down.
const MAX_RESULTS: usize = 60;

#[derive(Clone)]
struct Candidate {
    path: PathBuf,
    name: String,
    /// The folder relative to the solution, with `/` separators ("" at the root).
    dir: String,
}

/// A file the query finds.
struct Hit {
    /// Its index into the candidates.
    candidate: usize,
    /// The chars of its "dir/name" the query matched, to highlight; none for an empty query.
    positions: Vec<usize>,
}

/// The contents of the Go to File palette; choosing a row yields the file's path.
pub struct QuickOpen {
    candidates: Rc<Vec<Candidate>>,
    /// Shown first for an empty query: the open documents, most relevant first.
    recent: Vec<PathBuf>,
}

impl QuickOpen {
    pub fn new(root: Option<&Node>, base: &Path, recent: Vec<PathBuf>) -> Self {
        let mut paths = Vec::new();
        if let Some(root) = root {
            explorer::collect_files(root, &mut paths);
        }
        paths.sort();
        paths.dedup();
        let candidates = paths
            .into_iter()
            .map(|path| {
                let name = paths::file_name(&path);
                let dir = paths::relative_dir(&path, base);
                Candidate { path, name, dir }
            })
            .collect();
        Self { candidates: Rc::new(candidates), recent }
    }

    /// Indices into `candidates` to show for `query`, best first.
    fn results(&self, query: &str) -> Vec<Hit> {
        let query: String = query.chars().filter(|c| !c.is_whitespace()).collect::<String>().replace('\\', "/");
        if query.is_empty() {
            let recent = self.recent.iter().filter_map(|r| self.candidates.iter().position(|c| &c.path == r));
            let rest = (0..self.candidates.len()).filter(|i| !self.recent.contains(&self.candidates[*i].path));
            return recent.chain(rest).take(MAX_RESULTS).map(|candidate| Hit { candidate, positions: Vec::new() }).collect();
        }
        let mut scored: Vec<(i64, usize, Vec<usize>)> = self
            .candidates
            .iter()
            .enumerate()
            .filter_map(|(i, c)| fuzzy_match(&query, &c.dir, &c.name).map(|(score, positions)| (score, i, positions)))
            .collect();
        scored.sort_by(|a, b| {
            let (ca, cb) = (&self.candidates[a.1], &self.candidates[b.1]);
            b.0.cmp(&a.0).then(ca.dir.len().cmp(&cb.dir.len())).then(ca.name.cmp(&cb.name))
        });
        scored.truncate(MAX_RESULTS);
        scored.into_iter().map(|(_, candidate, positions)| Hit { candidate, positions }).collect()
    }
}

impl PaletteDelegate for QuickOpen {
    type Choice = PathBuf;

    const ID: &'static str = "quick-open";
    const MATCHES_QUERY: bool = true;

    fn placeholder(&self) -> SharedString {
        "Search files by name".into()
    }

    fn rows(&self, query: &str, cx: &App) -> Vec<PaletteRow<PathBuf>> {
        let theme = cx.theme();
        let (fg, muted, primary) = (theme.foreground, theme.muted_foreground, theme.primary);
        self.results(query)
            .into_iter()
            .map(|Hit { candidate, positions }| {
                let c = self.candidates[candidate].clone();
                let choice = c.path.clone();
                PaletteRow { item: CommandItem::new().child(move |_, _| row(&c, &positions, fg, muted, primary)), choice }
            })
            .collect()
    }

    fn empty_text(&self) -> &'static str {
        "No matching files"
    }
}

/// File icon, the name with its matched letters highlighted, then its folder.
fn row(c: &Candidate, positions: &[usize], fg: Hsla, muted: Hsla, primary: Hsla) -> Div {
    // Positions index the chars of "dir/name"; split them between the two parts.
    let name_start = if c.dir.is_empty() {
        0
    } else {
        c.dir.chars().count() + 1
    };
    let in_dir: Vec<usize> = positions.iter().copied().filter(|&p| p < name_start).collect();
    let in_name: Vec<usize> = positions.iter().filter(|&&p| p >= name_start).map(|p| p - name_start).collect();
    let (icon, color) = icons::file_icon(&c.name);
    let highlight = HighlightStyle { color: Some(primary), font_weight: Some(FontWeight::BOLD), ..Default::default() };
    h_flex()
        .w_full()
        .min_w_0()
        .gap_2()
        .child(Icon::new(icon).small().text_color(color))
        .child(div().flex_none().text_color(fg).child(highlighted(&c.name, &in_name, highlight)))
        .child(div().min_w_0().truncate().text_sm().text_color(muted).child(highlighted(&c.dir, &in_dir, highlight)))
}

fn highlighted(text: &str, char_positions: &[usize], style: HighlightStyle) -> StyledText {
    let ranges = byte_ranges(text, char_positions);
    StyledText::new(text.to_string()).with_highlights(ranges.into_iter().map(|r| (r, style)))
}

/// Merge char positions into byte ranges of `text`.
fn byte_ranges(text: &str, char_positions: &[usize]) -> Vec<Range<usize>> {
    let mut ranges: Vec<Range<usize>> = Vec::new();
    for (ci, (bi, ch)) in text.char_indices().enumerate() {
        if !char_positions.contains(&ci) {
            continue;
        }
        let end = bi + ch.len_utf8();
        match ranges.last_mut() {
            Some(last) if last.end == bi => last.end = end,
            _ => ranges.push(bi..end),
        }
    }
    ranges
}
