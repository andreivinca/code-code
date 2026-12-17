//! A subagent of a chat's thread on the whole screen, as the desktop shows
//! one in a tab: its prompt, the tools it ran, its messages and its report.

use agent_chat_ui::panel::agent::AgentView;
use code_code_touch_kit::with_rem_size;
use gpui_kit::component::v_flex;
use gpui_kit::{Context, Entity, EventEmitter, IntoElement, ParentElement as _, Render, Styled as _, Window, div};

use super::project::CHAT_REM_SIZE;
use super::{Ask, PhoneScreen, ui};
use crate::phone::colors::Palette;

/// A subagent's screen.
pub(super) struct SubagentScreen {
    subagent: Entity<AgentView>,
}

impl EventEmitter<Ask> for SubagentScreen {}

impl PhoneScreen for SubagentScreen {}

impl SubagentScreen {
    /// The screen of `subagent`, which follows its work as it goes.
    pub(super) fn new(subagent: Entity<AgentView>, cx: &mut Context<Self>) -> Self {
        cx.observe(&subagent, |_, _, cx| cx.notify()).detach();
        Self { subagent }
    }
}

impl Render for SubagentScreen {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = Palette::of(cx);
        let title = self.subagent.read(cx).title(cx);
        let header = ui::header(Some(ui::back(cx)), title, None, &p);
        v_flex().size_full().child(header).child(div().flex_1().min_h_0().child(with_rem_size(CHAT_REM_SIZE, self.subagent.clone())))
    }
}
