//! The chats' subagents as tabs of the terminal panel, after its terminals: each shows
//! one subagent's prompt, the tools it ran, its messages and its report, in
//! agent-chat's subagent view.

use agent_chat_ui::panel::agent::AgentView;
use code_code_core::workspace::Command;
use gpui_kit::component::tooltip::Tooltip;
use gpui_kit::component::{Icon, IconName, Sizable as _};
use gpui_kit::*;

use super::WorkspaceView;
use crate::theme;
use crate::ui::rem_size::with_rem_size;
use crate::ui::tabs::{self, TabColors};

impl WorkspaceView {
    /// Show `subagent` in its tab of the terminal panel, opening the tab the first time,
    /// and the panel and the editor area with it.
    pub fn show_subagent(&mut self, subagent: Entity<AgentView>, window: &mut Window, cx: &mut Context<Self>) {
        let (thread_id, item_id) = {
            let shown = subagent.read(cx);
            (shown.thread_id.clone(), shown.item_id.clone())
        };
        let open = self.agent_tabs.iter().position(|tab| {
            let tab = tab.read(cx);
            tab.thread_id == thread_id && tab.item_id == item_id
        });
        let ix = match open {
            Some(ix) => ix,
            None => {
                self.agent_tabs.push(subagent);
                self.agent_tabs.len() - 1
            }
        };
        self.shown_agent = Some(ix);
        self.show_editor_area(cx);
        if !self.model.read().bottom_panel_visible() {
            self.send(Command::SetBottomPanelVisible { visible: true }, window, cx);
        }
        cx.notify();
    }

    /// Show the terminal or Debug tab the workspace selected, rather than a subagent's.
    pub(super) fn leave_agent_tab(&mut self, cx: &mut Context<Self>) {
        if self.shown_agent.take().is_some() {
            cx.notify();
        }
    }

    /// Close the subagent tab at `ix`; the subagent goes on in its chat.
    fn close_agent_tab(&mut self, ix: usize, cx: &mut Context<Self>) {
        self.agent_tabs.remove(ix);
        self.shown_agent = match self.shown_agent {
            Some(shown) if shown == ix => None,
            Some(shown) if shown > ix => Some(shown - 1),
            shown => shown,
        };
        cx.notify();
    }

    /// The subagents' tabs, for the terminal panel's strip: a bot, the subagent's title
    /// (whole in its tooltip) and a close button, which the middle button does too.
    pub(super) fn render_agent_tabs(&self, colors: TabColors, cx: &mut Context<Self>) -> Vec<AnyElement> {
        self.agent_tabs
            .iter()
            .enumerate()
            .map(|(ix, tab)| {
                let active = self.shown_agent == Some(ix);
                let title = SharedString::from(tab.read(cx).title(cx));
                let group: SharedString = format!("agent-tab-{ix}").into();
                let close = tabs::close_button(("close-agent-tab", ix), group.clone(), active, colors).on_click(cx.listener(move |this, _, _, cx| {
                    cx.stop_propagation();
                    this.close_agent_tab(ix, cx);
                }));
                let tooltip = title.clone();
                tabs::tab(("agent-tab", ix), group, active, colors)
                    .child(Icon::new(IconName::Bot).xsmall().text_color(colors.muted))
                    .child(div().max_w(px(220.)).truncate().child(title))
                    .child(close)
                    .tooltip(move |window, cx| Tooltip::new(tooltip.clone()).build(window, cx))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.shown_agent = Some(ix);
                        cx.notify();
                    }))
                    .on_mouse_down(MouseButton::Middle, cx.listener(move |this, _, _, cx| this.close_agent_tab(ix, cx)))
                    .into_any_element()
            })
            .collect()
    }

    /// The subagent shown in the terminal panel, at the chats' size; `None` while a
    /// terminal or the Debug tab shows.
    pub(super) fn render_shown_agent(&self) -> Option<AnyElement> {
        let view = self.agent_tabs.get(self.shown_agent?)?.clone();
        Some(with_rem_size(theme::CHAT_REM_SIZE, view).into_any_element())
    }
}
