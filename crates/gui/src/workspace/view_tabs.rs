//! A plugin's views as tabs of the terminal panel, after its terminals (a query's
//! results and messages): each shows its grid or text.

use code_code_core::plugin::view::ViewBody;
use code_code_core::workspace::{Command, ViewTarget};
use gpui_kit::assets::IconName;
use gpui_kit::component::tooltip::Tooltip;
use gpui_kit::component::{Icon, Sizable as _};
use gpui_kit::*;

use super::WorkspaceView;
use crate::theme;
use crate::ui::tabs::{self, TabColors};

impl WorkspaceView {
    /// The views' tabs, for the terminal panel's strip: a table, or lines for text, red
    /// for one that failed; the view's title (with its status in its tooltip) and a close
    /// button, which the middle button does too.
    pub(super) fn render_view_tabs(&self, colors: TabColors, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let workspace = self.model.read();
        let shown = workspace.view_tab_shown() && self.shown_agent.is_none();
        let views = workspace.panel_views();
        views
            .iter()
            .enumerate()
            .map(|(ix, panel)| {
                let active = shown && views.active_index() == Some(ix);
                let group: SharedString = format!("view-tab-{ix}").into();
                let close = tabs::close_button(("close-view-tab", ix), group.clone(), active, colors).on_click(cx.listener(move |this, _, window, cx| {
                    cx.stop_propagation();
                    this.send(Command::ClosePanelView { ix }, window, cx);
                }));
                let icon = match panel.view.body {
                    ViewBody::Grid(_) => IconName::Table,
                    ViewBody::Text(_) => IconName::ScrollText,
                };
                let color = match panel.view.error {
                    Some(_) => rgb(theme::ERROR).into(),
                    None => colors.muted,
                };
                let tooltip = SharedString::from(format!("{} · {}", panel.view.title, panel.view.error.as_deref().unwrap_or(&panel.view.status)));
                tabs::tab(("view-tab", ix), group, active, colors)
                    .child(Icon::new(icon).xsmall().text_color(color))
                    .child(div().max_w(px(220.)).truncate().child(panel.view.title.clone()))
                    .child(close)
                    .tooltip(move |window, cx| Tooltip::new(tooltip.clone()).build(window, cx))
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.leave_agent_tab(cx);
                        this.send(Command::SelectPanelView { ix }, window, cx);
                    }))
                    .on_mouse_down(MouseButton::Middle, cx.listener(move |this, _, window, cx| this.send(Command::ClosePanelView { ix }, window, cx)))
                    .into_any_element()
            })
            .collect()
    }

    /// The view shown in the terminal panel; `None` while a terminal, the Debug tab or a
    /// subagent shows.
    pub(super) fn render_shown_view(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let id = {
            let workspace = self.model.read();
            if !workspace.view_tab_shown() || self.shown_agent.is_some() {
                return None;
            }
            workspace.panel_views().active()?.id
        };
        Some(self.render_view(ViewTarget::Panel(id), cx))
    }
}
