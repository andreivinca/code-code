//! A plugin's question to the user (ssh's password prompt) in the palette's place:
//! the same box across the window, with an input for the answer, typed hidden for
//! a secret. The palette's own query box cannot hide what is typed.
//!
//! The box answers the question itself; whoever shows it hears that it was
//! answered or dismissed. Dropping it unanswered declines the question.

use code_code_core::events::Question;
use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::component::{ActiveTheme as _, Icon, IconName, Sizable as _, v_flex};
use gpui_kit::*;

use super::popup;

/// What the box tells whoever shows it.
pub enum QuestionEvent {
    Answered,
    Dismissed,
}

pub struct QuestionBox {
    question: Question,
    input: Entity<InputState>,
    _subscription: Subscription,
}

impl EventEmitter<QuestionEvent> for QuestionBox {}

impl QuestionBox {
    pub fn new(question: Question, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let prompt = question.prompt.trim().to_string();
        let input = cx.new(|cx| InputState::new(window, cx).masked(question.secret).placeholder(prompt));
        let subscription = cx.subscribe_in(&input, window, |this, input, event: &InputEvent, _, cx| {
            if let InputEvent::PressEnter { .. } = event {
                this.question.answer(Some(input.read(cx).unmask_value().to_string()));
                cx.emit(QuestionEvent::Answered);
            }
        });
        Self { question, input, _subscription: subscription }
    }

    pub fn focus(&self, window: &mut Window, cx: &mut App) {
        self.input.focus_handle(cx).focus(window, cx);
    }
}

impl Render for QuestionBox {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let muted = cx.theme().muted_foreground;
        let icon = match self.question.secret {
            true => IconName::EyeOff,
            false => IconName::Info,
        };
        popup::frame("question", cx)
            .w(px(640.))
            .max_w(relative(0.9))
            .capture_key_down(cx.listener(|this, event: &KeyDownEvent, _, cx| {
                if event.keystroke.key == "escape" {
                    cx.stop_propagation();
                    this.question.answer(None);
                    cx.emit(QuestionEvent::Dismissed);
                }
            }))
            .child(
                v_flex()
                    .px_3()
                    .pb_1()
                    .child(div().pt_1().text_xs().text_color(muted).child(self.question.title.clone()))
                    .child(Input::new(&self.input).large().prefix(Icon::new(icon).text_color(muted)).appearance(false).p_0()),
            )
    }
}
