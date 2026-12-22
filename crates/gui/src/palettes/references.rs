//! Find All References (Shift+F12, or a symbol's reference count): the places that
//! use a symbol, each with the text of its line; choosing one opens it there.

use std::path::PathBuf;

use gpui_kit::component::input::Position;
use gpui_kit::*;

use code_code_core::handle::WeakWorkspaceHandle;
use code_code_core::workspace::{CodePlace, Command, Reply};

use super::place_row;
use crate::ui::palette::{Palette, PaletteDelegate, PaletteRow};

/// The contents of the references palette; choosing a row yields its place.
pub struct ReferencesPalette {
    /// The workspace asked where the symbol is used.
    workspace: WeakWorkspaceHandle,
    /// The file of the symbol, and where in it, as a protocol position.
    path: PathBuf,
    position: Position,
    /// The symbol's name, when the row clicked above it said it.
    name: Option<String>,
    references: Vec<CodePlace>,
    loaded: bool,
}

impl ReferencesPalette {
    pub fn new(workspace: WeakWorkspaceHandle, path: PathBuf, position: Position, name: Option<String>) -> Self {
        Self { workspace, path, position, name, references: Vec::new(), loaded: false }
    }
}

impl PaletteDelegate for ReferencesPalette {
    type Choice = CodePlace;

    const ID: &'static str = "references";

    fn opened(&mut self, cx: &mut Context<Palette<Self>>) {
        let command = Command::References { path: self.path.clone(), position: self.position };
        let Some(request) = self.workspace.upgrade().map(|workspace| workspace.send(command)) else {
            return;
        };
        cx.spawn(async move |palette, cx| {
            let found = request.await;
            let _ = palette.update(cx, |palette, cx| {
                let this = palette.delegate_mut();
                if let Ok(Reply::References(references)) = found {
                    this.references = references;
                }
                this.loaded = true;
                cx.notify();
            });
        })
        .detach();
    }

    fn placeholder(&self) -> SharedString {
        "Filter references by file or text".into()
    }

    fn title(&self) -> Option<SharedString> {
        if !self.loaded {
            return None;
        }
        let count = match self.references.len() {
            1 => "1 reference".to_string(),
            count => format!("{count} references"),
        };
        Some(match &self.name {
            Some(name) => format!("{count} to {name}").into(),
            None => count.into(),
        })
    }

    fn rows(&self, _query: &str, cx: &App) -> Vec<PaletteRow<CodePlace>> {
        self.references.iter().map(|reference| place_row(&reference.path, reference.line, reference.column, &reference.text, reference.clone(), cx)).collect()
    }

    fn empty_text(&self) -> &'static str {
        if self.loaded {
            "No references"
        } else {
            "Finding references..."
        }
    }
}
