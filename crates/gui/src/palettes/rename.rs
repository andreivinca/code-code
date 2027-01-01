//! The new name of a thread, typed over the one it has, as a palette without a list: the
//! palette's query box alone, as for ssh's password.

use agent_chat_ui::renaming::NEW_NAME;
use gpui_kit::assets::IconName;
use gpui_kit::component::Icon;
use gpui_kit::*;

use crate::ui::palette::{PaletteDelegate, PaletteRow};

/// The contents of the palette; Enter yields what is typed.
pub struct RenamePalette {
    /// What the thread is called.
    current: SharedString,
}

impl RenamePalette {
    pub fn new(current: String) -> Self {
        Self { current: current.into() }
    }
}

impl PaletteDelegate for RenamePalette {
    type Choice = String;

    const ID: &'static str = "rename-palette";

    fn placeholder(&self) -> SharedString {
        NEW_NAME.into()
    }

    fn query(&self) -> SharedString {
        self.current.clone()
    }

    fn rows(&self, _: &str, _: &App) -> Vec<PaletteRow<String>> {
        Vec::new()
    }

    fn empty_text(&self) -> &'static str {
        ""
    }

    fn lists(&self) -> bool {
        false
    }

    fn icon(&self) -> Icon {
        Icon::new(IconName::Pencil)
    }

    fn typed(&self, text: &str) -> Option<String> {
        Some(text.to_string())
    }
}
