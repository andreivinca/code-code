//! The panel on the right: the Solution Explorer, Search and Changes, as tabs.

use std::rc::Rc;

use gpui_kit::component::tooltip::Tooltip;
use gpui_kit::component::{ActiveTheme as _, h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use super::WorkspaceView;
use super::actions::{FindInFiles, ShowChanges, ShowExplorer};
use crate::theme;

/// Height of the row of tab labels.
const TAB_ROW_HEIGHT: Pixels = px(38.);

/// The tabs of the right-hand panel.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum RightTab {
    Explorer,
    Search,
    Changes,
}

impl RightTab {
    /// How the state file names the tab.
    pub(super) fn name(self) -> &'static str {
        match self {
            RightTab::Explorer => "explorer",
            RightTab::Search => "search",
            RightTab::Changes => "changes",
        }
    }

    /// The tab the state file names `name`.
    pub(super) fn named(name: &str) -> Option<Self> {
        [RightTab::Explorer, RightTab::Search, RightTab::Changes].into_iter().find(|tab| tab.name() == name)
    }
}

impl WorkspaceView {
    /// The right side: Solution Explorer, Search and (in a git repository) Changes, as tabs.
    pub(super) fn render_right_panel(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme();
        let (sidebar, border, foreground, muted) = (theme.sidebar, theme.border, theme.foreground, theme.muted_foreground);
        let changes = self.changes.as_ref().map(|(c, _)| c.clone()).filter(|c| c.read(cx).is_repo());
        let change_count = changes.as_ref().map(|c| c.read(cx).count()).unwrap_or(0);
        let current = match self.right_tab {
            RightTab::Changes if changes.is_none() => RightTab::Explorer,
            tab => tab,
        };

        let mut panels = vec![
            (RightTab::Explorer, "Explorer", SharedString::from(self.explorer_title()), None, Rc::new(ShowExplorer) as Rc<dyn Action>),
            (RightTab::Search, "Search", SharedString::from("Search"), None, Rc::new(FindInFiles)),
        ];
        if changes.is_some() {
            panels.push((RightTab::Changes, "Changes", SharedString::from("Changes"), (change_count > 0).then_some(change_count), Rc::new(ShowChanges)));
        }
        let tab_row: Vec<_> = panels
            .into_iter()
            .map(|(which, label, tooltip, count, action)| {
                let active = which == current;
                h_flex()
                    .id(SharedString::from(format!("right-tab-{label}")))
                    .relative()
                    .flex_none()
                    .h_full()
                    .px(px(9.))
                    .gap(px(6.))
                    .cursor_pointer()
                    .text_sm()
                    .text_color(if active { foreground } else { muted })
                    .when(!active, |el| el.hover(|s| s.text_color(foreground)))
                    .child(label)
                    .when_some(count, |el, n| el.child(count_pill(n)))
                    .when(active, |el| {
                        el.child(div().absolute().bottom_0().left(px(8.)).right(px(8.)).h(px(2.)).rounded_full().bg(rgb(theme::ACCENT)))
                    })
                    .tooltip(move |window, cx| Tooltip::new(tooltip.clone()).action(action.as_ref(), None).build(window, cx))
                    .on_click(cx.listener(move |this, _, window, cx| this.show_right_tab(which, window, cx)))
            })
            .collect();
        let body = match (current, changes) {
            (RightTab::Search, _) => self.search.clone().into_any_element(),
            (RightTab::Changes, Some(changes)) => changes.into_any_element(),
            _ => self.render_explorer(cx).into_any_element(),
        };
        v_flex()
            .size_full()
            .bg(sidebar)
            .border_l_1()
            .border_color(border)
            .child(
                h_flex()
                    .id("right-tabs")
                    .h(TAB_ROW_HEIGHT)
                    .flex_none()
                    .px_1()
                    .border_b_1()
                    .border_color(border)
                    .overflow_x_scroll()
                    .children(tab_row),
            )
            .child(div().flex_1().min_h_0().child(body))
    }

    pub(super) fn show_right_tab(&mut self, tab: RightTab, window: &mut Window, cx: &mut Context<Self>) {
        self.set_right_tab(tab);
        match tab {
            RightTab::Search => self.search.update(cx, |s, cx| s.focus(None, window, cx)),
            RightTab::Changes => {
                if let Some((changes, _)) = &self.changes {
                    changes.update(cx, |c, cx| c.refresh(cx));
                }
            }
            RightTab::Explorer => {}
        }
        cx.notify();
    }

    /// Make `tab` the one shown, with the panel, and remember it: saved with the next
    /// state write, and projects opened later start on it too.
    fn set_right_tab(&mut self, tab: RightTab) {
        self.right_tab = tab;
        let mut state = self.state.borrow_mut();
        state.right_panel_tab = Some(tab.name().to_string());
        state.right_panel_hidden = false;
    }

    /// Whether the right panel is shown.
    pub(super) fn right_panel_visible(&self) -> bool {
        !self.state.borrow().right_panel_hidden
    }

    /// Show the right panel, or hide it; saved with the next state write.
    pub(super) fn toggle_right_panel(&mut self, cx: &mut Context<Self>) {
        let mut state = self.state.borrow_mut();
        state.right_panel_hidden = !state.right_panel_hidden;
        cx.notify();
    }

    /// Show the Search tab with the query focused.
    pub(super) fn find_in_files(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        // Start from the editor's selection when it is a single line, as VS Code does.
        let active = self.model.read().docs().active().map(|doc| doc.id());
        let selection = active.and_then(|id| self.editors.editor(id)).and_then(|e| {
            let text = e.read(cx).selected_text().to_string();
            (!text.is_empty() && !text.contains('\n')).then_some(text)
        });
        self.set_right_tab(RightTab::Search);
        self.search.update(cx, |s, cx| s.focus(selection, window, cx));
        cx.notify();
    }

    /// Go to the next (or previous) search result.
    pub(super) fn step_search_result(&mut self, forward: bool, cx: &mut Context<Self>) {
        self.search.update(cx, |s, cx| s.step(forward, cx));
    }
}

/// The number of changed files beside the Changes tab's label.
fn count_pill(count: usize) -> Div {
    div()
        .min_w(px(18.))
        .h(px(16.))
        .px(px(5.))
        .flex()
        .items_center()
        .justify_center()
        .rounded_full()
        .bg(rgba(0x8f7fe538))
        .text_color(rgb(0xc4b9ff))
        .text_size(px(10.))
        .child(if count > 99 { "99+".to_string() } else { count.to_string() })
}
