//! The Search panel (Ctrl+Shift+F): find text across the solution's files.
//!
//! The files are the Solution Explorer's (so build output stays out). Searching
//! runs on a background thread as you type; results are grouped by file, and
//! clicking a match opens the file at it.

use std::collections::HashSet;
use std::ops::Range;
use std::path::{Path, PathBuf};
use std::time::Duration;

use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::component::{ActiveTheme as _, Icon, IconName, Selectable as _, Sizable as _, h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use regex::{Regex, RegexBuilder};

use crate::icons;
use crate::tabs;

/// Stop collecting after this many matches; past it the list is no help anyway.
const MAX_MATCHES: usize = 5000;
/// Skip files larger than this (generated or minified, rarely what you look for).
const MAX_FILE_BYTES: u64 = 4 * 1024 * 1024;
/// Characters of context kept before a match in its preview line.
const PREVIEW_LEAD: usize = 40;
const ROW_HEIGHT: f32 = 22.;

pub enum SearchEvent {
    /// Open `path` at 1-based `line` and `column`, selecting `len` bytes (the match).
    OpenAt(PathBuf, usize, usize, usize),
}

#[derive(Clone, Copy, PartialEq, Eq, Default)]
struct Options {
    match_case: bool,
    whole_word: bool,
    regex: bool,
}

#[derive(Clone)]
struct LineMatch {
    line: usize,
    column: usize,
    /// The line, trimmed around the match, and the match's byte range in it.
    preview: SharedString,
    range: Range<usize>,
}

struct FileMatches {
    path: PathBuf,
    name: SharedString,
    dir: SharedString,
    matches: Vec<LineMatch>,
}

/// One row of the flattened result list.
#[derive(Clone, Copy)]
enum Row {
    File(usize),
    Match(usize, usize),
}

pub struct SearchPanel {
    input: Entity<InputState>,
    options: Options,
    files: Vec<PathBuf>,
    base: PathBuf,
    results: Vec<FileMatches>,
    collapsed: HashSet<usize>,
    /// The match last opened (file, match), which F4 / Shift+F4 step from.
    current: Option<(usize, usize)>,
    rows: Vec<Row>,
    total: usize,
    truncated: bool,
    error: Option<SharedString>,
    searching: bool,
    /// Bumped by every new search so a slower, older one cannot overwrite it.
    generation: usize,
    scroll: UniformListScrollHandle,
    _subscription: Subscription,
}

impl EventEmitter<SearchEvent> for SearchPanel {}

impl SearchPanel {
    pub fn new(base: PathBuf, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let input = cx.new(|cx| InputState::new(window, cx).placeholder("Search"));
        let subscription = cx.subscribe(&input, |this, _, event: &InputEvent, cx| {
            if matches!(event, InputEvent::Change) {
                this.schedule(cx);
            }
        });
        Self {
            input,
            options: Options::default(),
            files: Vec::new(),
            base,
            results: Vec::new(),
            collapsed: HashSet::new(),
            current: None,
            rows: Vec::new(),
            total: 0,
            truncated: false,
            error: None,
            searching: false,
            generation: 0,
            scroll: UniformListScrollHandle::new(),
            _subscription: subscription,
        }
    }

    /// The files to search; a running query is repeated over the new list.
    pub fn set_files(&mut self, files: Vec<PathBuf>, cx: &mut Context<Self>) {
        if files != self.files {
            self.files = files;
            if !self.query(cx).is_empty() {
                self.schedule(cx);
            }
        }
    }

    /// Focus the query, optionally replacing it (with the editor's selection, say).
    pub fn focus(&mut self, query: Option<String>, window: &mut Window, cx: &mut Context<Self>) {
        self.input.update(cx, |input, cx| {
            if let Some(query) = query {
                input.set_value(query, window, cx);
            }
            input.focus(window, cx);
            input.select_all(window, cx);
        });
    }

    /// Search the files again (after saves or changes on disk).
    pub fn refresh(&mut self, cx: &mut Context<Self>) {
        if !self.query(cx).is_empty() {
            self.schedule(cx);
        }
    }

    fn query(&self, cx: &App) -> String {
        self.input.read(cx).value().to_string()
    }

    fn toggle(&mut self, f: impl FnOnce(&mut Options), cx: &mut Context<Self>) {
        f(&mut self.options);
        self.schedule(cx);
        cx.notify();
    }

    /// Search shortly after typing pauses.
    fn schedule(&mut self, cx: &mut Context<Self>) {
        self.generation += 1;
        let generation = self.generation;
        let query = self.query(cx);
        if query.is_empty() {
            self.set_results(Vec::new(), false, None);
            self.searching = false;
            cx.notify();
            return;
        }
        let pattern = match build_regex(&query, self.options) {
            Ok(p) => p,
            Err(e) => {
                self.set_results(Vec::new(), false, Some(e.into()));
                cx.notify();
                return;
            }
        };
        self.searching = true;
        cx.notify();
        let (files, base) = (self.files.clone(), self.base.clone());
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(Duration::from_millis(150)).await;
            if this.read_with(cx, |this, _| this.generation != generation).unwrap_or(true) {
                return;
            }
            let (results, truncated) = cx.background_spawn(async move { search(&files, &base, &pattern) }).await;
            let _ = this.update(cx, |this, cx| {
                if this.generation == generation {
                    this.searching = false;
                    this.set_results(results, truncated, None);
                    cx.notify();
                }
            });
        })
        .detach();
    }

    fn set_results(&mut self, results: Vec<FileMatches>, truncated: bool, error: Option<SharedString>) {
        self.total = results.iter().map(|f| f.matches.len()).sum();
        self.results = results;
        self.truncated = truncated;
        self.error = error;
        self.collapsed.clear();
        self.current = None;
        self.rebuild_rows();
        self.scroll.scroll_to_item(0, ScrollStrategy::Top);
    }

    fn rebuild_rows(&mut self) {
        self.rows.clear();
        for (f, file) in self.results.iter().enumerate() {
            self.rows.push(Row::File(f));
            if !self.collapsed.contains(&f) {
                self.rows.extend((0..file.matches.len()).map(|m| Row::Match(f, m)));
            }
        }
    }

    fn click(&mut self, row: Row, cx: &mut Context<Self>) {
        match row {
            Row::File(f) => {
                if !self.collapsed.remove(&f) {
                    self.collapsed.insert(f);
                }
                self.rebuild_rows();
                cx.notify();
            }
            Row::Match(f, m) => self.open_match(f, m, cx),
        }
    }

    /// Go to the next (or previous) match, wrapping around, like F4 in VS Code.
    pub fn step(&mut self, forward: bool, cx: &mut Context<Self>) {
        let all: Vec<(usize, usize)> =
            self.results.iter().enumerate().flat_map(|(f, file)| (0..file.matches.len()).map(move |m| (f, m))).collect();
        if all.is_empty() {
            return;
        }
        let at = self.current.and_then(|c| all.iter().position(|x| *x == c));
        let next = match (at, forward) {
            (None, true) => 0,
            (None, false) => all.len() - 1,
            (Some(i), true) => (i + 1) % all.len(),
            (Some(i), false) => (i + all.len() - 1) % all.len(),
        };
        let (f, m) = all[next];
        if self.collapsed.remove(&f) {
            self.rebuild_rows();
        }
        self.open_match(f, m, cx);
    }

    fn open_match(&mut self, f: usize, m: usize, cx: &mut Context<Self>) {
        self.current = Some((f, m));
        if let Some(row) = self.rows.iter().position(|r| matches!(r, Row::Match(rf, rm) if *rf == f && *rm == m)) {
            self.scroll.scroll_to_item(row, ScrollStrategy::Center);
        }
        let (file, hit) = (&self.results[f], &self.results[f].matches[m]);
        cx.emit(SearchEvent::OpenAt(file.path.clone(), hit.line, hit.column, hit.range.len()));
        cx.notify();
    }

    fn render_row(&self, ix: usize, cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme();
        let (fg, muted, hover, primary, active) = (theme.foreground, theme.muted_foreground, theme.list_hover, theme.primary, theme.list_active);
        let row = self.rows[ix];
        let is_current = matches!(row, Row::Match(f, m) if self.current == Some((f, m)));
        let base = h_flex()
            .id(("search-row", ix))
            .h(px(ROW_HEIGHT))
            .w_full()
            .gap_1p5()
            .cursor_pointer()
            .when(is_current, |el| el.bg(active))
            .hover(|s| s.bg(hover))
            .on_click(cx.listener(move |this, _, _, cx| this.click(row, cx)));
        match row {
            Row::File(f) => {
                let file = &self.results[f];
                let (icon, color) = icons::file_icon(&file.name);
                let open = !self.collapsed.contains(&f);
                base.px_1()
                    .child(Icon::new(if open { IconName::ChevronDown } else { IconName::ChevronRight }).xsmall().text_color(muted))
                    .child(Icon::new(icon).small().text_color(color))
                    .child(div().flex_none().text_color(fg).child(file.name.clone()))
                    .child(div().flex_1().min_w_0().truncate().text_xs().text_color(muted).child(file.dir.clone()))
                    .child(
                        div()
                            .flex_none()
                            .mr_2()
                            .px_1p5()
                            .rounded_full()
                            .bg(theme.secondary)
                            .text_xs()
                            .text_color(muted)
                            .child(file.matches.len().to_string()),
                    )
                    .into_any_element()
            }
            Row::Match(f, m) => {
                let hit = &self.results[f].matches[m];
                let style = HighlightStyle {
                    background_color: Some(primary.opacity(0.35)),
                    color: Some(fg),
                    ..Default::default()
                };
                base.pl(px(38.))
                    .pr_2()
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .text_color(muted)
                            .child(StyledText::new(hit.preview.clone()).with_highlights([(hit.range.clone(), style)])),
                    )
                    .child(div().flex_none().text_xs().text_color(muted).child(hit.line.to_string()))
                    .into_any_element()
            }
        }
    }
}

impl Render for SearchPanel {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme();
        let (muted, border, danger) = (theme.muted_foreground, theme.border, theme.danger);
        let options = self.options;
        let toggle = |id: &'static str, label: &'static str, tip: &'static str, on: bool| {
            Button::new(id).label(label).small().ghost().selected(on).tooltip(tip).h(px(24.)).min_w(px(28.)).rounded(px(6.))
        };
        let summary: Option<SharedString> = if let Some(error) = &self.error {
            Some(error.clone())
        } else if self.searching {
            Some("Searching...".into())
        } else if self.query(cx).is_empty() {
            None
        } else if self.total == 0 {
            Some("No results".into())
        } else {
            let files = self.results.len();
            let more = if self.truncated { "+" } else { "" };
            Some(format!("{}{more} results in {files} file{}", self.total, if files == 1 { "" } else { "s" }).into())
        };
        let entity = cx.entity();
        v_flex()
            .size_full()
            .child(
                v_flex()
                    .flex_none()
                    .p_2()
                    .gap_1p5()
                    .border_b_1()
                    .border_color(border)
                    .child(
                        Input::new(&self.input).h(px(32.)).rounded(tabs::BUTTON_RADIUS).cleanable(true).suffix(
                            h_flex()
                                .gap_0p5()
                                .child(toggle("match-case", "Aa", "Match Case", options.match_case).on_click(
                                    cx.listener(|this, _, _, cx| this.toggle(|o| o.match_case = !o.match_case, cx)),
                                ))
                                .child(toggle("whole-word", "ab", "Match Whole Word", options.whole_word).on_click(
                                    cx.listener(|this, _, _, cx| this.toggle(|o| o.whole_word = !o.whole_word, cx)),
                                ))
                                .child(toggle("regex", ".*", "Use Regular Expression", options.regex).on_click(
                                    cx.listener(|this, _, _, cx| this.toggle(|o| o.regex = !o.regex, cx)),
                                )),
                        ),
                    )
                    .when_some(summary, |el, summary| {
                        el.child(
                            div()
                                .text_xs()
                                .text_color(if self.error.is_some() { danger } else { muted })
                                .child(summary),
                        )
                    }),
            )
            .child(
                uniform_list("search-results", self.rows.len(), move |range, _, cx| {
                    entity.update(cx, |this, cx| range.map(|ix| this.render_row(ix, cx)).collect::<Vec<_>>())
                })
                .track_scroll(&self.scroll)
                .flex_1()
                .min_h_0()
                .text_sm(),
            )
    }
}

fn build_regex(query: &str, options: Options) -> Result<Regex, String> {
    let mut pattern = if options.regex { query.to_string() } else { regex::escape(query) };
    if options.whole_word {
        pattern = format!(r"\b(?:{pattern})\b");
    }
    RegexBuilder::new(&pattern)
        .case_insensitive(!options.match_case)
        .build()
        .map_err(|e| e.to_string().lines().last().unwrap_or("Invalid regular expression").trim().to_string())
}

fn search(files: &[PathBuf], base: &Path, pattern: &Regex) -> (Vec<FileMatches>, bool) {
    let mut results = Vec::new();
    let mut total = 0;
    for path in files {
        if std::fs::metadata(path).map(|m| m.len() > MAX_FILE_BYTES).unwrap_or(true) {
            continue;
        }
        let Ok(bytes) = std::fs::read(path) else { continue };
        if bytes.contains(&0) {
            continue; // binary
        }
        let text = String::from_utf8_lossy(&bytes);
        let mut matches = Vec::new();
        for (i, line) in text.lines().enumerate() {
            let Some(found) = pattern.find(line).filter(|m| !m.is_empty()) else { continue };
            let column = line[..found.start()].chars().count() + 1;
            let (preview, range) = preview(line, found.range());
            matches.push(LineMatch { line: i + 1, column, preview: preview.into(), range });
            total += 1;
            if total >= MAX_MATCHES {
                break;
            }
        }
        if !matches.is_empty() {
            let name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
            let dir = path.parent().map(|p| p.strip_prefix(base).unwrap_or(p).to_string_lossy().replace('\\', "/")).unwrap_or_default();
            results.push(FileMatches { path: path.clone(), name: name.into(), dir: dir.into(), matches });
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
    let prefix = if start > indent { "…" } else { "" };
    let text = format!("{prefix}{}", line[start..].trim_end());
    let offset = prefix.len() as isize - start as isize;
    let range = (found.start as isize + offset) as usize..(found.end as isize + offset) as usize;
    let range = range.start.min(text.len())..range.end.min(text.len());
    (text, range)
}

#[cfg(test)]
mod tests {
    use super::{Options, build_regex, preview};

    #[test]
    fn builds_patterns_from_options() {
        let re = build_regex("foo.bar", Options::default()).unwrap();
        assert!(re.is_match("x FOO.BAR y") && !re.is_match("fooXbar"));
        let re = build_regex("foo", Options { match_case: true, whole_word: true, regex: false }).unwrap();
        assert!(re.is_match("a foo b") && !re.is_match("food") && !re.is_match("Foo"));
        assert!(build_regex("(", Options { regex: true, ..Options::default() }).is_err());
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
