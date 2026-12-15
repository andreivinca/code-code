//! Find All References (Shift+F12, or a symbol's reference count): the places that
//! use a symbol, each with the text of its line; choosing one opens it there.

use std::path::{Path, PathBuf};

use gpui_kit::component::command::CommandItem;
use gpui_kit::component::input::Position;
use gpui_kit::component::{ActiveTheme as _, Icon, Sizable as _, h_flex};
use gpui_kit::*;

use code_code_core::handle::WeakWorkspaceHandle;
use code_code_core::paths;
use code_code_core::workspace::{Command, Reference, Reply};
use crate::ui::icons;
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
    references: Vec<Reference>,
    loaded: bool,
}

impl ReferencesPalette {
    pub fn new(workspace: WeakWorkspaceHandle, path: PathBuf, position: Position, name: Option<String>) -> Self {
        Self { workspace, path, position, name, references: Vec::new(), loaded: false }
    }
}

impl PaletteDelegate for ReferencesPalette {
    type Choice = Reference;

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

    fn rows(&self, _query: &str, cx: &App) -> Vec<PaletteRow<Reference>> {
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

/// A row of a place in the code, `File.cs:12:5` and the text of its line, found by
/// its file, folder or text; choosing it yields `choice`.
pub(crate) fn place_row<C>(path: &Path, line: u32, column: u32, text: &str, choice: C, cx: &App) -> PaletteRow<C> {
    let theme = cx.theme();
    let (fg, muted) = (theme.foreground, theme.muted_foreground);
    let name = paths::file_name(path);
    let (icon, color) = icons::file_icon(&name);
    let place = format!("{name}:{line}:{column}");
    let (text, folder) = (text.to_string(), path.display().to_string());
    let item = CommandItem::new().label(place.clone()).keywords(vec![text.clone(), folder]).child(move |_, _| {
        h_flex()
            .w_full()
            .min_w_0()
            .gap_2()
            .child(Icon::new(icon).small().text_color(color))
            .child(div().flex_none().text_color(fg).child(place.clone()))
            .child(div().min_w_0().truncate().text_sm().text_color(muted).child(text.clone()))
    });
    PaletteRow { item, choice }
}
