//! What a project's view shows of the thread its chat shows, when there is something to
//! say: in place of its editors, terminals and side panel while the thread has no
//! workspace to show yet (its worktree is made when its first message is sent) or one
//! that cannot be opened, so that nothing typed lands in the project's own files by
//! mistake; above them while a new thread working in the project may still move to a
//! worktree of its own.

use std::rc::Rc;

use gpui_kit::component::button::Button;
use gpui_kit::component::{ActiveTheme as _, Sizable as _, h_flex, v_flex};
use gpui_kit::*;

use super::WorkspaceView;
use crate::ui::buttons;

/// What a project's view says of the thread its chat shows.
pub struct ThreadNotice {
    pub title: SharedString,
    pub detail: SharedString,
    /// What can be done about it, as buttons, in order.
    pub actions: Vec<NoticeAction>,
    /// Whether it shows in place of the editors, terminals and side panel, rather than
    /// in a bar above them.
    pub replaces_editors: bool,
}

/// A button of a [`ThreadNotice`].
pub struct NoticeAction {
    pub label: SharedString,
    pub run: Rc<dyn Fn(&mut App)>,
}

impl WorkspaceView {
    /// Show `notice`, in place of the editors, terminals and side panel or above them as
    /// it says; nothing for `None`.
    pub fn set_notice(&mut self, notice: Option<Rc<ThreadNotice>>, cx: &mut Context<Self>) {
        let same = match (&self.notice, &notice) {
            (Some(shown), Some(notice)) => Rc::ptr_eq(shown, notice),
            (shown, notice) => shown.is_none() && notice.is_none(),
        };
        if !same {
            self.notice = notice;
            cx.notify();
        }
    }

    /// The notice shown in place of the editors, centred.
    pub(super) fn render_notice(&self, notice: &ThreadNotice, cx: &mut Context<Self>) -> Div {
        let text = v_flex()
            .gap_2()
            .max_w(px(520.))
            .child(div().text_lg().child(notice.title.clone()))
            .child(div().text_color(cx.theme().muted_foreground).child(notice.detail.clone()))
            .child(h_flex().gap_2().pt_2().children(Self::notice_buttons(notice, cx)));
        h_flex().flex_1().min_w_0().h_full().justify_center().items_center().bg(cx.theme().background).child(text)
    }

    /// The notice shown in a bar above the editors, `main` under it.
    pub(super) fn render_notice_bar(&self, notice: &ThreadNotice, main: Div, cx: &mut Context<Self>) -> Div {
        let text = h_flex()
            .flex_1()
            .min_w_0()
            .gap_2()
            .child(div().flex_shrink_0().child(notice.title.clone()))
            .child(div().min_w_0().truncate().text_color(cx.theme().muted_foreground).child(notice.detail.clone()));
        let bar = h_flex().w_full().gap_2().px_3().py_1().border_b_1().border_color(cx.theme().border).child(text).children(Self::notice_buttons(notice, cx));
        v_flex().flex_1().min_w_0().h_full().child(bar).child(main.flex_1().min_h_0())
    }

    /// The buttons of `notice`'s actions.
    fn notice_buttons(notice: &ThreadNotice, cx: &App) -> Vec<Button> {
        let buttons = notice.actions.iter().enumerate().map(|(ix, action)| {
            let run = action.run.clone();
            buttons::filled_button(Button::new(("thread-notice-action", ix)), cx).label(action.label.clone()).small().on_click(move |_, _, cx| run(cx))
        });
        buttons.collect()
    }
}
