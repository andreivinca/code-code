//! Questions asked with the platform's dialogs.

use gpui_kit::*;

/// The answer to "save your changes first?".
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum SaveChoice {
    Save,
    Discard,
    Cancel,
}

/// Ask whether to save before something with unsaved changes closes.
/// `save` labels the saving answer ("Save", "Save All"); closing the dialog cancels.
pub fn ask_to_save(message: &str, save: &'static str, window: &mut Window, cx: &mut App) -> impl Future<Output = SaveChoice> + use<> {
    let answer = window.prompt(PromptLevel::Warning, message, None, &[save, "Don't Save", "Cancel"], cx);
    async move {
        match answer.await {
            Ok(0) => SaveChoice::Save,
            Ok(1) => SaveChoice::Discard,
            _ => SaveChoice::Cancel,
        }
    }
}

/// Ask before deleting `name` for good; `true` to delete.
pub fn confirm_delete(name: &str, window: &mut Window, cx: &mut App) -> impl Future<Output = bool> + use<> {
    let message = format!("'{name}' will be deleted permanently.");
    let answer = window.prompt(PromptLevel::Warning, &message, None, &["Delete", "Cancel"], cx);
    async move { matches!(answer.await, Ok(0)) }
}

/// Ask before closing project `name`, which takes it off the Projects list; `true` to close.
pub fn confirm_close_project(name: &str, window: &mut Window, cx: &mut App) -> impl Future<Output = bool> + use<> {
    let message = format!("Remove '{name}'?");
    let detail = "It is removed from the Projects list. Its files stay on disk.";
    let answer = window.prompt(PromptLevel::Info, &message, Some(detail), &["Remove", "Cancel"], cx);
    async move { matches!(answer.await, Ok(0)) }
}
