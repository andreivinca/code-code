//! The results of a query that ran, under its text in its own tab: a tab for each result
//! (a grid of rows, or the messages), the one shown, and a button that closes them.

use code_code_core::events::DocumentId;
use code_code_core::plugin::view::ViewBody;
use code_code_core::workspace::{Command, ResultView, TabList, ViewTarget};
use gpui_kit::assets::IconName;
use gpui_kit::component::tooltip::Tooltip;
use gpui_kit::component::{ActiveTheme as _, Icon, Sizable as _, h_flex, v_flex};
use gpui_kit::*;

use super::{TabKind, TabStrip, WorkspaceView};
use crate::theme;
use crate::ui::buttons;
use crate::ui::tabs::{self, TabColors};

impl WorkspaceView {
    /// The results of document `id`'s run: their tabs over the one shown; `None` before it
    /// runs and once they are closed.
    pub(super) fn render_query_results(&self, id: DocumentId, cx: &mut Context<Self>) -> Option<AnyElement> {
        let (tabs, shown) = {
            let workspace = self.model.read();
            let results = workspace.document(id)?.results();
            let shown = results.active()?.id;
            (self.render_result_tabs(id, results, cx), shown)
        };
        let colors = TabColors::new(cx);
        let strip = TabStrip { workspace: self.model.id(), kind: TabKind::Results };
        let close = buttons::icon_button("close-results", gpui_kit::component::IconName::Close, "Close the Results", cx)
            .on_click(cx.listener(move |this, _, window, cx| this.send(Command::CloseResults { id }, window, cx)));
        Some(
            v_flex()
                .size_full()
                .bg(cx.theme().background)
                .child(
                    h_flex()
                        .h(tabs::STRIP_HEIGHT)
                        .flex_none()
                        .pr_1()
                        .bg(colors.strip)
                        .child(tabs::strip("result-tabs", strip).flex_1().min_w_0().children(tabs))
                        .child(div().flex_none().child(close)),
                )
                .child(div().flex_1().min_h_0().children(self.plugin_views.at(ViewTarget::Result(shown))))
                .into_any_element(),
        )
    }

    /// A tab for each of `results` of document `id`'s run: a table, or lines for the
    /// messages, red for one that failed; its title, with its status in its tooltip.
    fn render_result_tabs(&self, id: DocumentId, results: &TabList<ResultView>, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let colors = TabColors::new(cx);
        results
            .iter()
            .enumerate()
            .map(|(ix, result)| {
                let view = &result.view;
                let active = results.active_index() == Some(ix);
                let icon = match view.body {
                    ViewBody::Grid(_) => IconName::Table,
                    ViewBody::Text(_) => IconName::ScrollText,
                };
                let color = match view.error {
                    Some(_) => rgb(theme::ERROR).into(),
                    None => colors.muted,
                };
                let tooltip = SharedString::from(format!("{} · {}", view.title, view.error.as_deref().unwrap_or(&view.status)));
                tabs::tab(("result-tab", ix), format!("result-tab-{ix}").into(), active, colors)
                    .child(Icon::new(icon).xsmall().text_color(color))
                    .child(div().max_w(px(220.)).truncate().child(view.title.clone()))
                    .tooltip(move |window, cx| Tooltip::new(tooltip.clone()).build(window, cx))
                    .on_click(cx.listener(move |this, _, window, cx| this.send(Command::SelectResult { id, ix }, window, cx)))
                    .into_any_element()
            })
            .collect()
    }
}
