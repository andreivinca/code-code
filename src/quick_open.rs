//! Go to File (Ctrl+P): a fuzzy file finder over the solution's files, like VS Code's.
//!
//! The file list comes from the Solution Explorer's scan, so it skips the same
//! build output and tool folders. Matching is ours (the palette's own filter is a
//! plain substring match); the palette only draws the rows and handles the keys.

use std::ops::Range;
use std::path::{Path, PathBuf};
use std::rc::Rc;

use gpui_kit::component::command::{Command, CommandItem, CommandState};
use gpui_kit::component::{ActiveTheme as _, Icon, Sizable as _, h_flex, v_flex};
use gpui_kit::*;

use crate::explorer::Node;
use crate::icons;

/// Rows shown at most; more would only slow typing down.
const MAX_RESULTS: usize = 60;

pub enum QuickOpenEvent {
    Open(PathBuf),
    Dismiss,
}

#[derive(Clone)]
struct Candidate {
    path: PathBuf,
    name: String,
    /// The folder relative to the solution, with `/` separators ("" at the root).
    dir: String,
}

pub struct QuickOpen {
    state: Entity<CommandState>,
    candidates: Rc<Vec<Candidate>>,
    /// Shown first for an empty query: the open documents, most relevant first.
    recent: Vec<PathBuf>,
    query: String,
}

impl EventEmitter<QuickOpenEvent> for QuickOpen {}

impl QuickOpen {
    pub fn new(root: Option<&Node>, base: &Path, recent: Vec<PathBuf>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let mut paths = Vec::new();
        if let Some(root) = root {
            collect_files(root, &mut paths);
        }
        paths.sort();
        paths.dedup();
        let candidates = paths
            .into_iter()
            .map(|path| {
                let name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
                let dir = path
                    .parent()
                    .map(|p| p.strip_prefix(base).unwrap_or(p).to_string_lossy().replace('\\', "/"))
                    .unwrap_or_default();
                Candidate { path, name, dir }
            })
            .collect();
        let state = cx.new(|cx| CommandState::new(window, cx));
        Self { state, candidates: Rc::new(candidates), recent, query: String::new() }
    }

    pub fn focus(&self, window: &mut Window, cx: &mut App) {
        self.state.update(cx, |state, cx| state.focus(window, cx));
    }

    /// Indices into `candidates` to show for the current query, best first.
    fn results(&self) -> Vec<(usize, Vec<usize>)> {
        let query: String = self.query.chars().filter(|c| !c.is_whitespace()).collect::<String>().replace('\\', "/");
        if query.is_empty() {
            let recent = self.recent.iter().filter_map(|r| self.candidates.iter().position(|c| &c.path == r));
            let rest = (0..self.candidates.len()).filter(|i| !self.recent.contains(&self.candidates[*i].path));
            return recent.chain(rest).take(MAX_RESULTS).map(|i| (i, Vec::new())).collect();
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
        scored.into_iter().map(|(_, i, positions)| (i, positions)).collect()
    }
}

impl Render for QuickOpen {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme();
        let (fg, muted, primary, popover, border) = (theme.foreground, theme.muted_foreground, theme.primary, theme.popover, theme.border);
        let results = self.results();
        let paths: Rc<Vec<PathBuf>> = Rc::new(results.iter().map(|(i, _)| self.candidates[*i].path.clone()).collect());
        let items = results.into_iter().map(|(i, positions)| {
            let c = self.candidates[i].clone();
            CommandItem::new().child(move |_, _| row(&c, &positions, fg, muted, primary))
        });

        let weak = cx.weak_entity();
        let on_query = weak.clone();
        let on_confirm = weak.clone();
        let on_cancel = weak.clone();
        let command = Command::new(&self.state)
            .filterable(false)
            .bordered(false)
            .large()
            .max_h(px(420.))
            .placeholder("Search files by name")
            .items(items)
            .empty(|_, _, _| div().p_3().text_sm().child("No matching files"))
            .on_query(move |query, _, cx| {
                let _ = on_query.update(cx, |this, cx| {
                    this.query = query.to_string();
                    cx.notify();
                });
            })
            .on_confirm(move |index, _, cx| {
                if let Some(path) = paths.get(index.row).cloned() {
                    let _ = on_confirm.update(cx, |_, cx| cx.emit(QuickOpenEvent::Open(path)));
                }
            })
            .on_cancel(move |_, cx| {
                let _ = on_cancel.update(cx, |_, cx| cx.emit(QuickOpenEvent::Dismiss));
            });

        v_flex()
            .id("quick-open")
            .occlude()
            .w(px(640.))
            .max_w(relative(0.9))
            .p_1()
            .bg(popover)
            .border_1()
            .border_color(border)
            .rounded(px(10.))
            .shadow_lg()
            // Escape closes at once, as in VS Code (the palette alone would first clear the query).
            .capture_key_down(cx.listener(|_, event: &KeyDownEvent, _, cx| {
                if event.keystroke.key == "escape" {
                    cx.stop_propagation();
                    cx.emit(QuickOpenEvent::Dismiss);
                }
            }))
            .child(command)
    }
}

/// File icon, the name with its matched letters highlighted, then its folder.
fn row(c: &Candidate, positions: &[usize], fg: Hsla, muted: Hsla, primary: Hsla) -> Div {
    // Positions index the chars of "dir/name"; split them between the two parts.
    let name_start = if c.dir.is_empty() { 0 } else { c.dir.chars().count() + 1 };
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

pub fn collect_files(node: &Node, out: &mut Vec<PathBuf>) {
    if let Some(path) = node.id.strip_prefix("f:") {
        out.push(PathBuf::from(path));
    }
    for child in &node.children {
        collect_files(child, out);
    }
}

/// Score how well `query` (no spaces) matches a file, VS Code-style: its letters
/// must appear in order in "dir/name". Letters inside the file name, at word starts
/// and in runs score higher; the best placement is found exactly (a small DP).
/// Returns the score and the matched char positions in "dir/name".
pub fn fuzzy_match(query: &str, dir: &str, name: &str) -> Option<(i64, Vec<usize>)> {
    let query: Vec<char> = query.to_lowercase().chars().collect();
    if query.is_empty() {
        return Some((0, Vec::new()));
    }
    let full: Vec<char> = if dir.is_empty() { name.chars().collect() } else { format!("{dir}/{name}").chars().collect() };
    let name_start = full.len() - name.chars().count();
    let lower: Vec<char> = full.iter().map(|c| c.to_lowercase().next().unwrap_or(*c)).collect();
    let (m, n) = (query.len(), full.len());
    if m > n {
        return None;
    }
    let letter = |i: usize| 1 + if i >= name_start { 4 } else { 0 } + if is_word_start(&full, i) { 8 } else { 0 };

    // best[q][i]: best score with query[..=q] matched and query[q] at i; from[q][i]: where query[q-1] went.
    const NONE: i64 = i64::MIN;
    let mut best = vec![vec![NONE; n]; m];
    let mut from = vec![vec![0usize; n]; m];
    for i in 0..n {
        if lower[i] == query[0] {
            best[0][i] = letter(i);
        }
    }
    for q in 1..m {
        // Running best of row q-1 over positions < i-1, and where it was.
        let (mut run, mut run_at) = (NONE, 0);
        for i in 1..n {
            if i >= 2 && best[q - 1][i - 2] > run {
                (run, run_at) = (best[q - 1][i - 2], i - 2);
            }
            if lower[i] != query[q] {
                continue;
            }
            let adjacent = if best[q - 1][i - 1] == NONE { NONE } else { best[q - 1][i - 1] + 6 };
            let (prev, at) = if adjacent >= run { (adjacent, i - 1) } else { (run, run_at) };
            if prev != NONE {
                best[q][i] = prev + letter(i);
                from[q][i] = at;
            }
        }
    }
    let (end, &score) = best[m - 1].iter().enumerate().filter(|(_, s)| **s != NONE).max_by_key(|(i, s)| (**s, *i))?;
    let mut positions = vec![end; m];
    for q in (1..m).rev() {
        positions[q - 1] = from[q][positions[q]];
    }

    let mut score = score;
    let query_str: String = query.iter().collect();
    let name_lower: String = lower[name_start..].iter().collect();
    let stem = name_lower.split('.').next().unwrap_or_default();
    if stem == query_str || name_lower == query_str {
        score += 100;
    } else if name_lower.starts_with(&query_str) {
        score += 40;
    }
    Some((score, positions))
}

fn is_word_start(text: &[char], i: usize) -> bool {
    if i == 0 {
        return true;
    }
    let (prev, cur) = (text[i - 1], text[i]);
    matches!(prev, '/' | '\\' | '.' | '_' | '-' | ' ') || (prev.is_lowercase() && cur.is_uppercase())
}

#[cfg(test)]
mod tests {
    use super::fuzzy_match;

    fn score(query: &str, dir: &str, name: &str) -> i64 {
        fuzzy_match(query, dir, name).map(|(s, _)| s).unwrap_or(i64::MIN)
    }

    #[test]
    fn letters_must_appear_in_order() {
        assert!(fuzzy_match("prg", "src/Api", "Program.cs").is_some());
        assert!(fuzzy_match("gpr", "src/Api", "Program.cs").is_none());
        assert!(fuzzy_match("apiprog", "src/Api", "Program.cs").is_some());
    }

    #[test]
    fn prefers_names_exact_matches_and_word_starts() {
        assert!(score("program", "Api", "Program.cs") > score("program", "Programs/Api", "Startup.cs"));
        assert!(score("startup", "Api", "Startup.cs") > score("startup", "Api", "StartupExtensions.cs"));
        assert!(score("ps", "Api", "ProductService.cs") > score("ps", "Api", "apps.cs"));
    }

    #[test]
    fn positions_cover_dir_and_name() {
        let (_, positions) = fuzzy_match("apiprog", "Api", "Program.cs").unwrap();
        assert_eq!(positions, vec![0, 1, 2, 4, 5, 6, 7]);
    }
}
