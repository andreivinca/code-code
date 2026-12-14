//! The threads a chat started in other folders than its own: the engine remembers
//! them, so the chat lists them with its own, and the window asks for those folders.

use agent_chat_ui::store::OtherFolders;
use code_code_core::Ide;
use code_code_core::runtime::Model;
use gpui_kit::*;
use loft_protocol::ThreadId;

use super::Shell;

/// The threads the chat of a folder of a machine started in other folders.
pub(super) struct ChatFolders {
    shell: WeakEntity<Shell>,
    /// The engine, which remembers the threads.
    ide: Model<Ide>,
    /// The machine the chat's agents work on; `None` for this one.
    machine: Option<String>,
    /// The chat's own folder there.
    dir: String,
}

impl ChatFolders {
    /// The threads the chat of folder `dir` on `machine` (this one for `None`) started
    /// in other folders, as `ide` remembers them; `shell` asks for those folders.
    pub(super) fn new(shell: WeakEntity<Shell>, ide: Model<Ide>, machine: Option<String>, dir: String) -> Self {
        Self { shell, ide, machine, dir }
    }
}

impl OtherFolders for ChatFolders {
    fn has(&self, thread: &ThreadId) -> bool {
        self.ide.read().chat_threads_elsewhere(self.machine.as_deref(), &self.dir).contains(&thread.0)
    }

    fn add(&self, thread: &ThreadId) {
        self.ide.update(|ide| ide.add_chat_thread_elsewhere(self.machine.as_deref(), &self.dir, thread.0.clone()));
    }

    fn choose(&self, window: &mut Window, cx: &mut App) -> Task<Option<String>> {
        let machine = self.machine.as_deref();
        let Ok(choosing) = self.shell.update(cx, |shell, cx| shell.choose_folder(machine, window, cx)) else {
            return Task::ready(None);
        };
        cx.spawn(async move |_| choosing.await.map(|folder| folder.to_string_lossy().into_owned()))
    }
}
