//! Go to Implementation (Ctrl+F12) on a symbol with several implementations: the
//! types and members that implement it, each with the text of its line; choosing
//! one opens it there.

use gpui_kit::*;

use code_code_core::workspace::Definition;
use crate::panels::references::place_row;
use crate::ui::palette::{PaletteDelegate, PaletteRow};

/// The contents of the implementations palette; choosing a row yields its place.
pub struct ImplementationsPalette {
    implementations: Vec<Definition>,
}

impl ImplementationsPalette {
    pub fn new(implementations: Vec<Definition>) -> Self {
        Self { implementations }
    }
}

impl PaletteDelegate for ImplementationsPalette {
    type Choice = Definition;

    const ID: &'static str = "implementations";

    fn placeholder(&self) -> SharedString {
        "Filter implementations by file or text".into()
    }

    fn title(&self) -> Option<SharedString> {
        Some(format!("{} implementations", self.implementations.len()).into())
    }

    fn rows(&self, _query: &str, cx: &App) -> Vec<PaletteRow<Definition>> {
        self.implementations
            .iter()
            .map(|implementation| place_row(&implementation.path, implementation.line, implementation.column, &implementation.text, implementation.clone(), cx))
            .collect()
    }

    fn empty_text(&self) -> &'static str {
        "No implementations"
    }
}

