//! The controls a phone's screens share, the phone app's and the chat's
//! sheets alike, on gpui-kit. They take their colors from their callers, which
//! keep what they show and what tapping does. The layout helpers serve the
//! desktop's views as well.

use gpui_kit::component::input::{EditorState, TabSize};
use gpui_kit::{Context, Window};

mod controls;
mod rem_size;

pub use controls::*;
pub use rem_size::{WithRemSize, with_rem_size};

/// Shared source editor defaults for desktop documents and read-only phone views.
pub fn source_editor(language: &'static str, text: String, window: &mut Window, cx: &mut Context<EditorState>) -> EditorState {
    EditorState::new(window, cx)
        .language(language)
        .line_number(true)
        .soft_wrap(false)
        .tab_size(TabSize { tab_size: 4, hard_tabs: false })
        .default_value(text)
}
