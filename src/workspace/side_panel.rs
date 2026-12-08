//! The panel on the right: the Solution Explorer, Search and Changes, as tabs.

use std::rc::Rc;

use gpui_kit::component::button::Button;
use gpui_kit::component::tooltip::Tooltip;
use gpui_kit::component::{ActiveTheme as _, Icon, IconName, Sizable as _, h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use super::Workspace;
use super::actions::{FindInFiles, ShowChanges, ShowExplorer};
use crate::ui::buttons;
use crate::ui::tabs::{self, TabColors};

/// The tabs of the right-hand panel.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum RightTab {
    Explorer,
    Search,
    Changes,
}

impl Workspace {
    /// The right side: Solution Explorer, Search and (in a git repository) Changes, as tabs.
    pub(super) fn render_right_panel(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme();
        let (sidebar, border, muted, primary, primary_fg) = (theme.sidebar, theme.border, theme.muted_foreground, theme.primary, theme.primary_foreground);
        let colors = TabColors { active: sidebar, ..TabColors::new(cx) };
        let changes = self.changes.as_ref().map(|(c, _)| c.clone()).filter(|c| c.read(cx).is_repo());
        let change_count = changes.as_ref().map(|c| c.read(cx).count()).unwrap_or(0);
        let current = if changes.is_none() && self.right_tab == RightTab::Changes { RightTab::Explorer } else { self.right_tab };

        let mut panels = vec![
            (RightTab::Explorer, "Solution Explorer", Icon::new(IconName::FolderOpen), None, Rc::new(ShowExplorer) as Rc<dyn Action>),
            (RightTab::Search, "Search", Icon::new(IconName::Search), None, Rc::new(FindInFiles)),
        ];
        if changes.is_some() {
            panels.push((RightTab::Changes, "Changes", Icon::new(gpui_kit::assets::IconName::GitBranch), (change_count > 0).then_some(change_count), Rc::new(ShowChanges)));
        }
        // Square, icon-only tabs; the name is in the tooltip, the shortcut too.
        let tab_row = panels.into_iter().map(|(which, label, icon, badge, action)| {
            let active = which == current;
            tabs::tab(SharedString::from(format!("right-tab-{label}")), format!("right-tab-{label}").into(), active, colors)
                .w(tabs::TAB_HEIGHT + px(6.))
                .px_0()
                .justify_center()
                .child(icon.small().text_color(if active { colors.fg } else { muted }))
                .when_some(badge, |el, n| {
                    el.child(
                        div()
                            .absolute()
                            .top(px(2.))
                            .right(px(1.))
                            .min_w(px(14.))
                            .h(px(14.))
                            .px(px(3.))
                            .flex()
                            .items_center()
                            .justify_center()
                            .rounded_full()
                            .bg(primary)
                            .text_color(primary_fg)
                            .text_size(px(9.))
                            .child(if n > 99 { "99+".to_string() } else { n.to_string() }),
                    )
                })
                .tooltip(move |window, cx| Tooltip::new(label).action(action.as_ref(), None).build(window, cx))
                .on_click(cx.listener(move |this, _, window, cx| this.show_right_tab(which, window, cx)))
        });
        let tab_row: Vec<_> = tab_row.collect();
        let explorer_buttons = (current == RightTab::Explorer).then(|| {
            h_flex()
                .flex_none()
                .px_1()
                .gap_0p5()
                .child(
                    buttons::ghost_button(Button::new("sync-explorer"))
                        .icon(IconName::ArrowLeft)
                        .xsmall()
                        .tooltip("Sync with Active Document (Ctrl+[)")
                        .on_click(cx.listener(|this, _, _, cx| this.reveal_active_doc(cx))),
                )
                .child(
                    buttons::ghost_button(Button::new("refresh-explorer"))
                        .icon(IconName::RefreshCw)
                        .xsmall()
                        .tooltip("Refresh")
                        .on_click(cx.listener(|this, _, _, cx| this.rescan_tree(false, cx))),
                )
        });
        let body = match (current, changes) {
            (RightTab::Search, _) => self.search.clone().into_any_element(),
            (RightTab::Changes, Some(changes)) => changes.into_any_element(),
            _ => self.render_explorer(cx).into_any_element(),
        };
        v_flex()
            .size_full()
            .bg(sidebar)
            .border_l_1()
            // Its tab strip has the title bar's color; the line keeps the two apart.
            .border_t_1()
            .border_color(border)
            .child(
                h_flex()
                    .h(tabs::TAB_HEIGHT + px(6.))
                    .flex_none()
                    .bg(colors.strip)
                    .child(tabs::strip("right-tabs").flex_1().min_w_0().children(tab_row))
                    .children(explorer_buttons),
            )
            .child(div().flex_1().min_h_0().child(body))
    }

    pub(super) fn show_right_tab(&mut self, tab: RightTab, window: &mut Window, cx: &mut Context<Self>) {
        self.right_tab = tab;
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

    /// Show the Search tab with the query focused.
    pub(super) fn find_in_files(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        // Start from the editor's selection when it is a single line, as VS Code does.
        let selection = self.docs.active_editor().and_then(|e| {
            let text = e.read(cx).selected_text().to_string();
            (!text.is_empty() && !text.contains('\n')).then_some(text)
        });
        self.right_tab = RightTab::Search;
        self.search.update(cx, |s, cx| s.focus(selection, window, cx));
        cx.notify();
    }

    /// Go to the next (or previous) search result.
    pub(super) fn step_search_result(&mut self, forward: bool, cx: &mut Context<Self>) {
        self.search.update(cx, |s, cx| s.step(forward, cx));
    }
}
