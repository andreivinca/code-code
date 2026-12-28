//! The title bar: the main menu, the switch for all active project threads
//! (which chooses the workspace below as well), the document tabs and the run toolbar.

use agent_chat_ui::active::DotState;
use agent_chat_ui::chat::thread_buttons;
use agent_chat_ui::theme::Palette;
use agent_chat_ui::workspace::ShowActiveThreads;
use code_code_touch_kit::with_rem_size;
use gpui_kit::component::button::Button;
use gpui_kit::component::{Icon, Sizable as _, TitleBar, h_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use super::layout::ColumnWidth;
use super::{NewChatThread, WorkspaceView};
use crate::shell::ProjectThreads;
use crate::theme;

/// The room the first part of the title bar leaves for the window's traffic lights on macOS.
const TRAFFIC_LIGHTS: Pixels = px(80.);

impl WorkspaceView {
    pub(super) fn render_title_bar(&self, cx: &mut Context<Self>) -> impl IntoElement {
        // The left column has one part at the top, as wide as it is, so it runs from the
        // top of the window to the bottom. The main menu and the thread switch are in it;
        // with every panel of the column hidden, the menu before the document tabs and the
        // switch before the run toolbar.
        let menu = self.render_main_menu(cx);
        let switch = self.render_title_switch(cx);
        let column_width = self.column_width(&self.panels.column(cx));
        let (column, menu, switch) = match column_width {
            Some(width) => (Some(self.render_left_part(width, menu, switch)), None, None),
            None => (None, Some(menu), switch),
        };
        let doc_tabs = (self.notice.is_none() && self.editor_area_visible()).then(|| self.render_doc_tabs(cx)).flatten();
        let rest = self
            .size_beside_column(column_width, h_flex())
            .relative()
            .h_full()
            .items_center()
            .child(div().flex_1().min_w_0().h_full().overflow_hidden().children(doc_tabs))
            .children(switch.map(|switch| switch.flex_shrink_0().px_2()))
            .children(self.notice.is_none().then(|| self.render_toolbar(cx)))
            .child(self.toolbar_fit.measure(|fit| &fit.rest));
        // No bottom border: the left part joins the panels below, the active tab the editor.
        TitleBar::new().pl_0().border_b_0().child(
            h_flex()
                // Laid over the bar rather than in it: the bar grows to hold all its content,
                // so in it, tabs that don't fit would push the toolbar and the window's buttons
                // out of the window.
                .absolute()
                .inset_0()
                .items_center()
                // Never over the window's buttons, after it.
                .overflow_hidden()
                .child(self.toolbar_fit.measure(|fit| &fit.bar))
                .children(column)
                .children(menu.map(|menu| {
                    h_flex().h_full().flex_none().px_2().when(cfg!(target_os = "macos"), |el| el.pl(TRAFFIC_LIGHTS)).child(menu)
                }))
                .child(rest),
        )
    }

    /// The part of the title bar above the left column, as wide as it, holding the main
    /// menu, leaving room for the traffic lights on macOS, and the thread switch at its
    /// right end.
    fn render_left_part(&self, width: ColumnWidth, menu: AnyElement, switch: Option<Div>) -> Div {
        width
            .apply(h_flex())
            .h_full()
            .px_2()
            .gap_2()
            .when(cfg!(target_os = "macos"), |el| el.pl(TRAFFIC_LIGHTS))
            .child(div().flex_none().child(menu))
            .child(div().flex_1())
            .children(switch)
    }

    /// Keep the count beside the thread buttons in both title bar layouts.
    fn render_title_switch(&self, cx: &mut Context<Self>) -> Option<Div> {
        let threads = self.panels.threads.read(cx);
        let (agents, dots) = (threads.working(cx), threads.switch_dots(cx));
        let switch = dots.map(|dots| Self::render_thread_buttons(&dots, cx));
        if agents == 0 && switch.is_none() {
            return None;
        }
        Some(h_flex().occlude().min_w_0().gap_2()
            .children((agents > 0).then(|| {
                h_flex()
                    .id("working-agents")
                    .test_support()
                    .flex_none()
                    .gap_1()
                    .text_sm()
                    .text_color(rgb(code_code_touch_kit::COUNT_TEXT))
                    .child(Icon::new(gpui_kit::assets::IconName::Bot).xsmall())
                    .child(agents.to_string())
            }))
            .children(switch))
    }

    /// The buttons that switch between the threads whose `dots` they show, and start a
    /// new one.
    fn render_thread_buttons(dots: &[DotState], cx: &mut Context<Self>) -> AnyElement {
        let open = |trigger: Button, _: &mut Context<Self>| {
            trigger
                .tooltip("Switch threads (Ctrl+Tab)")
                .on_click(|_, window, cx| window.dispatch_action(Box::new(ShowActiveThreads), cx))
                .into_any_element()
        };
        let create = |button: Button, cx: &mut Context<Self>| {
            button.tooltip_with_action("New thread", &NewChatThread, None).on_click(cx.listener(|this, _, _, cx| {
                this.panels.threads.update(cx, ProjectThreads::create);
            }))
        };
        let buttons = thread_buttons(dots, false, false, &Palette::of(cx), open, create, cx);
        with_rem_size(theme::CHAT_REM_SIZE, buttons).into_any_element()
    }
}
