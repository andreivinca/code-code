//! The screen the chat is laid out for: a desktop's window or panel, or a
//! phone's, which needs room for fingers and has no pointer to hover with
//! and no keyboard for shortcuts.

use gpui_kit::component::dialog::Dialog;
use gpui_kit::{App, Global};

/// The screen the chat is laid out for: a desktop's, unless the program that
/// shows the chat sets this global.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Layout {
    #[default]
    Desktop,
    Phone,
}

impl Global for Layout {}

impl Layout {
    /// The layout the program set, else a desktop's.
    pub fn of(cx: &App) -> Self {
        cx.try_global::<Layout>().copied().unwrap_or_default()
    }

    /// Phone dialogs dismiss through their actions, the backdrop or system Back.
    pub(crate) fn centered_dialog(self, dialog: Dialog) -> Dialog {
        dialog.centered().close_button(!self.is_phone())
    }

    /// Whether this is a phone's.
    pub fn is_phone(self) -> bool {
        self == Layout::Phone
    }
}
