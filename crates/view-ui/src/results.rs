//! The results of a run, under the text that ran: a tab for each (a grid of rows, or the
//! messages), the one shown, and a button that closes them.

use std::rc::Rc;

use code_code_core::plugin::view::{View, ViewBody};
use gpui_kit::assets::IconName;
use gpui_kit::component::tooltip::Tooltip;
use gpui_kit::component::{Icon, Sizable as _, h_flex, v_flex};
use gpui_kit::*;

use crate::tabs::{self, TabColors};
use crate::{Pointer, buttons, colors};

/// What the tab of a result says of it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ResultTab {
    pub title: String,
    /// Whether it shows rows, else text.
    pub grid: bool,
    /// Its status, or why it failed.
    pub status: String,
    pub failed: bool,
}

impl ResultTab {
    /// The tab of the result `view`.
    pub fn of(view: &View) -> Self {
        Self {
            title: view.title.clone(),
            grid: matches!(view.body, ViewBody::Grid(_)),
            status: view.error.clone().unwrap_or_else(|| view.status.clone()),
            failed: view.error.is_some(),
        }
    }
}

/// What choosing the result of an index does.
type SelectHandler = Rc<dyn Fn(usize, &mut Window, &mut App)>;

/// What closing the results does.
type CloseHandler = Rc<dyn Fn(&mut Window, &mut App)>;

/// The results of a run.
#[derive(IntoElement)]
pub struct ResultsPanel {
    pub tabs: Vec<ResultTab>,
    /// Which of them is shown.
    pub active: Option<usize>,
    pub pointer: Pointer,
    /// The view of the one shown.
    pub shown: Option<AnyElement>,
    /// Show the result of this index.
    pub on_select: SelectHandler,
    /// Close them all.
    pub on_close: CloseHandler,
}

impl RenderOnce for ResultsPanel {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let Self { tabs, active, pointer, shown, on_select, on_close } = self;
        let tab_colors = TabColors::new(cx);
        let (strip_height, tab_height) = pointer.tab_heights();
        let tabs = tabs.into_iter().enumerate().map(|(ix, result)| {
            let select = on_select.clone();
            result_tab(ix, result, active == Some(ix), tab_colors).h(tab_height).on_click(move |_, window, cx| select(ix, window, cx)).test_support()
        });
        let close = pointer
            .sized_icon(buttons::icon_button("close-results", gpui_kit::component::IconName::Close, "Close the Results", cx))
            .on_click(move |_, window, cx| on_close(window, cx));
        v_flex()
            .size_full()
            .bg(tab_colors.active)
            .child(
                h_flex()
                    .h(strip_height)
                    .flex_none()
                    .pr_1()
                    .bg(tab_colors.strip)
                    .child(tabs::strip("result-tabs").flex_1().min_w_0().children(tabs))
                    .child(div().flex_none().child(close)),
            )
            .child(div().flex_1().min_h_0().children(shown))
    }
}

/// The tab of `result`, the one at `ix`: a table, or lines for the messages, red for one
/// that failed; its title, with its status in its tooltip.
fn result_tab(ix: usize, result: ResultTab, active: bool, tab_colors: TabColors) -> Stateful<Div> {
    let icon = match result.grid {
        true => IconName::Table,
        false => IconName::ScrollText,
    };
    let color = match result.failed {
        true => rgb(colors::ERROR).into(),
        false => tab_colors.muted,
    };
    let tooltip = SharedString::from(format!("{} · {}", result.title, result.status));
    tabs::tab(("result-tab", ix), format!("result-tab-{ix}").into(), active, tab_colors)
        .child(Icon::new(icon).xsmall().text_color(color))
        .child(div().max_w(px(220.)).truncate().child(result.title))
        .tooltip(move |window, cx| Tooltip::new(tooltip.clone()).build(window, cx))
}
