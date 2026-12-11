//! The find bar of a document (Ctrl+F, and Ctrl+H to replace): it finds text in
//! the open file, above its editor. The editor's own search finds, highlights and
//! steps through the matches; the bar is drawn like the app's other search rows,
//! its inputs filling their rows.

use gpui_kit::component::button::Button;
use gpui_kit::component::input::{EditorState, Escape, Input, InputEvent, InputState};
use gpui_kit::component::{ActiveTheme as _, IconName, Selectable as _, Sizable as _, h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use crate::ui::{buttons, tabs};

pub struct FindBar {
    /// The editor of the document the bar searches.
    editor: Entity<EditorState>,
    query: Entity<InputState>,
    replacement: Entity<InputState>,
    open: bool,
    /// The replace row is shown.
    replacing: bool,
    match_case: bool,
    _subscriptions: Vec<Subscription>,
}

impl FindBar {
    pub fn new(editor: Entity<EditorState>, window: &mut Window, cx: &mut Context<Self>) -> Self {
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
            // The count follows the edits and the steps through the matches.
            cx.observe(&editor, |_, _, cx| cx.notify()),
        ];
        Self { editor, query, replacement, open: false, replacing: false, match_case: false, _subscriptions: subscriptions }
    }

    pub fn is_open(&self) -> bool {
        self.open
    }

    /// Show the bar with the query focused, taking the editor's selection as the query
    /// when it is on one line; `replacing` shows the replace row too.
    pub fn open(&mut self, replacing: bool, window: &mut Window, cx: &mut Context<Self>) {
        let selected = self.editor.read(cx).selected_text().to_string();
        self.open = true;
        self.replacing = replacing && self.editor.read(cx).is_replaceable();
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
        self.editor.update(cx, |editor, cx| {
            editor.close_search(cx);
            editor.focus(window, cx);
        });
        cx.notify();
    }

    fn search(&mut self, cx: &mut Context<Self>) {
        let query = self.query.read(cx).value().to_string();
        let case_insensitive = !self.match_case;
        self.editor.update(cx, |editor, cx| editor.set_search_query(query, case_insensitive, cx));
        cx.notify();
    }

    /// Go to the next match, or the previous one.
    fn step(&mut self, forward: bool, cx: &mut Context<Self>) {
        self.editor.update(cx, |editor, cx| {
            if forward {
                editor.next_search_match(cx);
            } else {
                editor.previous_search_match(cx);
            }
        });
    }

    /// Replace the current match and go to the next one, or replace them `all`.
    fn replace(&mut self, all: bool, window: &mut Window, cx: &mut Context<Self>) {
        let replacement = self.replacement.read(cx).value().to_string();
        self.editor.update(cx, |editor, cx| {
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
        Some(self.editor.read(cx).search_session().matcher.label())
    }
}

impl Render for FindBar {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if !self.open {
            return Empty.into_any_element();
        }
        let (border, muted) = (cx.theme().border, cx.theme().muted_foreground);
        let replaceable = self.editor.read(cx).is_replaceable();
        let row = || h_flex().flex_none().h(tabs::STRIP_HEIGHT).pr_2().gap_0p5();
        let match_case = buttons::label_button("find-match-case", "Aa", "Match Case")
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
                    .child(buttons::icon_button("find-previous", IconName::ChevronLeft, "Previous Match (Shift+Enter)").on_click(cx.listener(|this, _, _, cx| this.step(false, cx))))
                    .child(buttons::icon_button("find-next", IconName::ChevronRight, "Next Match (Enter)").on_click(cx.listener(|this, _, _, cx| this.step(true, cx))))
                    .when(replaceable, |el| {
                        el.child(
                            buttons::icon_button("find-replace", IconName::Replace, "Replace (Ctrl+H)")
                                .selected(self.replacing)
                                .on_click(cx.listener(|this, _, window, cx| this.toggle_replacing(window, cx))),
                        )
                    })
                    .child(buttons::icon_button("find-close", IconName::Close, "Close (Escape)").on_click(cx.listener(|this, _, window, cx| this.close(window, cx)))),
            )
            .when(self.replacing && replaceable, |el| {
                el.child(
                    row()
                        .border_t_1()
                        .border_color(border)
                        .child(Input::new(&self.replacement).appearance(false).flex_1().px_3())
                        .child(
                            buttons::ghost_button(Button::new("replace-next"))
                                .label("Replace")
                                .small()
                                .on_click(cx.listener(|this, _, window, cx| this.replace(false, window, cx))),
                        )
                        .child(
                            buttons::ghost_button(Button::new("replace-all"))
                                .label("Replace All")
                                .small()
                                .on_click(cx.listener(|this, _, window, cx| this.replace(true, window, cx))),
                        ),
                )
            })
            .into_any_element()
    }
}
