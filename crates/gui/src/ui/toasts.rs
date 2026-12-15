//! Errors shown in the window's bottom right corner, until the user dismisses them.
//! Drawn here rather than as the design system's notifications, whose close button
//! is too small to hit and shows only on hover.

use gpui_kit::component::{ActiveTheme as _, Icon, IconName, h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use crate::ui::{buttons, popup};

/// The errors shown, newest last.
#[derive(Default)]
pub struct Toasts {
    shown: Vec<Toast>,
    /// The id of the next toast.
    next: usize,
}

/// One error shown.
struct Toast {
    id: usize,
    title: SharedString,
    message: SharedString,
}

impl Toasts {
    /// Show `message` under `title` until the user dismisses it. The same error shown
    /// again replaces the one there.
    pub fn show_error(&mut self, title: &str, message: &str, cx: &mut Context<Self>) {
        self.shown.retain(|toast| toast.title != title || toast.message != message);
        self.shown.push(Toast { id: self.next, title: title.to_string().into(), message: message.to_string().into() });
        self.next += 1;
        cx.notify();
    }

    fn dismiss(&mut self, id: usize, cx: &mut Context<Self>) {
        self.shown.retain(|toast| toast.id != id);
        cx.notify();
    }
}

impl Render for Toasts {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme();
        let (popover, border, muted, danger) = (theme.popover, theme.border, theme.muted_foreground, theme.danger);
        let toasts: Vec<Div> = self
            .shown
            .iter()
            .map(|toast| {
                let id = toast.id;
                h_flex()
                    .occlude()
                    .items_start()
                    .gap_3()
                    .py_2()
                    .pl_4()
                    .pr_2()
                    .bg(popover)
                    .border_1()
                    .border_color(border)
                    .rounded(popup::RADIUS)
                    .shadow_lg()
                    .child(div().pt_1p5().child(Icon::new(IconName::CircleX).text_color(danger)))
                    .child(
                        v_flex()
                            .flex_1()
                            .min_w_0()
                            .py_1()
                            .text_sm()
                            .child(div().font_weight(FontWeight::SEMIBOLD).child(toast.title.clone()))
                            .when(!toast.message.is_empty(), |el| el.child(div().text_color(muted).child(toast.message.clone()))),
                    )
                    .child(buttons::icon_button(("dismiss-toast", id), IconName::Close, "Dismiss", cx).on_click(cx.listener(move |this, _, _, cx| this.dismiss(id, cx))))
            })
            .collect();
        v_flex().absolute().bottom_3().right_3().w(px(420.)).gap_2().children(toasts)
    }
}
