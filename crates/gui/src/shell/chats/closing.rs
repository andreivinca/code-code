//! Closing a thread of a chat with everything it started, on the machine its agent works
//! on: the code-code there ends the workspace of its own it has, too.

use agent_chat_ui::closing::ThreadCloser;
use code_code_chat::kept::KeptChat;
use gpui_kit::*;
use loft_protocol::ThreadId;

/// Closes the threads of a chat, through the engine.
pub(super) struct ChatCloser(KeptChat);

impl ChatCloser {
    /// Closes the threads of `chat`.
    pub(super) fn new(chat: KeptChat) -> Self {
        Self(chat)
    }
}

impl ThreadCloser for ChatCloser {
    fn close(&self, thread: ThreadId, stop: bool, cx: &mut App) -> Task<anyhow::Result<Vec<String>>> {
        cx.foreground_executor().spawn(self.0.clone().close(thread, stop))
    }
}
