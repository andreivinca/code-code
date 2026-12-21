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
}

impl ThreadNotice {
    fn actions(&self, cx: &App) -> Div {
        h_flex().flex_wrap().gap_2().children(self.actions.iter().enumerate().map(|(ix, action)| {
            let run = action.run.clone();
            buttons::filled_button(Button::new(("thread-notice-action", ix)), cx)
                .label(action.label.clone()).small().max_w_full().on_click(move |_, window, cx| run(window, cx))
        }))
    }

    fn detail(&self, cx: &App) -> Option<Div> {
        (!self.detail.is_empty()).then(|| div().flex_none().text_color(cx.theme().muted_foreground).child(self.detail.clone()))
    }

    /// Centred in the editor area or, with the editors hidden, the right panel.
    pub(super) fn panel(&self, cx: &App) -> Div {
        let text = v_flex()
            .id("thread-notice")
            .min_w_0()
            .max_h_full()
            .overflow_y_scroll()
            .gap_2()
            .max_w(px(520.))
            .child(div().flex_none().text_lg().child(self.title.clone()))
            .children(self.detail(cx))
            .child(self.actions(cx).flex_none().pt_2());
        h_flex().min_w_0().h_full().p_3().overflow_hidden().justify_center().bg(cx.theme().background).child(text)
    }

    /// Both workspace panels are hidden. Keep the actions available below the chat.
    pub(super) fn banner(&self, cx: &App) -> Div {
        let text = v_flex()
            .id("thread-notice-banner")
            .flex_1().min_w_0().max_h(px(100.)).overflow_y_scroll()
            .child(div().flex_none().child(self.title.clone()))
            .children(self.detail(cx));
        h_flex()
            .flex_none().gap_3().px_3().py_2()
            .border_t_1().border_color(cx.theme().border)
            .child(text)
            .child(self.actions(cx))
    }
}
