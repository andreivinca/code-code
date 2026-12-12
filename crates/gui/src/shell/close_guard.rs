//! Closing with unsaved changes: the window asks before it closes, and so does a project.

use code_code_core::Ide;
use code_code_core::events::{Event, Events};
use code_code_core::handle::WorkspaceHandle;
use code_code_core::workspace::Command;
use gpui_kit::*;

use super::Shell;
use crate::ui::prompts::{self, SaveChoice};

/// Wait for the user's `answer` to "save before closing?" and, when it is to save, for
/// `workspaces` to save all their files. Says whether to go on closing: not after Cancel,
/// and not while a file the user chose to save is still unsaved, which `events` tells them.
pub(super) async fn saved_or_discarded(answer: impl Future<Output = SaveChoice>, workspaces: impl FnOnce() -> Vec<WorkspaceHandle>, events: Events) -> bool {
    match answer.await {
        SaveChoice::Cancel => false,
        SaveChoice::Discard => true,
        SaveChoice::Save => saved_all(&workspaces(), &events).await,
    }
}

/// Save all the files of `workspaces`, and say whether none is left unsaved; when one
/// is, `events` tells the user that nothing was closed.
async fn saved_all(workspaces: &[WorkspaceHandle], events: &Events) -> bool {
    let saves: Vec<_> = workspaces.iter().map(|w| w.send(Command::SaveAll)).collect();
    let mut unsent = None;
    for saved in saves {
        if let Err(error) = saved.await {
            unsent.get_or_insert(error);
        }
    }
    let unsaved: usize = workspaces.iter().map(|w| w.read().dirty_count()).sum();
    if unsaved == 0 {
        return true;
    }
    let why = unsent.map(|error| format!(": {error:#}")).unwrap_or_default();
    events.emit(Event::Error { workspace: None, title: "Nothing was closed".to_string(), message: format!("{unsaved} file(s) could not be saved{why}") });
    false
}

impl Shell {
    /// Ask before closing the window when any project has unsaved changes.
    pub(super) fn install_close_guard(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let ide = self.ide.clone();
        window.on_window_should_close(cx, move |window, cx| {
            ide.read().persist();
            let workspaces = ide.read().loaded();
            let dirty: usize = workspaces.iter().map(|w| w.read().dirty_count()).sum();
            if dirty == 0 {
                ide.update(Ide::shutdown);
                return true;
            }
            let answer = prompts::ask_to_save(&format!("Save changes to {dirty} file(s) before closing?"), "Save All", window, cx);
            let ide = ide.clone();
            let events = ide.read().events().clone();
            window
                .spawn(cx, async move |cx| {
                    if saved_or_discarded(answer, || ide.read().loaded(), events).await {
                        ide.update(Ide::shutdown);
                        let _ = cx.update(|window, _| window.remove_window());
                    }
                })
                .detach();
            false
        });
    }
}
