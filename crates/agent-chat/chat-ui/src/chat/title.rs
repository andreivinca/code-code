//! The thread switch as a desktop program shows it in its title bar (code-code's) rather
//! than in the chat's header, since it chooses the thread whose workspace the program
//! shows below as well: a new thread, the active threads' dots and the list of threads.

use gpui_kit::{Context, Entity, IntoElement, Render, Subscription, Window};

use super::ChatView;
use super::active::{Reveal, SwitchPlace};
use crate::theme::Palette;

/// The thread switch of a chat, for a program's title bar.
pub struct TitleSwitch {
    chat: Entity<ChatView>,
    /// Shows the chat, before a new thread or the list shows in it.
    reveal: Reveal,
    _chat_changed: Subscription,
}

impl TitleSwitch {
    /// The switch of `chat`, which from now on leaves it out of its header; `reveal`
    /// shows the chat.
    pub fn new(chat: Entity<ChatView>, reveal: Reveal, cx: &mut Context<Self>) -> Self {
        chat.update(cx, |chat, cx| chat.move_switch_to_title_bar(cx));
        let changed = cx.observe(&chat, |_, _, cx| cx.notify());
        Self {
            chat,
            reveal,
            _chat_changed: changed,
        }
    }
}

impl Render for TitleSwitch {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let reveal = self.reveal.clone();
        self.chat.update(cx, |chat, cx| {
            let p = Palette::of(cx);
            chat.render_thread_switch(SwitchPlace::TitleBar(reveal), &p, cx)
        })
    }
}

impl ChatView {
    /// Show the thread switch in a program's title bar from now on ([`TitleSwitch`]),
    /// not in the header.
    fn move_switch_to_title_bar(&mut self, cx: &mut Context<Self>) {
        self.switch_in_title_bar = true;
        cx.notify();
    }
}
