//! The folders other than its own a chat's threads work in, which the engine remembers
//! ([`KeptChat`]) and the window asks the user for.

use agent_chat_ui::store::OtherFolders;
use code_code_chat::kept::KeptChat;
use gpui_kit::*;
use loft_protocol::ThreadId;

use crate::shell::Shell;

/// The threads a chat started in other folders than its own, which it lists with its
/// own; the window asks for those folders.
pub(super) struct ChatFolders {
    pub(super) shell: WeakEntity<Shell>,
    pub(super) chat: KeptChat,
}

impl OtherFolders for ChatFolders {
    fn has(&self, thread: &ThreadId) -> bool {
        self.chat.elsewhere().contains(&thread.0)
    }

    fn add(&self, thread: &ThreadId) {
        self.chat.add_elsewhere(thread);
    }

    fn choose(&self, window: &mut Window, cx: &mut App) -> Task<Option<String>> {
        let machine = self.chat.machine().as_deref();
        let Ok(choosing) = self.shell.update(cx, |shell, cx| shell.choose_folder(machine, window, cx)) else {
            return Task::ready(None);
        };
        cx.spawn(async move |_| choosing.await.map(|folder| folder.to_string_lossy().into_owned()))
    }
}
