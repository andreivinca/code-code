//! The references above the symbols of an editor with code intelligence, as Visual
//! Studio's CodeLens shows them: a row over each type and member saying how many
//! places use it, and an eye beside it that lists them all.
//!
//! The engine counts them ([`Command::ReferenceCounts`]); the editor makes room for
//! each row with a spacer above the symbol's line, and the rows are drawn over those
//! spacers, where the editor laid them out in this frame.

use std::cell::RefCell;
use std::ops::Range;
use std::path::PathBuf;
use std::rc::Rc;
use std::time::Duration;

use code_code_core::events::DocumentId;
use code_code_core::language_server::utf16_column;
use code_code_core::workspace::{Command, Reply, SymbolReferences};
use gpui_kit::component::input::{EditorState, Position, RopeExt as _, Spacer, SpacerProvider};
use gpui_kit::component::tooltip::Tooltip;
use gpui_kit::component::{ActiveTheme as _, Icon, IconName, Sizable as _, h_flex};
use gpui_kit::*;

use super::WorkspaceView;
use crate::panels::references::ReferencesPalette;

/// How long the edits pause before the counts are asked for again.
const REFRESH_DELAY: Duration = Duration::from_millis(500);

/// The reference counts one editor shows.
pub(super) struct CodeLens {
    /// The symbols shown, one per line at most, shared with the editor's spacers.
    symbols: Rc<RefCell<Vec<SymbolReferences>>>,
    /// The engine's references revision the counts were last asked at.
    asked: Option<u64>,
    /// The counts being asked for; replacing it cancels the request before it.
    _refresh: Option<Task<()>>,
}

impl CodeLens {
    /// Make room in `editor` for the rows, and none until the counts arrive.
    pub(super) fn attach(editor: &Entity<EditorState>, cx: &mut App) -> Self {
        let symbols = Rc::new(RefCell::new(Vec::new()));
        let rows = Rc::new(LensRows(symbols.clone()));
        editor.update(cx, |state, cx| state.set_spacer_provider(Some(rows), cx));
        Self { symbols, asked: None, _refresh: None }
    }

    /// Take the rows away from `editor`.
    pub(super) fn detach(editor: &Entity<EditorState>, cx: &mut App) {
        editor.update(cx, |state, cx| state.set_spacer_provider(None, cx));
    }
}

/// The spacers of one editor: a row above each symbol shown.
struct LensRows(Rc<RefCell<Vec<SymbolReferences>>>);

impl SpacerProvider for LensRows {
    fn spacers(&self, lines: Range<usize>, _: &App) -> Vec<Spacer> {
        self.0.borrow().iter().map(row).filter(|row| lines.contains(row)).map(|row| Spacer::above(row, 1)).collect()
    }
}

/// The zero-based line of `symbol`.
fn row(symbol: &SymbolReferences) -> usize {
    symbol.position.line as usize
}

/// What the row above a symbol says.
fn label(count: usize) -> String {
    match count {
        1 => "1 reference".to_string(),
        count => format!("{count} references"),
    }
}

/// The first symbol of each line: a row has room for one.
fn one_per_line(mut symbols: Vec<SymbolReferences>) -> Vec<SymbolReferences> {
    symbols.dedup_by_key(|symbol| symbol.position.line);
    symbols
}

impl WorkspaceView {
    /// Ask for the counts of the active editor again when what the language server
    /// knows changed since they were asked, once the edits have paused.
    pub(super) fn refresh_code_lens(&mut self, cx: &mut Context<Self>) {
        let (id, path, revision) = {
            let workspace = self.model.read();
            let Some(doc) = workspace.docs().active() else {
                return;
            };
            (doc.id(), doc.path.clone(), workspace.references_revision())
        };
        let Some(lens) = self.editors.code_lens_mut(id) else {
            return;
        };
        if lens.asked == Some(revision) {
            return;
        }
        lens.asked = Some(revision);
        lens._refresh = Some(cx.spawn(async move |this, cx| {
            cx.background_executor().timer(REFRESH_DELAY).await;
            let Ok(request) = this.update(cx, |this, _| this.model.send(Command::ReferenceCounts { path })) else {
                return;
            };
            // A failed count keeps the rows shown; the next change asks again.
            if let Ok(Reply::ReferenceCounts(symbols)) = request.await {
                let _ = this.update(cx, |this, cx| this.show_code_lens(id, symbols, cx));
            }
        }));
    }

    /// Show `symbols` above the lines of document `id`.
    fn show_code_lens(&mut self, id: DocumentId, symbols: Vec<SymbolReferences>, cx: &mut Context<Self>) {
        let symbols = one_per_line(symbols);
        let Some(lens) = self.editors.code_lens_mut(id) else {
            return;
        };
        if *lens.symbols.borrow() == symbols {
            return;
        }
        *lens.symbols.borrow_mut() = symbols;
        if let Some(editor) = self.editors.editor(id) {
            editor.update(cx, |state, cx| state.refresh_spacers(cx));
        }
    }

    /// The rows over the spacers of document `id`'s editor; `None` when it shows none.
    pub(super) fn render_code_lens(&self, id: DocumentId, editor: &Entity<EditorState>, cx: &mut Context<Self>) -> Option<AnyElement> {
        let symbols = self.editors.get(id)?.code_lens.as_ref()?.symbols.clone();
        if symbols.borrow().is_empty() {
            return None;
        }
        let theme = cx.theme();
        let colors = LensColors { text: theme.muted_foreground, hover: theme.foreground };
        let editor = editor.clone();
        let view = cx.weak_entity();
        let prepaint = move |bounds: Bounds<Pixels>, window: &mut Window, cx: &mut App| {
            let Some(mask) = text_area(&editor, bounds, cx) else {
                return Vec::new();
            };
            let symbols = symbols.borrow().clone();
            window.with_content_mask(Some(ContentMask { bounds: mask }), |window| {
                symbols
                    .into_iter()
                    .filter_map(|symbol| {
                        let (origin, line_height) = lens_origin(&editor, row(&symbol), cx)?;
                        let mut element = lens(id, symbol, view.clone(), colors, line_height).into_any_element();
                        let space = size(AvailableSpace::MinContent, AvailableSpace::Definite(line_height));
                        element.prepaint_as_root(origin, space, window, cx);
                        Some(element)
                    })
                    .collect::<Vec<_>>()
            })
        };
        let paint = move |bounds: Bounds<Pixels>, mut elements: Vec<AnyElement>, window: &mut Window, cx: &mut App| {
            window.with_content_mask(Some(ContentMask { bounds }), |window| {
                for element in &mut elements {
                    element.paint(window, cx);
                }
            });
        };
        Some(canvas(prepaint, paint).absolute().inset_0().size_full().into_any_element())
    }

    /// List the places that use the symbol at a protocol `position` of `path`, titled
    /// with its `name` when it is known.
    fn show_references(&mut self, path: PathBuf, position: Position, name: Option<String>, window: &mut Window, cx: &mut Context<Self>) {
        let palette = ReferencesPalette::new(self.model.downgrade(), path, position, name);
        self.show_palette(
            palette,
            |this, reference, window, cx| {
                let command = Command::OpenAt { path: reference.path.clone(), line: reference.line as usize, column: reference.column as usize };
                this.show_file(command, window, cx);
            },
            window,
            cx,
        );
    }

    /// Shift+F12: list the places that use the symbol at the active editor's caret.
    pub(super) fn find_all_references(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some((id, path)) = self.model.read().docs().active().map(|doc| (doc.id(), doc.path.clone())) else {
            return;
        };
        if !self.model.read().goes_to_definitions(id) {
            return;
        }
        let Some(editor) = self.editors.editor(id) else {
            return;
        };
        let position = {
            let state = editor.read(cx);
            let point = state.text().offset_to_point(state.cursor());
            let line = state.text().slice_line(point.row).to_string();
            Position::new(point.row as u32, utf16_column(&line, point.column))
        };
        self.show_references(path, position, None, window, cx);
    }

    /// The row of `symbol` was clicked: list the places that use it.
    fn open_lens(&mut self, id: DocumentId, symbol: &SymbolReferences, window: &mut Window, cx: &mut Context<Self>) {
        let Some(path) = self.model.read().document(id).map(|doc| doc.path.clone()) else {
            return;
        };
        self.show_references(path, symbol.position, Some(symbol.name.clone()), window, cx);
    }
}

#[derive(Clone, Copy)]
struct LensColors {
    text: Hsla,
    hover: Hsla,
}

/// Where the editor shows its text in `bounds`, the gutter left out, so that rows
/// scrolled sideways do not cover the line numbers; `None` before it is laid out.
fn text_area(editor: &Entity<EditorState>, bounds: Bounds<Pixels>, cx: &App) -> Option<Bounds<Pixels>> {
    let state = editor.read(cx);
    state.text_bounds()?;
    let input = state.input_bounds();
    let left = input.origin.x + state.line_number_width();
    Some(Bounds::from_corners(point(left, bounds.top()), point(input.right(), bounds.bottom())))
}

/// Where the row above line `row` starts, level with the line's indentation, and its
/// height; `None` while the line is not on screen.
fn lens_origin(editor: &Entity<EditorState>, row: usize, cx: &App) -> Option<(Point<Pixels>, Pixels)> {
    let state = editor.read(cx);
    let line_height = state.line_height()?;
    let line = state.row_bounds(row)?;
    let text = state.text();
    let indent = text.slice_line(row).chars().take_while(|c| c.is_whitespace()).map(char::len_utf8).sum::<usize>();
    let start = text.line_start_offset(row) + indent;
    let x = state.range_to_bounds(&(start..start)).map_or(line.origin.x, |at| at.origin.x);
    Some((point(x, line.origin.y - line_height), line_height))
}

/// The row above a symbol: its count, then the eye, both listing the places that use it.
fn lens(id: DocumentId, symbol: SymbolReferences, view: WeakEntity<WorkspaceView>, colors: LensColors, line_height: Pixels) -> impl IntoElement {
    let (line, count) = (symbol.position.line as usize, symbol.count);
    let (count_view, count_symbol) = (view.clone(), symbol.clone());
    let open_from_count = move |_: &ClickEvent, window: &mut Window, cx: &mut App| {
        let _ = count_view.update(cx, |this, cx| this.open_lens(id, &count_symbol, window, cx));
    };
    let open_from_eye = move |_: &ClickEvent, window: &mut Window, cx: &mut App| {
        let _ = view.update(cx, |this, cx| this.open_lens(id, &symbol, window, cx));
    };
    h_flex()
        .h(line_height)
        .gap_1p5()
        .text_xs()
        .text_color(colors.text)
        .child(
            div()
                .id(("lens-count", line))
                .cursor_pointer()
                .block_mouse_except_scroll()
                .hover(move |style| style.text_color(colors.hover).underline())
                .child(label(count))
                .on_click(open_from_count),
        )
        .child(
            div()
                .id(("lens-eye", line))
                .cursor_pointer()
                .block_mouse_except_scroll()
                .hover(move |style| style.text_color(colors.hover))
                .child(Icon::new(IconName::Eye).xsmall())
                .tooltip(|window, cx| Tooltip::new("See all references").build(window, cx))
                .on_click(open_from_eye),
        )
}
