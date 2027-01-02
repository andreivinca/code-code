//! The panel on the right: the Solution Explorer, Search, Changes and Tests, as tabs; or, for
//! a project whose plugin shows a tree in place of files (a SQL server), that tree.

use std::path::PathBuf;
use std::rc::Rc;

use gpui_kit::component::resizable::resize_handle;
use gpui_kit::component::tooltip::Tooltip;
use gpui_kit::component::{ActiveTheme as _, h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use agent_chat_ui::theme::Palette;
use code_code_chat::changes::Since;
use code_code_core::git::{Change, ChangeKind};
use code_code_core::state::RightPanelTab;
use code_code_core::workspace::Command;
use code_code_touch_kit::count_tag;

use super::WorkspaceView;
use super::actions::{FindInFiles, ShowChanges, ShowExplorer};
use crate::theme;
use crate::ui::{prompts, tabs};

/// How narrow and how wide the right panel can be dragged.
pub(super) const RIGHT_PANEL_WIDTHS: std::ops::Range<Pixels> = px(180.)..px(900.);

/// Dragged while resizing the right panel.
struct RightPanelResize;

impl Render for RightPanelResize {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        Empty
    }
}

/// A tab of the right panel, as its row of labels draws it.
struct RightTab {
    tab: RightPanelTab,
    /// What the tab says, and the end of its element id.
    label: &'static str,
    tooltip: SharedString,
    /// What says that something goes on in the tab, while it does.
    under_way: Option<AnyElement>,
    /// The number beside the label, when there is one to show.
    count: Option<Div>,
    /// The action that shows the tab, for the key in its tooltip.
    action: Option<Rc<dyn Action>>,
}

impl WorkspaceView {
    /// The right side: Solution Explorer, Search, (in a git repository) Changes and (for a
    /// project with test runs, or a command for them) Tests, as tabs.
    fn render_right_panel(&self, cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme();
        let (sidebar, border, foreground, muted) = (theme.sidebar, theme.border, theme.foreground, theme.muted_foreground);
        if self.shows_plugin_tree() {
            return v_flex().size_full().bg(sidebar).border_l_1().border_color(border).child(self.render_plugin_tree(cx)).into_any_element();
        }
        let changes = Some(self.changes.clone()).filter(|c| c.read(cx).is_repo());
        let change_count = changes.as_ref().map(|c| c.read(cx).count()).unwrap_or(0);
        let current = self.right_tab_shown(cx);

        let mut panels = vec![
            RightTab { tab: RightPanelTab::Explorer, label: "Explorer", tooltip: self.explorer_title().into(), under_way: None, count: None, action: Some(Rc::new(ShowExplorer)) },
            RightTab { tab: RightPanelTab::Search, label: "Search", tooltip: "Search".into(), under_way: None, count: None, action: Some(Rc::new(FindInFiles)) },
        ];
        if changes.is_some() {
            let count = (change_count > 0).then(|| count_tag(change_count));
            panels.push(RightTab { tab: RightPanelTab::Changes, label: "Changes", tooltip: "Changes".into(), under_way: None, count, action: Some(Rc::new(ShowChanges)) });
        }
        if self.has_right_tab(RightPanelTab::Tests, cx) {
            let tests = self.tests.read(cx);
            let (failed, under_way) = (tests.failed(), tests.under_way(cx).map(|mark| div().id("tests-under-way").test_support().child(mark).into_any_element()));
            let danger = Palette::of(cx).danger;
            let count = (failed > 0).then(|| count_tag(failed).bg(danger.opacity(0.25)).text_color(danger));
            panels.push(RightTab { tab: RightPanelTab::Tests, label: "Tests", tooltip: "Tests".into(), under_way, count, action: None });
        }
        let tab_row: Vec<_> = panels
            .into_iter()
            .map(|RightTab { tab: which, label, tooltip, under_way, count, action }| {
                let active = which == current;
                let text_color = if active {
                    foreground
                } else {
                    muted
                };
                h_flex()
                    .id(SharedString::from(format!("right-tab-{label}")))
                    .relative()
                    .flex_none()
                    .h_full()
                    .px(px(9.))
                    .gap(px(6.))
                    .cursor_pointer()
                    .text_sm()
                    .text_color(text_color)
                    .when(!active, |el| el.hover(|s| s.text_color(foreground)))
                    .child(label)
                    .children(under_way)
                    .children(count)
                    .when(active, |el| {
                        el.child(div().absolute().bottom_0().left(px(8.)).right(px(8.)).h(px(2.)).rounded_full().bg(rgb(theme::ACCENT)))
                    })
                    .tooltip(move |window, cx| {
                        let tooltip = Tooltip::new(tooltip.clone());
                        match &action {
                            Some(action) => tooltip.action(action.as_ref(), None).build(window, cx),
                            None => tooltip.build(window, cx),
                        }
                    })
                    .on_click(cx.listener(move |this, _, window, cx| this.show_right_tab(which, window, cx)))
                    .test_support()
            })
            .collect();
        let body = match (current, changes) {
            (RightPanelTab::Search, _) => self.search.clone().into_any_element(),
            (RightPanelTab::Changes, Some(changes)) => changes.into_any_element(),
            (RightPanelTab::Tests, _) => self.tests.clone().into_any_element(),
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
                    .h(tabs::STRIP_HEIGHT)
                    .flex_none()
                    .px_1()
                    .border_b_1()
                    .border_color(border)
                    .overflow_x_scroll()
                    .children(tab_row),
            )
            .child(div().flex_1().min_h_0().child(body))
            .into_any_element()
    }

    /// The right panel, which keeps the keyboard while nothing in it takes it.
    pub(super) fn render_focusable_right_panel(&self, cx: &mut Context<Self>) -> AnyElement {
        div().size_full().track_focus(&self.parts_focus.right).child(self.render_right_panel(cx)).into_any_element()
    }

    /// The tab the right panel shows, which agents can choose too.
    fn right_tab(&self) -> RightPanelTab {
        self.state.borrow().window.right_panel_tab()
    }

    /// Whether the right panel has `tab` for this project: outside a git repository there is
    /// no Changes tab, and no Tests tab without runs or a command for them.
    fn has_right_tab(&self, tab: RightPanelTab, cx: &App) -> bool {
        match tab {
            RightPanelTab::Explorer | RightPanelTab::Search => true,
            RightPanelTab::Changes => self.changes.read(cx).is_repo(),
            RightPanelTab::Tests => self.tests.read(cx).has_tests(),
        }
    }

    /// The tab the right panel shows for this project: the Explorer in place of one it has not.
    pub(super) fn right_tab_shown(&self, cx: &App) -> RightPanelTab {
        Some(self.right_tab()).filter(|tab| self.has_right_tab(*tab, cx)).unwrap_or_default()
    }

    /// The tab `by` tabs after the one the right panel shows, among those the project has.
    pub(super) fn right_tab_beside(&self, by: isize, cx: &App) -> RightPanelTab {
        let mut tab = self.right_tab_shown(cx).stepped(by);
        while !self.has_right_tab(tab, cx) {
            tab = tab.stepped(by);
        }
        tab
    }

    pub(super) fn show_right_tab(&mut self, tab: RightPanelTab, window: &mut Window, cx: &mut Context<Self>) {
        self.set_right_tab(tab);
        match tab {
            RightPanelTab::Search => self.search.update(cx, |s, cx| s.focus(None, window, cx)),
            RightPanelTab::Changes => {
                self.changes.update(cx, |c, cx| c.refresh(cx));
            }
            RightPanelTab::Explorer => {}
            RightPanelTab::Tests => self.find_tests_shown(cx),
        }
        cx.notify();
    }

    /// Have the project's tests found while the Tests tab shows, when that is done unasked.
    pub(super) fn find_tests_shown(&mut self, cx: &mut Context<Self>) {
        if self.shown && self.right_panel_visible() && self.right_tab_shown(cx) == RightPanelTab::Tests {
            self.tests.update(cx, |tests, cx| tests.find_unasked(cx));
        }
    }

    /// Show the Changes tab, with the file at `path` selected and its diff open; the
    /// first file when `path` is `None` or not among the changes.
    /// It shows the changes since `since`.
    pub fn show_changes(&mut self, since: Since, path: Option<PathBuf>, cx: &mut Context<Self>) {
        self.set_right_tab(RightPanelTab::Changes);
        self.changes.update(cx, |changes, cx| changes.show_change(since, path, cx));
        cx.notify();
    }

    /// Revert `changes` once the user says so, then read the changes again.
    pub(super) fn revert_changes(&mut self, changes: Vec<Change>, window: &mut Window, cx: &mut Context<Self>) {
        let name = match changes.as_slice() {
            [change] => format!("'{}'", change.rel.rsplit('/').next().unwrap_or(&change.rel)),
            changes => format!("{} files", changes.len()),
        };
        let deletes = changes.iter().any(|change| matches!(change.kind, ChangeKind::Added | ChangeKind::Untracked | ChangeKind::Renamed));
        let answer = prompts::confirm_revert(&name, deletes, window, cx);
        cx.spawn_in(window, async move |this, cx| {
            if !answer.await {
                return;
            }
            let _ = this.update_in(cx, |this, window, cx| {
                this.send_then(Command::RevertGitChanges { changes }, window, cx, |this, _, _, cx| {
                    this.changes.update(cx, |changes, cx| changes.refresh(cx));
                });
            });
        })
        .detach();
    }

    /// Make `tab` the one shown, with the panel, and remember it: saved with the next
    /// state write, and projects opened later start on it too.
    fn set_right_tab(&mut self, tab: RightPanelTab) {
        self.state.borrow_mut().window.show_right_panel_tab(tab);
    }

    /// Whether the right panel is shown.
    pub(super) fn right_panel_visible(&self) -> bool {
        self.state.borrow().window.right_panel_visible()
    }

    /// How wide the right panel is, as it was left.
    pub(super) fn right_panel_width(&self) -> Pixels {
        self.state.borrow().window.right_panel_width.map_or(px(340.), px)
    }

    /// The right panel beside the editor area, or beside a left column that fills the
    /// window while the editor area is hidden: as wide as it was left, and resized by
    /// dragging the divider at its leading edge; remembered.
    pub(super) fn render_sized_right_panel(&self, cx: &mut Context<Self>) -> Stateful<Div> {
        let content = match &self.notice {
            Some(notice) => notice.panel(cx).w_full().into_any_element(),
            None => self.render_focusable_right_panel(cx),
        };
        div()
            .id("right-panel")
            .relative()
            .h_full()
            .w(self.right_panel_width())
            .flex_none()
            .child(content)
            .on_drag_move(cx.listener(|this, e: &DragMoveEvent<RightPanelResize>, _, cx| {
                this.set_right_panel_width(e.bounds.right() - e.event.position.x, cx);
            }))
    }

    /// Make the right panel as wide as `width`, within its limits; saved with the next state write.
    pub(super) fn set_right_panel_width(&mut self, width: Pixels, cx: &mut Context<Self>) {
        let width = width.clamp(RIGHT_PANEL_WIDTHS.start, RIGHT_PANEL_WIDTHS.end);
        self.state.borrow_mut().window.right_panel_width = Some(f32::from(width));
        cx.notify();
    }

    /// Show the right panel, or hide it; saved with the next state write.
    pub(super) fn toggle_right_panel(&mut self, cx: &mut Context<Self>) {
        self.state.borrow_mut().window.toggle_right_panel();
        self.find_tests_shown(cx);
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
        self.set_right_tab(RightPanelTab::Search);
        self.search.update(cx, |s, cx| s.focus(selection, window, cx));
        cx.notify();
    }

    /// Go to the next (or previous) search result.
    pub(super) fn step_search_result(&mut self, forward: bool, cx: &mut Context<Self>) {
        self.search.update(cx, |s, cx| s.step(forward, cx));
    }
}

/// The splitter on the leading edge of the right panel, which the panel follows
/// ([`WorkspaceView::render_sized_right_panel`]).
/// It straddles the edge, so its parent is positioned with its leading edge on the panel's.
pub(super) fn right_panel_splitter() -> impl IntoElement {
    resize_handle::<RightPanelResize, RightPanelResize>("right-panel-resize", Axis::Horizontal)
        .on_drag(RightPanelResize, |_, _, _, cx| cx.new(|_| RightPanelResize))
}
