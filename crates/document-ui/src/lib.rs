//! The document views shared by desktop tabs and the phone's file screen.

pub mod markdown;
mod output;
mod preview;

use gpui_kit::component::input::{EditorState, TabSize};
use gpui_kit::{Context, Window};

pub use output::{change_output, output_editor};
pub use preview::{FilePreview, Preview, picture};

/// Shared source editor defaults for desktop documents and read-only phone views.
pub fn source_editor(language: &'static str, text: String, window: &mut Window, cx: &mut Context<EditorState>) -> EditorState {
    EditorState::new(window, cx)
        .language(language)
        .line_number(true)
        .soft_wrap(false)
        .tab_size(TabSize { tab_size: 4, hard_tabs: false })
        .default_value(text)
}
