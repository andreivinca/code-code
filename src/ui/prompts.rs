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
