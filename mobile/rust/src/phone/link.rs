//! Opening the thread a link names, or the inbox: what a notification of a machine's opens
//! when tapped ([`code_code_core::phone_notifications`]). The machine may still be connecting, the app
//! having started for the link: the inbox shows meanwhile, and stays when no machine has
//! the thread.

use code_code_core::phone_notifications::{INBOX_LINK, linked_thread};
use gpui_kit::{Context, Window};
use loft_protocol::ThreadId;

use super::{Ask, Phone};

impl Phone {
    /// Open the inbox, or the thread `link` names, once its machine says it has it.
    pub fn open_link(&mut self, link: &str, window: &mut Window, cx: &mut Context<Self>) {
        let thread = linked_thread(link).map(|thread| ThreadId(thread.to_owned()));
        if thread.is_none() && link != INBOX_LINK {
            tracing::warn!("a link that opens nothing was left alone");
            return;
        }
        self.uncover(window, cx);
        self.close_drawer(cx);
        if !self.shows_inbox() {
            self.ask(Ask::Inbox, window, cx);
        }
        self.linked = thread;
        self.open_linked(window, cx);
    }

    /// Show the thread a link is to open, if a machine has it by now.
    pub(super) fn open_linked(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(thread) = self.linked.clone() else {
            return;
        };
        if let Some(chat) = self.agents.read(cx).chat_of(&thread, cx) {
            self.linked = None;
            self.show_thread(chat.place, thread, window, cx);
        }
    }
}
