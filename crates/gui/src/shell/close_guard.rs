//! Closing with unsaved changes: the window asks before it closes, and so does a project,
//! and so does restarting into an update.

use code_code_core::Ide;
use code_code_core::events::{Event, Events};
use code_code_core::handle::WorkspaceHandle;
use code_code_core::runtime::Model;
use code_code_core::workspace::Command;
use gpui_kit::*;

use super::Shell;
use crate::ui::prompts::{self, SaveChoice};
use crate::updates;

/// How closing goes on after the user was asked to save first.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Closing {
    /// The files were saved.
    Saved,
    /// The user chose to throw the unsaved changes away.
    Discarding,
}

/// Wait for the user's `answer` to "save before closing?" and, when it is to save, for
/// `workspaces` to save all their files. Says how to go on closing; `None`, not at all,
/// after Cancel, and while a file the user chose to save is still unsaved, which
/// `events` tells them.
pub(super) async fn saved_or_discarded(answer: impl Future<Output = SaveChoice>, workspaces: impl FnOnce() -> Vec<WorkspaceHandle>, events: Events) -> Option<Closing> {
    match answer.await {
        SaveChoice::Cancel => None,
        SaveChoice::Discard => Some(Closing::Discarding),
        SaveChoice::Save => saved_all(&workspaces(), &events).await.then_some(Closing::Saved),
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
            let asked = ask_to_save_then(&ide, window, cx, {
                let ide = ide.clone();
                move |window, _| {
                    ide.update(Ide::shutdown);
                    window.remove_window();
                }
            });
            if asked {
                return false;
            }
            ide.update(Ide::shutdown);
            true
        });
    }

    /// Restart into the update the user downloaded: ask to save as closing does, then
    /// start its installer and quit, so the installer replaces code-code and opens it
    /// again. When the installer cannot start, code-code stays open and says why.
    pub(super) fn restart_to_update(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let ide = self.ide.clone();
        let install = move |cx: &mut App| {
            if updates::start_installer(cx) {
                ide.update(Ide::shutdown);
                cx.quit();
            }
        };
        let install_later = install.clone();
        if !ask_to_save_then(&self.ide, window, cx, move |_, cx| install_later(cx)) {
            install(cx);
        }
    }
}

/// When any project has unsaved files, ask whether to save them first and say that it
/// asked; after Save All (once all are saved) or Don't Save, `then` runs, not after
/// Cancel. Without unsaved files it asks nothing and `then` does not run.
fn ask_to_save_then(ide: &Model<Ide>, window: &mut Window, cx: &mut App, then: impl FnOnce(&mut Window, &mut App) + 'static) -> bool {
    ide.read().persist();
    let workspaces = ide.read().loaded();
    let dirty: usize = workspaces.iter().map(|w| w.read().dirty_count()).sum();
    if dirty == 0 {
        return false;
    }
    let answer = prompts::ask_to_save(&format!("Save changes to {dirty} file(s) before closing?"), "Save All", window, cx);
    let ide = ide.clone();
    let events = ide.read().events().clone();
    window
        .spawn(cx, async move |cx| {
            if saved_or_discarded(answer, || ide.read().loaded(), events).await.is_some() {
                let _ = cx.update(|window, cx| then(window, cx));
            }
        })
        .detach();
    true
}
