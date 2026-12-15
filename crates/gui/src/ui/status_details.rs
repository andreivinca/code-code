//! A bounded, scrollable view of a complete status message or debugger exception.

use gpui_kit::component::button::Button;
use gpui_kit::component::{ActiveTheme as _, IconName, Sizable as _, h_flex};
use gpui_kit::*;

use super::{buttons, popup};

pub struct Dismissed;

pub struct StatusDetails {
    message: SharedString,
    focus: FocusHandle,
    scroll: ScrollHandle,
}

impl EventEmitter<Dismissed> for StatusDetails {}

impl StatusDetails {
    pub fn new(message: SharedString, cx: &mut Context<Self>) -> Self {
        Self { message, focus: cx.focus_handle(), scroll: ScrollHandle::new() }
    }

    pub fn focus(&self, window: &mut Window, cx: &mut App) {
        self.focus.focus(window, cx);
    }
}

impl Render for StatusDetails {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let viewport = window.viewport_size();
        let width = (viewport.width - px(32.)).max(px(1.)).min(px(760.));
        let height = (viewport.height - px(64.)).max(px(1.)).min(px(360.));
        let theme = cx.theme();
        let (foreground, font) = (theme.foreground, theme.mono_font_family.clone());
        popup::frame("status-details", cx)
            .w(width)
            .h(height)
            .overflow_hidden()
            .text_color(foreground)
            .track_focus(&self.focus)
            .on_key_down(cx.listener(|_, event: &KeyDownEvent, _, cx| {
                if event.keystroke.key == "escape" {
                    cx.stop_propagation();
                    cx.emit(Dismissed);
                }
            }))
            .child(
                h_flex()
                    .h(px(32.))
                    .flex_none()
                    .px_2()
                    .gap_1()
                    .child(div().flex_1().min_w_0().truncate().text_sm().font_weight(FontWeight::SEMIBOLD).child("Status details"))
                    .child(
                        buttons::ghost_button(Button::new("copy-status-details"), cx).xsmall().label("Copy").tooltip("Copy full message").on_click(cx.listener(|this, _, _, cx| {
                            cx.write_to_clipboard(ClipboardItem::new_string(this.message.to_string()));
                        })),
                    )
                    .child(
                        buttons::ghost_button(Button::new("close-status-details"), cx).xsmall().icon(IconName::Close).tooltip("Close (Escape)")
                            .on_click(cx.listener(|_, _, _, cx| cx.emit(Dismissed))),
                    ),
            )
            .child(
                div()
                    .id("status-details-scroll")
                    .flex_1()
                    .min_h_0()
                    .min_w_0()
                    .overflow_scroll()
                    .track_scroll(&self.scroll)
                    .p_2()
                    .font_family(font)
                    .text_xs()
                    .child(div().whitespace_nowrap().child(self.message.clone())),
            )
    }
}
