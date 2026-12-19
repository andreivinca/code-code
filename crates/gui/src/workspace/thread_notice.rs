//! What a project's view shows in place of its editors, terminals and side panel while
//! the thread its chat shows has no workspace to show yet: one whose worktree is made
//! when its first message is sent, or one whose workspace cannot be opened. The
//! project's own files are not offered beside it, so nothing typed lands in them by
//! mistake.

use std::rc::Rc;

use gpui_kit::component::button::Button;
use gpui_kit::component::{ActiveTheme as _, Sizable as _, h_flex, v_flex};
use gpui_kit::*;

use super::WorkspaceView;
use crate::ui::buttons;

/// What shows in place of a project's editors while its chat shows a thread whose
/// workspace cannot show.
pub struct ThreadNotice {
    pub title: SharedString,
    pub detail: SharedString,
    /// What can be done about it, as buttons, in order.
    pub actions: Vec<NoticeAction>,
}

/// What a button of a [`ThreadNotice`] does when clicked.
pub type NoticeRun = Rc<dyn Fn(&mut Window, &mut App)>;

/// A button of a [`ThreadNotice`].
pub struct NoticeAction {
    pub label: SharedString,
    pub run: NoticeRun,
}

impl WorkspaceView {
    /// Show `notice` in place of the editors, terminals and side panel, or them again
    /// for `None`.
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
        let actions = notice.actions.iter().enumerate().map(|(ix, action)| {
            let run = action.run.clone();
            buttons::filled_button(Button::new(("thread-notice-action", ix)), cx).label(action.label.clone()).small().on_click(move |_, window, cx| run(window, cx))
        });
        let text = v_flex()
            .gap_2()
            .max_w(px(520.))
            .child(div().text_lg().child(notice.title.clone()))
            .child(div().text_color(cx.theme().muted_foreground).child(notice.detail.clone()))
            .child(h_flex().gap_2().pt_2().children(actions));
        h_flex().flex_1().min_w_0().h_full().justify_center().items_center().bg(cx.theme().background).child(text)
    }
}
