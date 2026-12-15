//! The editors of a workspace's documents: one per open document, made when the
//! engine opens it and dropped when it closes. An editor reports its edits and
//! caret to the engine, and takes the text and caret the engine changes. It
//! draws the breakpoints and current statement, and editors with code intelligence go to definitions.

use std::cell::Cell;
use std::collections::HashMap;
use std::ops::Range;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Arc;

use code_code_core::debugger::LineEdit;
use code_code_core::events::DocumentId;
use code_code_core::language_server::utf16_column;
use code_code_core::handle::{WeakWorkspaceHandle, WorkspaceHandle};
use code_code_core::workspace::{Command, Content, FileView, Reply, TextSource, ViewTarget};
use code_code_core::{document, paths};
use gpui_kit::component::diff::{DiffFile, DiffState};
use gpui_kit::component::input::{
    CompletionProvider, DefinitionProvider, EditorState, GutterColumn, InputEditsEvent, InputEvent, InputHit, InputHitArea, LineDecoration,
    LineDecorationCollection, LineDecorationProvider, Position, Rope, RopeExt, ShowDocumentHandler, TabSize,
};
use gpui_kit::component::text::TextViewState;
use gpui_kit::*;
use lsp_types::{CompletionContext, CompletionItem, CompletionItemKind, CompletionResponse, LocationLink, Uri};

use super::WorkspaceView;
use super::code_lens::CodeLens;
use super::image_tab::{self, Picture};
use crate::panels::find_bar::FindBar;
use crate::theme;
use crate::ui::icons;

/// What a document's tab shows: a file to edit, a file's git changes (read-only), a
/// plugin's view (a table's rows), which is drawn from the workspace's state, or an image.
pub(super) enum DocView {
    Editor(Entity<EditorState>),
    Diff(Entity<DiffState>),
    View(ViewTarget),
    Image(Picture),
}

/// The view of one document.
pub(super) struct DocEditor {
    pub(super) view: DocView,
    /// Ctrl+F's find bar over the editor or the diff; a plugin's view has none.
    pub(super) find_bar: Option<Entity<FindBar>>,
    /// The engine's text this view shows.
    text_revision: u64,
    /// The engine's caret move this view applied last.
    cursor_revision: u64,
    /// Whether the editor goes to definitions (its file is one the project's language server reads).
    goes_to_definitions: bool,
    /// The reference counts above its symbols, while it goes to definitions.
    pub(super) code_lens: Option<CodeLens>,
    /// How the tab shows a file that can be shown rendered (Markdown, SVG), as the engine
    /// said last; `None` for other files.
    file_view: Option<FileView>,
    /// The rendered file, made the first time the tab shows it rendered.
    preview: Option<Preview>,
    /// The breakpoints and current statement its editor draws; none in a diff.
    _marks: Option<LineDecorationCollection>,
    _subscriptions: Vec<Subscription>,
}

impl DocEditor {
    fn new(view: DocView, find_bar: Option<Entity<FindBar>>, text_revision: u64, marks: Option<LineDecorationCollection>, subscriptions: Vec<Subscription>) -> Self {
        Self {
            view,
            find_bar,
            text_revision,
            cursor_revision: 0,
            goes_to_definitions: false,
            code_lens: None,
            file_view: None,
            preview: None,
            _marks: marks,
            _subscriptions: subscriptions,
        }
    }

    pub(super) fn editor(&self) -> Option<&Entity<EditorState>> {
        match &self.view {
            DocView::Editor(editor) => Some(editor),
            DocView::Diff(_) | DocView::View(_) | DocView::Image(_) => None,
        }
    }

    /// How the tab shows a file that can be shown rendered; `None` for other files.
    pub(super) fn file_view(&self) -> Option<FileView> {
        self.file_view
    }

    /// The rendered file, while the tab shows it.
    pub(super) fn shown_preview(&self) -> Option<&Preview> {
        self.preview.as_ref().filter(|_| self.file_view == Some(FileView::Preview))
    }

    fn shown_preview_mut(&mut self) -> Option<&mut Preview> {
        self.preview.as_mut().filter(|_| self.file_view == Some(FileView::Preview))
    }

    /// Show the file `path` as the engine says (`None` once it can no longer be shown
    /// rendered), its text being `text`.
    fn show_file_view(&mut self, file_view: Option<FileView>, path: &Path, text: &str, cx: &mut App) {
        self.file_view = file_view;
        match (file_view, &mut self.preview) {
            (None, _) => self.preview = None,
            (Some(FileView::Source), _) => {}
            (Some(FileView::Preview), Some(preview)) => preview.set_text(text, cx),
            (Some(FileView::Preview), None) => self.preview = Some(Preview::new(path, text, cx)),
        }
    }
}

/// A file shown rendered: Markdown as formatted text, an SVG image as its picture.
pub(super) enum Preview {
    Markdown(Entity<TextViewState>),
    Svg(Picture),
}

impl Preview {
    fn new(path: &Path, text: &str, cx: &mut App) -> Self {
        match document::is_svg(path) {
            true => Preview::Svg(svg_picture(text)),
            false => Preview::Markdown(cx.new(|cx| TextViewState::markdown(text, cx))),
        }
    }

    /// Render `text`, the file's text now.
    fn set_text(&mut self, text: &str, cx: &mut App) {
        match self {
            Preview::Markdown(state) => state.update(cx, |state, cx| state.set_text(text, cx)),
            Preview::Svg(picture) => *picture = svg_picture(text),
        }
    }

    /// What takes the keyboard while the preview shows; a picture takes none.
    fn focus_handle(&self, cx: &App) -> Option<FocusHandle> {
        match self {
            Preview::Markdown(state) => Some(state.read(cx).focus_handle().clone()),
            Preview::Svg(_) => None,
        }
    }
}

/// The picture of an SVG image whose text is `text`.
fn svg_picture(text: &str) -> Picture {
    Picture::Shown(Arc::new(Image::from_bytes(ImageFormat::Svg, text.as_bytes().to_vec())))
}

#[derive(Default)]
pub(super) struct Editors(HashMap<DocumentId, DocEditor>);

impl Editors {
    pub(super) fn get(&self, id: DocumentId) -> Option<&DocEditor> {
        self.0.get(&id)
    }

    /// The editor of document `id`, unless it is a diff.
    pub(super) fn editor(&self, id: DocumentId) -> Option<&Entity<EditorState>> {
        self.0.get(&id).and_then(DocEditor::editor)
    }

    /// The reference counts of document `id`'s editor, when it shows them.
    pub(super) fn code_lens_mut(&mut self, id: DocumentId) -> Option<&mut CodeLens> {
        self.0.get_mut(&id)?.code_lens.as_mut()
    }

    /// Give document `id` the keyboard.
    pub(super) fn focus(&self, id: DocumentId, window: &mut Window, cx: &mut App) {
        let Some(doc) = self.0.get(&id) else {
            return;
        };
        if let Some(preview) = doc.shown_preview() {
            if let Some(handle) = preview.focus_handle(cx) {
                handle.focus(window, cx);
            }
            return;
        }
        match &doc.view {
            DocView::Editor(editor) => editor.update(cx, |e, cx| e.focus(window, cx)),
            DocView::Diff(state) => state.read(cx).focus_handle(cx).focus(window, cx),
            DocView::View(_) | DocView::Image(_) => {}
        }
    }

    /// Show `picture` in image document `id`'s tab, unless the file changed since
    /// `revision`, whose picture it is; returns whether it did.
    pub(super) fn show_picture(&mut self, id: DocumentId, revision: u64, picture: Picture) -> bool {
        let Some(doc) = self.0.get_mut(&id).filter(|doc| doc.text_revision == revision) else {
            return false;
        };
        let DocView::Image(shown) = &mut doc.view else {
            return false;
        };
        *shown = picture;
        true
    }

    /// Make the editors draw the marks again after they changed.
    pub(super) fn redraw(&self, cx: &mut App) {
        for editor in self.0.values().filter_map(DocEditor::editor) {
            editor.update(cx, |_, cx| cx.notify());
        }
    }

    /// Bring the editors in line with the workspace's documents.
    pub(super) fn sync(&mut self, model: &WorkspaceHandle, window: &mut Window, cx: &mut Context<WorkspaceView>) {
        let documents: Vec<DocumentId> = model.read().docs().iter().map(|doc| doc.id()).collect();
        self.0.retain(|id, _| documents.contains(id));
        for id in documents {
            if !self.0.contains_key(&id) && let Some(editor) = open(model, id, window, cx) {
                self.0.insert(id, editor);
            }
            self.take_changes(model, id, window, cx);
        }
    }

    /// Apply what others changed in document `id`: its text (the engine, or another
    /// window), its caret, whether its language server goes to definitions (it
    /// may have been renamed), and how it shows a file that can be shown rendered.
    fn take_changes(&mut self, model: &WorkspaceHandle, id: DocumentId, window: &mut Window, cx: &mut Context<WorkspaceView>) {
        let Some(view) = self.0.get_mut(&id) else {
            return;
        };
        let own = model.frontend().map(TextSource::Frontend);
        let (path, text, cursor, goes_to_definitions, file_view) = {
            let workspace = model.read();
            let Some(doc) = workspace.document(id) else {
                return;
            };
            let version = doc.changes().version();
            let text = (version != view.text_revision).then(|| (version, Some(doc.changes().source()) != own, Shown::of(doc.content())));
            let cursor = (doc.cursor_revision() != view.cursor_revision).then(|| (doc.cursor_revision(), doc.cursor()));
            let file_view = (doc.file_view() != view.file_view).then(|| (doc.file_view(), doc.text().unwrap_or_default().to_string()));
            (doc.path.clone(), text, cursor, workspace.goes_to_definitions(id), file_view)
        };
        if let Some((file_view, text)) = file_view {
            view.show_file_view(file_view, &path, &text, cx);
        }
        if let Some((revision, theirs, shown)) = text {
            view.text_revision = revision;
            match (&view.view, shown) {
                (DocView::Editor(editor), Shown::Text(text)) => {
                    let editor = editor.clone();
                    if let Some(preview) = view.shown_preview_mut() {
                        preview.set_text(&text, cx);
                    }
                    if theirs {
                        replace_text(&editor, text, window, cx);
                    }
                }
                (DocView::Image(_), Shown::Image) => image_tab::load(model, id, &path, revision, cx),
                (DocView::Diff(state), Shown::Diff(Some(patch))) => {
                    let files = DiffFile::parse(&patch).unwrap_or_default();
                    state.update(cx, |state, cx| state.set_files(files, cx));
                    if let Some(bar) = &view.find_bar {
                        bar.update(cx, |bar, cx| bar.refresh(cx));
                    }
                }
                _ => {}
            }
        }
        if let (Some((revision, position)), Some(editor)) = (cursor, view.editor().cloned()) {
            view.cursor_revision = revision;
            editor.update(cx, |state, cx| state.set_cursor_position(position, window, cx));
        }
        if goes_to_definitions != view.goes_to_definitions {
            view.goes_to_definitions = goes_to_definitions;
            if let Some(editor) = view.editor().cloned() {
                set_definitions(&editor, goes_to_definitions.then(|| (model.downgrade(), id)), cx);
                view.code_lens = if goes_to_definitions {
                    Some(CodeLens::attach(&editor, cx))
                } else {
                    CodeLens::detach(&editor, cx);
                    None
                };
            }
        }
    }
}

/// What a document shows, copied out of the engine; a view is read where it is drawn.
enum Shown {
    Text(String),
    Diff(Option<String>),
    View,
    Image,
}

impl Shown {
    fn of(content: &Content) -> Self {
        match content {
            Content::Text { text, .. } => Shown::Text(text.clone()),
            Content::Diff { patch, .. } => Shown::Diff(patch.clone()),
            Content::View(_) => Shown::View,
            Content::Image => Shown::Image,
        }
    }
}

/// Replace an editor's text with what others made it (the engine read it from the
/// disk, another window typed), keeping the caret where it was (clamped to the new text).
fn replace_text(editor: &Entity<EditorState>, text: String, window: &mut Window, cx: &mut App) {
    editor.update(cx, |state, cx| {
        if state.value().as_ref() == text {
            return;
        }
        let cursor = state.cursor().min(text.len());
        state.set_value(text.clone(), window, cx);
        let cursor = (0..=cursor).rev().find(|c| text.is_char_boundary(*c)).unwrap_or(0);
        state.set_selected_range(cursor..cursor, cx);
    });
}

/// The view of document `id`, just opened; `None` when the workspace has no such document.
fn open(model: &WorkspaceHandle, id: DocumentId, window: &mut Window, cx: &mut Context<WorkspaceView>) -> Option<DocEditor> {
    let (path, shown, text_revision, runs) = {
        let workspace = model.read();
        let doc = workspace.document(id)?;
        let runs = doc.is_scratch() && workspace.text_runner().is_some();
        (doc.path.clone(), Shown::of(doc.content()), doc.changes().version(), runs)
    };
    let editor = match shown {
        Shown::Text(text) => {
            let editor = open_editor(model, id, &path, text, text_revision, window, cx);
            if let (true, Some(state)) = (runs, editor.editor()) {
                set_completions(state, model.downgrade(), id, cx);
            }
            editor
        }
        Shown::View => DocEditor::new(DocView::View(ViewTarget::Document(id)), None, text_revision, None, Vec::new()),
        Shown::Image => {
            image_tab::load(model, id, &path, text_revision, cx);
            DocEditor::new(DocView::Image(Picture::Loading), None, text_revision, None, Vec::new())
        }
        Shown::Diff(patch) => {
            let files = patch.as_deref().and_then(|patch| DiffFile::parse(patch).ok()).unwrap_or_default();
            let state = cx.new(|cx| DiffState::new(files, cx));
            let find_bar = cx.new(|cx| FindBar::for_diff(state.clone(), window, cx));
            DocEditor::new(DocView::Diff(state), Some(find_bar), text_revision, None, Vec::new())
        }
    };
    Some(editor)
}

fn open_editor(
    model: &WorkspaceHandle,
    id: DocumentId,
    path: &Path,
    text: String,
    text_revision: u64,
    window: &mut Window,
    cx: &mut Context<WorkspaceView>,
) -> DocEditor {
    let language = document::language_for(path);
    let editor = cx.new(|cx| {
        EditorState::new(window, cx)
            .language(language)
            .line_number(true)
            .soft_wrap(false)
            .tab_size(TabSize { tab_size: 4, hard_tabs: false })
            .default_value(text)
    });
    let marks = editor.update(cx, |state, cx| state.create_line_decorations_collection(Rc::new(EditorMarks { workspace: model.downgrade(), id }), cx));
    let changes = cx.subscribe(&editor, move |this, editor, event: &InputEvent, cx| {
        if matches!(event, InputEvent::Change) {
            let text = editor.read(cx).value().to_string();
            drop(this.model.send(Command::SetDocumentText { id, text }));
        }
    });
    let edits = cx.subscribe(&editor, move |this, _, event: &InputEditsEvent, _| {
        let edits: Vec<LineEdit> = event
            .edits()
            .iter()
            .map(|(edit, _)| LineEdit {
                start_row: edit.start_position.row,
                start_column: edit.start_position.column,
                old_end_row: edit.old_end_position.row,
                old_end_column: edit.old_end_position.column,
                new_end_row: edit.new_end_position.row,
            })
            .collect();
        drop(this.model.send(Command::FollowEdits { id, edits }));
    });
    let sent_caret = Cell::new(None);
    let caret = cx.observe(&editor, move |this, editor, cx| {
        let state = editor.read(cx);
        let position = state.cursor_position();
        let selected = state.selected_range();
        let selection = (!selected.is_empty())
            .then(|| lsp_types::Range::new(state.text().offset_to_position(selected.start), state.text().offset_to_position(selected.end)));
        if sent_caret.replace(Some((position, selection))) != Some((position, selection)) {
            drop(this.model.send(Command::SetCursor { id, position, selection }));
        }
    });
    let find_bar = cx.new(|cx| FindBar::for_editor(editor.clone(), window, cx));
    DocEditor::new(DocView::Editor(editor), Some(find_bar), text_revision, Some(marks), vec![changes, edits, caret])
}

/// Give the editor of a document its plugin runs (a query) the plugin's completions.
fn set_completions(editor: &Entity<EditorState>, workspace: WeakWorkspaceHandle, id: DocumentId, cx: &mut App) {
    editor.update(cx, |state, _| {
        state.lsp_mut().completion_provider = Some(Rc::new(PluginCompletions { workspace, id }));
    });
}

/// Give an editor with code intelligence Go to Definition, or take it away (`None`).
fn set_definitions(editor: &Entity<EditorState>, definitions: Option<(WeakWorkspaceHandle, DocumentId)>, cx: &mut Context<WorkspaceView>) {
    let show_document = definitions.as_ref().map(|_| show_document_handler(cx));
    editor.update(cx, |state, _| {
        let lsp = state.lsp_mut();
        lsp.definition_provider = definitions.map(|(workspace, id)| Rc::new(Definitions { workspace, id }) as Rc<dyn DefinitionProvider>);
        lsp.show_document = show_document;
    });
}

/// Follow a Go to Definition into the editor: the workspace opens the file, as
/// the editor itself can only move within its own text. Deferred, as the
/// editor asking is still being updated.
fn show_document_handler(cx: &mut Context<WorkspaceView>) -> ShowDocumentHandler {
    let view = cx.weak_entity();
    Rc::new(move |params, window, cx| {
        let uri = params.uri.clone();
        let position = params.selection.map(|range| range.start).unwrap_or_default();
        let view = view.clone();
        window.defer(cx, move |window, cx| {
            let _ = view.update(cx, |this, cx| this.show_definition(uri, position, window, cx));
        });
        true
    })
}

impl WorkspaceView {
    /// The file of the active editor and its caret as a protocol position, when the
    /// project's language server reads that file.
    pub(super) fn caret_symbol(&self, cx: &App) -> Option<(PathBuf, Position)> {
        let (id, path) = self.model.read().docs().active().map(|doc| (doc.id(), doc.path.clone()))?;
        if !self.model.read().goes_to_definitions(id) {
            return None;
        }
        let state = self.editors.editor(id)?.read(cx);
        let point = state.text().offset_to_point(state.cursor());
        let line = state.text().slice_line(point.row).to_string();
        Some((path, Position::new(point.row as u32, utf16_column(&line, point.column))))
    }

    /// Open the file `uri` names with the caret at `position`, a protocol position (UTF-16 columns).
    fn show_definition(&mut self, uri: Uri, position: Position, window: &mut Window, cx: &mut Context<Self>) {
        self.send(Command::OpenUri { uri, position }, window, cx);
    }

    /// Select `len` bytes from the active editor's caret (a search match it was put on).
    pub(super) fn select_from_cursor(&mut self, len: usize, cx: &mut Context<Self>) {
        let active = self.model.read().docs().active().map(|doc| doc.id());
        if let Some(editor) = active.and_then(|id| self.editors.editor(id)) {
            editor.update(cx, |state, cx| {
                let start = state.cursor();
                let end = (start + len).min(state.value().len());
                state.set_selected_range(start..end, cx);
            });
        }
    }

    /// A press in an editor's breakpoint column toggles the breakpoint of its row.
    /// Returns whether it did, so the press does not also move the caret.
    pub(super) fn click_gutter(&mut self, id: DocumentId, position: Point<Pixels>, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let Some(editor) = self.editors.editor(id) else {
            return false;
        };
        let Some(InputHit { area: InputHitArea::Gutter { column: Some(GutterColumn::Icons), .. }, row: Some(row), .. }) = editor.read(cx).hit_test(position) else {
            return false;
        };
        let Some(path) = self.model.read().document(id).map(|d| d.path.clone()) else {
            return false;
        };
        self.send(Command::ToggleBreakpoint { path, row }, window, cx);
        true
    }
}

/// One editor's share of the marks: those of the file its document shows.
struct EditorMarks {
    workspace: WeakWorkspaceHandle,
    id: DocumentId,
}

impl LineDecorationProvider for EditorMarks {
    fn line_decorations(&self, rows: Range<usize>, _: &App) -> Vec<LineDecoration> {
        let breakpoint: Hsla = rgb(theme::BREAKPOINT).into();
        let current: Hsla = rgb(theme::CURRENT_STATEMENT).into();
        let decorations = self.workspace.upgrade().map(|handle| {
            let workspace = handle.read();
            let Some(path) = workspace.document(self.id).map(|doc| doc.path.clone()) else {
                return Vec::new();
            };
            let mut decorations: Vec<LineDecoration> = workspace
                .breakpoints()
                .rows(&path)
                .into_iter()
                .flat_map(|set| set.range(rows.clone()))
                .map(|&row| LineDecoration::new(row).with_gutter_icon(icons::BREAKPOINT, breakpoint))
                .collect();
            if let Some((stopped, row)) = workspace.current_statement() && paths::same_path(stopped, &path) && rows.contains(&row) {
                decorations.push(LineDecoration::new(row).with_background(current.opacity(0.18)).with_gutter_icon(icons::CURRENT_STATEMENT, current));
            }
            decorations
        });
        decorations.unwrap_or_default()
    }

    /// The column is always there, as in Visual Studio, so there is room to click.
    fn has_gutter_icons(&self) -> bool {
        true
    }
}

/// Go to Definition for one editor with code intelligence.
struct Definitions {
    workspace: WeakWorkspaceHandle,
    id: DocumentId,
}

impl DefinitionProvider for Definitions {
    fn definitions(&self, text: &Rope, offset: usize, _: &mut Window, cx: &mut App) -> Task<anyhow::Result<Vec<LocationLink>>> {
        let point = text.offset_to_point(offset);
        let line = text.slice_line(point.row).to_string();
        let position = Position::new(point.row as u32, utf16_column(&line, point.column));
        let Some(handle) = self.workspace.upgrade() else {
            return Task::ready(Ok(Vec::new()));
        };
        let Some(path) = handle.read().document(self.id).map(|doc| doc.path.clone()) else {
            return Task::ready(Ok(Vec::new()));
        };
        let request = handle.send(Command::Definitions { path, position });
        cx.spawn(async move |_| match request.await? {
            Reply::Definitions(links) => Ok(links),
            _ => Ok(Vec::new()),
        })
    }
}

/// The completions of a document its project's plugin runs (a query): what the plugin
/// offers at the caret.
struct PluginCompletions {
    workspace: WeakWorkspaceHandle,
    id: DocumentId,
}

impl CompletionProvider for PluginCompletions {
    fn completions(&self, _: &Rope, offset: usize, _: CompletionContext, _: &mut Window, cx: &mut App) -> Task<anyhow::Result<CompletionResponse>> {
        let Some(handle) = self.workspace.upgrade() else {
            return Task::ready(Ok(CompletionResponse::Array(Vec::new())));
        };
        let request = handle.send(Command::Completions { id: self.id, offset });
        cx.spawn(async move |_| {
            let completions = match request.await? {
                Reply::Completions(completions) => completions,
                _ => Vec::new(),
            };
            let items = completions
                .into_iter()
                .map(|completion| CompletionItem {
                    kind: Some(completion_kind(&completion.kind)),
                    detail: Some(completion.detail).filter(|detail| !detail.is_empty()),
                    insert_text: completion.insert,
                    label: completion.label,
                    ..CompletionItem::default()
                })
                .collect();
            Ok(CompletionResponse::Array(items))
        })
    }

    /// A letter, a digit or a dot (a table's columns after its name).
    fn is_completion_trigger(&self, _: usize, new_text: &str, _: &mut App) -> bool {
        new_text.chars().last().is_some_and(|c| c.is_alphanumeric() || c == '_' || c == '.')
    }
}

/// How the completion menu marks a plugin's kind of word.
fn completion_kind(kind: &str) -> CompletionItemKind {
    match kind {
        "keyword" => CompletionItemKind::KEYWORD,
        "table" | "view" => CompletionItemKind::CLASS,
        "column" => CompletionItemKind::FIELD,
        "function" | "procedure" => CompletionItemKind::FUNCTION,
        "schema" | "database" => CompletionItemKind::MODULE,
        _ => CompletionItemKind::TEXT,
    }
}
