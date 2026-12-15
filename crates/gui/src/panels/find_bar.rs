//! The find bar of a document (Ctrl+F, and Ctrl+H to replace): it finds text in
//! the open file, above its editor. The editor's own search finds, highlights and
//! steps through the matches; the bar is drawn like the app's other search rows,
//! its inputs filling their rows.
//!
//! Over a file's changes it finds the text in the lines the diff shows: the bar keeps
//! the matches and the diff paints them, as the editor does its own.

use std::ops::Range;

use gpui_kit::component::button::Button;
use gpui_kit::component::diff::{DiffLinePosition, DiffSpanHighlight, DiffState};
use gpui_kit::component::input::{EditorState, Escape, Input, InputEvent, InputState};
use gpui_kit::component::{ActiveTheme as _, IconName, Selectable as _, Sizable as _, h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use crate::ui::{buttons, tabs};

/// What a find bar searches.
enum Searched {
    /// A file's editor, which finds, highlights and steps through the matches itself.
    Editor(Entity<EditorState>),
    /// A file's changes, whose matches the bar keeps for the diff to paint.
    Diff(DiffMatches),
}

/// The matches of the query in the lines a diff shows.
struct DiffMatches {
    diff: Entity<DiffState>,
    /// Each match: the line it is on and its bytes in that line's text.
    found: Vec<(DiffLinePosition, Range<usize>)>,
    /// The match gone to last, an index in `found`.
    current: Option<usize>,
}

impl DiffMatches {
    /// Find `query` in the diff's lines, keeping the current match where it still is.
    fn find(&mut self, query: &str, match_case: bool, cx: &App) {
        self.found = self
            .diff
            .read(cx)
            .files()
            .iter()
            .flat_map(|file| file.source_lines())
            .flat_map(|(position, text)| occurrences(text, query, match_case).into_iter().map(move |span| (position.clone(), span)))
            .collect();
        self.current = self.current.filter(|_| !self.found.is_empty()).map(|current| current.min(self.found.len() - 1));
    }

    /// Go to match `ix` and scroll the diff to its line.
    fn go_to(&mut self, ix: usize, cx: &mut App) {
        let Some((position, _)) = self.found.get(ix) else {
            return;
        };
        self.current = Some(ix);
        let position = position.clone();
        self.diff.update(cx, |diff, cx| diff.scroll_to_line(position, cx));
    }

    /// Go to the next match, or the previous one, wrapping around at the ends.
    fn step(&mut self, forward: bool, cx: &mut App) {
        let count = self.found.len();
        if count == 0 {
            return;
        }
        let ix = match (self.current, forward) {
            (None, true) => 0,
            (None, false) => count - 1,
            (Some(current), true) => (current + 1) % count,
            (Some(current), false) => (current + count - 1) % count,
        };
        self.go_to(ix, cx);
    }

    /// Where the current match is among all of them ("2/5"), as the editor says it.
    fn label(&self) -> String {
        match self.current {
            Some(current) => format!("{}/{}", current + 1, self.found.len()),
            None => "0/0".into(),
        }
    }
}

/// Where `query` is in `line`, without overlaps. Unless `match_case`, the case of ASCII
/// letters is ignored, as the editor's search does.
fn occurrences(line: &str, query: &str, match_case: bool) -> Vec<Range<usize>> {
    let (line_bytes, query_bytes) = (line.as_bytes(), query.as_bytes());
    let mut found = Vec::new();
    if query_bytes.is_empty() {
        return found;
    }
    let mut start = 0;
    while start + query_bytes.len() <= line_bytes.len() {
        let candidate = &line_bytes[start..start + query_bytes.len()];
        let matches = if match_case {
            candidate == query_bytes
        } else {
            candidate.eq_ignore_ascii_case(query_bytes)
        };
        if matches && line.is_char_boundary(start) {
            found.push(start..start + query_bytes.len());
            start += query_bytes.len();
        } else {
            start += 1;
        }
    }
    found
}

pub struct FindBar {
    /// What the bar searches: the document's editor, or its changes.
    searched: Searched,
    query: Entity<InputState>,
    replacement: Entity<InputState>,
    open: bool,
    /// The replace row is shown.
    replacing: bool,
    match_case: bool,
    _subscriptions: Vec<Subscription>,
}

impl FindBar {
    /// The bar over a file's editor.
    pub fn for_editor(editor: Entity<EditorState>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        // The count follows the edits and the steps through the matches.
        let follow = cx.observe(&editor, |_, _, cx| cx.notify());
        let mut bar = Self::new(Searched::Editor(editor), window, cx);
        bar._subscriptions.push(follow);
        bar
    }

    /// The bar over a file's changes.
    pub fn for_diff(diff: Entity<DiffState>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        Self::new(Searched::Diff(DiffMatches { diff, found: Vec::new(), current: None }), window, cx)
    }

    fn new(searched: Searched, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let query = cx.new(|cx| InputState::new(window, cx).placeholder("Find"));
        let replacement = cx.new(|cx| InputState::new(window, cx).placeholder("Replace"));
        let subscriptions = vec![
            cx.subscribe(&query, |this, _, event: &InputEvent, cx| match event {
                InputEvent::Change => this.search(cx),
                InputEvent::PressEnter { shift, .. } => this.step(!*shift, cx),
                _ => {}
            }),
            cx.subscribe_in(&replacement, window, |this, _, event: &InputEvent, window, cx| {
                if matches!(event, InputEvent::PressEnter { .. }) {
                    this.replace(false, window, cx);
                }
            }),
        ];
        Self { searched, query, replacement, open: false, replacing: false, match_case: false, _subscriptions: subscriptions }
    }

    pub fn is_open(&self) -> bool {
        self.open
    }

    /// Show the bar with the query focused, taking the editor's selection as the query
    /// when it is on one line; `replacing` shows the replace row too.
    pub fn open(&mut self, replacing: bool, window: &mut Window, cx: &mut Context<Self>) {
        let selected = match &self.searched {
            Searched::Editor(editor) => editor.read(cx).selected_text().to_string(),
            Searched::Diff(matches) => matches.diff.read(cx).selected_text(cx),
        };
        self.open = true;
        self.replacing = replacing && self.is_replaceable(cx);
        self.query.update(cx, |query, cx| {
            if !selected.is_empty() && !selected.contains('\n') {
                query.set_value(selected, window, cx);
            }
            query.focus(window, cx);
            query.select_all(window, cx);
        });
        self.search(cx);
    }

    /// Hide the bar and the highlights, and give the editor the keyboard back.
    pub fn close(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.open = false;
        match &mut self.searched {
            Searched::Editor(editor) => editor.update(cx, |editor, cx| {
                editor.close_search(cx);
                editor.focus(window, cx);
            }),
            Searched::Diff(matches) => {
                matches.found.clear();
                matches.current = None;
                matches.diff.read(cx).focus_handle(cx).focus(window, cx);
            }
        }
        cx.notify();
    }

    /// Find the query anew, as it changed: over a diff, go to its first match.
    fn search(&mut self, cx: &mut Context<Self>) {
        let query = self.query.read(cx).value().to_string();
        let match_case = self.match_case;
        match &mut self.searched {
            Searched::Editor(editor) => editor.update(cx, |editor, cx| editor.set_search_query(query, !match_case, cx)),
            Searched::Diff(matches) => {
                matches.current = None;
                matches.find(&query, match_case, cx);
                matches.go_to(0, cx);
            }
        }
        cx.notify();
    }

    /// Find the query again in a diff whose files changed, staying at the current match.
    pub fn refresh(&mut self, cx: &mut Context<Self>) {
        let query = self.query.read(cx).value().to_string();
        if let Searched::Diff(matches) = &mut self.searched
            && self.open
        {
            matches.find(&query, self.match_case, cx);
            cx.notify();
        }
    }

    /// Go to the next match, or the previous one.
    fn step(&mut self, forward: bool, cx: &mut Context<Self>) {
        match &mut self.searched {
            Searched::Editor(editor) => editor.update(cx, |editor, cx| {
                if forward {
                    editor.next_search_match(cx);
                } else {
                    editor.previous_search_match(cx);
                }
            }),
            Searched::Diff(matches) => {
                matches.step(forward, cx);
                cx.notify();
            }
        }
    }

    /// Replace the current match and go to the next one, or replace them `all`.
    fn replace(&mut self, all: bool, window: &mut Window, cx: &mut Context<Self>) {
        let Searched::Editor(editor) = &self.searched else {
            return;
        };
        let replacement = self.replacement.read(cx).value().to_string();
        editor.update(cx, |editor, cx| {
            if all {
                editor.replace_all_search_matches(&replacement, window, cx);
            } else {
                editor.replace_current_search_match(&replacement, window, cx);
            }
        });
    }

    fn toggle_match_case(&mut self, cx: &mut Context<Self>) {
        self.match_case = !self.match_case;
        self.search(cx);
    }

    fn toggle_replacing(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.replacing = !self.replacing;
        let input = if self.replacing {
            &self.replacement
        } else {
            &self.query
        };
        input.update(cx, |input, cx| input.focus(window, cx));
        cx.notify();
    }

    /// Where the current match is among all of them ("2/5"), while there is a query.
    fn count(&self, cx: &App) -> Option<String> {
        if self.query.read(cx).value().is_empty() {
            return None;
        }
        Some(match &self.searched {
            Searched::Editor(editor) => editor.read(cx).search_session().matcher.label(),
            Searched::Diff(matches) => matches.label(),
        })
    }

    /// Whether what the bar searches can have its matches replaced: an editable file.
    fn is_replaceable(&self, cx: &App) -> bool {
        match &self.searched {
            Searched::Editor(editor) => editor.read(cx).is_replaceable(),
            Searched::Diff(_) => false,
        }
    }

    /// The matches for a diff to paint while the bar is open, as an editor paints its
    /// own: all of them faintly, the current one as the selection.
    pub fn diff_highlights(&self, cx: &App) -> Vec<DiffSpanHighlight> {
        let Searched::Diff(matches) = &self.searched else {
            return Vec::new();
        };
        if !self.open {
            return Vec::new();
        }
        let current = cx.theme().selection;
        let other = Hsla { s: 0.1, ..current };
        matches
            .found
            .iter()
            .enumerate()
            .map(|(ix, (position, span))| {
                let background = if Some(ix) == matches.current {
                    current
                } else {
                    other
                };
                DiffSpanHighlight::new(position.clone(), span.clone()).with_background(background)
            })
            .collect()
    }
}

impl Render for FindBar {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if !self.open {
            return Empty.into_any_element();
        }
        let (border, muted) = (cx.theme().border, cx.theme().muted_foreground);
        let replaceable = self.is_replaceable(cx);
        let row = || h_flex().flex_none().h(tabs::STRIP_HEIGHT).pr_2().gap_0p5();
        let match_case = buttons::label_button("find-match-case", "Aa", "Match Case", cx)
            .selected(self.match_case)
            .on_click(cx.listener(|this, _, _, cx| this.toggle_match_case(cx)));
        v_flex()
            .id("find-bar")
            .flex_none()
            .border_b_1()
            .border_color(border)
            .on_action(cx.listener(|this, _: &Escape, window, cx| this.close(window, cx)))
            .child(
                row()
                    .child(Input::new(&self.query).appearance(false).flex_1().px_3().suffix(match_case))
                    .when_some(self.count(cx), |el, count| el.child(div().px_2().text_sm().text_color(muted).child(count)))
                    .child(buttons::icon_button("find-previous", IconName::ChevronLeft, "Previous Match (Shift+Enter)", cx).on_click(cx.listener(|this, _, _, cx| this.step(false, cx))))
                    .child(buttons::icon_button("find-next", IconName::ChevronRight, "Next Match (Enter)", cx).on_click(cx.listener(|this, _, _, cx| this.step(true, cx))))
                    .when(replaceable, |el| {
                        el.child(
                            buttons::icon_button("find-replace", IconName::Replace, "Replace (Ctrl+H)", cx)
                                .selected(self.replacing)
                                .on_click(cx.listener(|this, _, window, cx| this.toggle_replacing(window, cx))),
                        )
                    })
                    .child(buttons::icon_button("find-close", IconName::Close, "Close (Escape)", cx).on_click(cx.listener(|this, _, window, cx| this.close(window, cx)))),
            )
            .when(self.replacing && replaceable, |el| {
                el.child(
                    row()
                        .border_t_1()
                        .border_color(border)
                        .child(Input::new(&self.replacement).appearance(false).flex_1().px_3())
                        .child(
                            buttons::ghost_button(Button::new("replace-next"), cx)
                                .label("Replace")
                                .small()
                                .on_click(cx.listener(|this, _, window, cx| this.replace(false, window, cx))),
                        )
                        .child(
                            buttons::ghost_button(Button::new("replace-all"), cx)
                                .label("Replace All")
                                .small()
                                .on_click(cx.listener(|this, _, window, cx| this.replace(true, window, cx))),
                        ),
                )
            })
            .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::occurrences;

    #[test]
    fn finds_without_overlaps_ignoring_ascii_case() {
        assert_eq!(occurrences("aaaa", "aa", true), vec![0..2, 2..4]);
        assert_eq!(occurrences("Record recORD", "record", false), vec![0..6, 7..13]);
        assert_eq!(occurrences("Record recORD", "record", true), Vec::<std::ops::Range<usize>>::new());
        assert_eq!(occurrences("înțeles", "țel", false), vec![3..7]);
        assert!(occurrences("abc", "", false).is_empty());
    }
}
