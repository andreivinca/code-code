//! The banner of a new request, over whichever screen shows but the chat it is in and the
//! inbox, which has it already.

use std::time::Duration;

use code_code_touch_kit::swipe_up_to_dismiss;
use gpui_kit::component::{WindowExt as _, h_flex, v_flex};
use gpui_kit::{
    AnyElement, Context, Div, Entity, FontWeight, InteractiveElement as _, IntoElement, ParentElement as _, Pixels,
    SharedString, Styled as _, Window, deferred, div, px,
};
use gpui_kit_material::components::{ButtonSize, ButtonVariant, MaterialButton, TileScale};
use gpui_material_symbols::Symbol;
use loft_protocol::DecisionKind;

use super::colors::Palette;
use super::requests::{Requests, State, Waiting};
use super::{Phone, ui};

/// The height of the row of a request's approvals.
const APPROVALS_HEIGHT: Pixels = px(48.);

/// The buttons that answer `waiting` where it shows, their ids starting with `id`; `None`
/// for what only its chat answers.
pub(super) fn approval_row<T: 'static>(id: &str, waiting: &Waiting, requests: &Entity<Requests>, cx: &mut Context<T>) -> Option<Div> {
    let buttons: Vec<_> = waiting.offered().map(|decision| {
        let (name, label, variant) = match decision {
            DecisionKind::AllowOnce => ("allow", "Allow once", ButtonVariant::Filled),
            _ => ("session", "Allow for session", ButtonVariant::Tonal),
        };
        let (requests, key) = (requests.clone(), waiting.key.clone());
        MaterialButton::new(SharedString::from(format!("{id}-{name}"))).variant(variant).button_size(ButtonSize::ExtraSmall)
            .disabled(waiting.state == State::Sending).accessibility_label(label).child(label)
            .on_click(cx.listener(move |_, _, _, cx| requests.update(cx, |requests, cx| requests.approve(&key, decision, cx))))
    }).collect();
    (!buttons.is_empty()).then(|| h_flex().h(APPROVALS_HEIGHT).items_center().justify_end().px(px(8.)).gap(px(6.)).children(buttons))
}

impl Phone {
    /// Show the thread of the request `key`, above whatever covers the screen.
    pub(super) fn open_request(&mut self, key: &SharedString, window: &mut Window, cx: &mut Context<Self>) {
        let Some((place, thread)) = self.requests.read(cx).get(key).map(|waiting| (waiting.place.clone(), waiting.thread().clone())) else {
            return;
        };
        self.close_banner(key, cx);
        self.uncover(window, cx);
        self.show_thread(place, thread, window, cx);
    }

    /// Close the dialogs and the sheet over the screen.
    pub(super) fn uncover(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if window.has_active_dialog(cx) {
            window.close_all_dialogs(cx);
        }
        if code_code_touch_kit::has_bottom_sheet(window, cx) {
            code_code_touch_kit::close_bottom_sheet(window, cx);
        }
    }

    fn close_banner(&mut self, key: &SharedString, cx: &mut Context<Self>) {
        self.requests.update(cx, |requests, cx| requests.close_banner(key, cx));
    }

    /// Overlay the current screen without moving its content.
    pub(super) fn notification(&mut self, p: &Palette, window: &mut Window, cx: &mut Context<Self>) -> (Pixels, Option<AnyElement>) {
        // Filter at render time so navigating away can reveal a still-open
        // request without waiting for another event from the host.
        let shown = self.shown_project().and_then(|(_, project)| project.read(cx).shown_thread(cx));
        let listed = self.shows_inbox();
        let requests = self.requests.clone();
        let pending: Vec<_> = requests.read(cx).open().filter(|n| !listed && !n.banner_closed && shown.as_ref() != Some(n.thread())).cloned().collect();
        let Some(n) = pending.first() else {
            self.notice_timer = None;
            return (px(0.), None);
        };
        // Start only when visible. Dropping the task cancels the previous timer.
        if self.notice_timer.as_ref().is_none_or(|(key, _)| key != &n.key) {
            let key = n.key.clone();
            self.notice_timer = Some((key.clone(), cx.spawn(async move |phone, cx| {
                cx.background_executor().timer(Duration::from_secs(5)).await;
                let _ = phone.update(cx, |phone, cx| phone.close_banner(&key, cx));
            })));
        }
        let count = pending.len();
        let kind = n.kind();
        let heading = if count > 1 {
            format!("{kind} (1/{count})")
        } else {
            kind.to_owned()
        };
        let detail = n.detail();
        let open = n.key.clone();
        let body = TileScale::Compact.button("request-open", [true; 4])
            .accessibility_label(format!("{heading}, {}, {}, {detail}", n.source, n.title))
            .flex_1().min_w_0().min_h(px(68.)).h(px(68.)).px(px(12.)).py_0().bg(p.elevated)
            .child(v_flex().flex_1().min_w_0().line_height(px(19.))
                .child(h_flex().gap(px(6.)).text_size(px(12.))
                    .child(div().flex_none().font_weight(FontWeight::SEMIBOLD).text_color(p.warning).child(heading))
                    .child(div().flex_1().min_w_0().truncate().child(n.source.clone())))
                .child(div().truncate().text_size(px(14.)).font_weight(FontWeight::SEMIBOLD).child(n.title.clone()))
                .child(div().truncate().text_size(px(13.)).child(detail)))
            .on_click(cx.listener(move |phone, _, window, cx| phone.open_request(&open, window, cx)));
        let dismiss = n.key.clone();
        let close = ui::round_button("request-dismiss", Symbol::CLOSE, "Dismiss notification", p.elevated)
            .size(p.touch).button_size(ButtonSize::ExtraSmall)
            .on_click(cx.listener(move |phone, _, _, cx| phone.close_banner(&dismiss, cx)));
        let mut card = v_flex().id(n.key.clone()).rounded(px(18.)).bg(p.elevated)
            .child(h_flex().items_center().pr(px(4.)).child(body).child(close));
        let mut height = px(68.);
        if let Some(approvals) = approval_row("request", n, &requests, cx) {
            card = card.child(approvals);
            height += APPROVALS_HEIGHT;
        }
        let key = n.key.clone();
        let surface = swipe_up_to_dismiss(
            key.clone(), height, card.size_full(),
            cx.listener(move |phone, _, _, cx| phone.close_banner(&key, cx)),
            window, cx,
        );
        let banner = div().absolute().top(px(6.)).left(px(8.)).right(px(8.)).h(height)
            .child(deferred(surface).with_priority(100));
        (height + px(12.), Some(banner.into_any_element()))
    }
}
