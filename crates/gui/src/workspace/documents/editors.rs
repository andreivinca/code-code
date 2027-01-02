//! The editors of a workspace's documents: one per open document, made when the
//! engine opens it and dropped when it closes. An editor reports its edits and
//! caret to the engine, and takes the text and caret the engine changes. It
//! draws the breakpoints and current statement, and editors with code intelligence go to definitions.

use std::cell::Cell;
use std::collections::HashMap;
use std::ops::Range;
use std::path::{Path, PathBuf};
use std::rc::Rc;

use code_code_core::debugger::LineEdit;
use code_code_core::events::DocumentId;
use code_code_core::language_server::utf16_column;
use code_code_core::handle::{WeakWorkspaceHandle, WorkspaceHandle};
use code_code_core::workspace::{Command, Content, FileView, Reply, TextSource, ViewTarget};
use code_code_core::{document, paths};
use gpui_kit::component::diff::{DiffFile, DiffState};
use gpui_kit::component::input::{
    CompletionProvider, DefinitionProvider, EditorState, GutterColumn, InputEditsEvent, InputEvent, InputHit, InputHitArea, LineDecoration,
    LineDecorationCollection, LineDecorationProvider, Position, Rope, RopeExt, ShowDocumentHandler,
};
use code_code_document_ui::{FilePreview, Preview, source_editor};
use gpui_kit::*;
use lsp_types::{CompletionContext, CompletionItem, CompletionItemKind, CompletionResponse, LocationLink, Uri};

use crate::workspace::WorkspaceView;
use super::code_lens::CodeLens;
use super::image_tab::{self, Picture};
use super::output_tab::OutputView;
use crate::panels::find_bar::FindBar;
use crate::theme;
use crate::ui::icons;

/// What a document's tab shows: a file to edit, a file's git changes (read-only), a
/// plugin's view (a table's rows) or the details of a test, which are drawn from the workspace's state,
/// an image, or the output of the tests.
pub(in crate::workspace) enum DocView {
    Editor(Entity<EditorState>),
    Diff(Entity<DiffState>),
    View(ViewTarget),
    Image(Picture),
    Test,
    TestOutput(OutputView),
}

/// The view of one document.
pub(in crate::workspace) struct DocEditor {
    /// The path of what it shows, by which a file opened again finds its editor.
    path: PathBuf,
    pub(in crate::workspace) view: DocView,
    /// Ctrl+F's find bar over the editor or the diff; a plugin's view has none.
    pub(in crate::workspace) find_bar: Option<Entity<FindBar>>,
    /// The engine's text this view shows.
    text_revision: u64,
    /// The engine's caret move this view applied last.
    cursor_revision: u64,
    /// Whether the editor goes to definitions (its file is one the project's language server reads).
    goes_to_definitions: bool,
    /// The reference counts above its symbols, while it goes to definitions.
    pub(in crate::workspace) code_lens: Option<CodeLens>,
    /// The engine's selection and the last rendered revision.
    preview: FilePreview,
    /// The breakpoints and current statement its editor draws; none in a diff.
    _marks: Option<LineDecorationCollection>,
    _subscriptions: Vec<Subscription>,
}

impl DocEditor {
    fn new(
        path: PathBuf,
        view: DocView,
        find_bar: Option<Entity<FindBar>>,
        text_revision: u64,
        marks: Option<LineDecorationCollection>,
        subscriptions: Vec<Subscription>,
    ) -> Self {
        Self {
            path,
            view,
            find_bar,
            text_revision,
            cursor_revision: 0,
            goes_to_definitions: false,
            code_lens: None,
            preview: FilePreview::default(),
            _marks: marks,
            _subscriptions: subscriptions,
        }
    }

    pub(in crate::workspace) fn editor(&self) -> Option<&Entity<EditorState>> {
        match &self.view {
            DocView::Editor(editor) => Some(editor),
            DocView::Diff(_) | DocView::View(_) | DocView::Image(_) | DocView::Test | DocView::TestOutput(_) => None,
        }
    }

    /// Its editor and find bar, with nothing left on them of the document they were of.
    fn release(self, cx: &mut Context<WorkspaceView>) -> Option<(Entity<EditorState>, Entity<FindBar>)> {
        let editor = self.editor()?.clone();
        if let Some(marks) = &self._marks {
            marks.dispose(cx);
        }
        set_definitions(&editor, None, cx);
        CodeLens::detach(&editor, cx);
        Some((editor, self.find_bar?))
    }

    /// How the tab shows a file that can be shown rendered; `None` for other files.
    pub(in crate::workspace) fn file_view(&self) -> Option<FileView> {
        self.preview.view()
    }

    /// The rendered file, while the tab shows it.
    pub(in crate::workspace) fn shown_preview(&self) -> Option<&Preview> {
        self.preview.shown()
    }
}

#[derive(Default)]
pub(in crate::workspace) struct Editors(HashMap<DocumentId, DocEditor>);

impl Editors {
    pub(in crate::workspace) fn get(&self, id: DocumentId) -> Option<&DocEditor> {
        self.0.get(&id)
    }

    /// The editor of document `id`, unless it is a diff.
    pub(in crate::workspace) fn editor(&self, id: DocumentId) -> Option<&Entity<EditorState>> {
        self.0.get(&id).and_then(DocEditor::editor)
    }

    /// The reference counts of document `id`'s editor, when it shows them.
    pub(in crate::workspace) fn code_lens_mut(&mut self, id: DocumentId) -> Option<&mut CodeLens> {
        self.0.get_mut(&id)?.code_lens.as_mut()
    }

    /// Give document `id` the keyboard.
    pub(in crate::workspace) fn focus(&self, id: DocumentId, window: &mut Window, cx: &mut App) {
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
            DocView::TestOutput(output) => output.editor().update(cx, |editor, cx| editor.focus(window, cx)),
            DocView::View(_) | DocView::Image(_) | DocView::Test => {}
        }
    }

    /// Show `picture` in image document `id`'s tab, unless the file changed since
    /// `revision`, whose picture it is; returns whether it did.
    pub(in crate::workspace) fn show_picture(&mut self, id: DocumentId, revision: u64, picture: Picture) -> bool {
        let Some(doc) = self.0.get_mut(&id).filter(|doc| doc.text_revision == revision) else {
            return false;
        };
        let DocView::Image(shown) = &mut doc.view else {
            return false;
        };
        *shown = picture;
        true
    }

    /// The output document `id`'s tab shows, when it shows one.
    pub(super) fn output_mut(&mut self, id: DocumentId) -> Option<&mut OutputView> {
        match &mut self.0.get_mut(&id)?.view {
            DocView::TestOutput(output) => Some(output),
            _ => None,
        }
    }

    /// Make the editors draw the marks again after they changed.
    pub(in crate::workspace) fn redraw(&self, cx: &mut App) {
        for editor in self.0.values().filter_map(DocEditor::editor) {
            editor.update(cx, |_, cx| cx.notify());
        }
    }

    /// Tell the workspace where the carets are: one that attached again knows none.
    pub(in crate::workspace) fn send_carets(&self, model: &WorkspaceHandle, cx: &App) {
        for (id, editor) in self.0.iter().filter_map(|(id, doc)| Some((*id, doc.editor()?))) {
            let (position, selection) = caret_of(editor.read(cx));
            drop(model.send(Command::SetCursor { id, position, selection }));
        }
    }

    /// Bring the editors in line with the workspace's documents. A file open again under
    /// another id, as after its machine was lost, keeps its editor: the caret, the scroll
    /// position, the keyboard and what can be undone.
    pub(in crate::workspace) fn sync(&mut self, model: &WorkspaceHandle, window: &mut Window, cx: &mut Context<WorkspaceView>) {
        let documents: Vec<DocumentId> = model.read().docs().iter().map(|doc| doc.id()).collect();
        let mut closed: HashMap<PathBuf, DocEditor> =
            self.0.extract_if(|id, _| !documents.contains(id)).filter(|(_, doc)| doc.editor().is_some()).map(|(_, doc)| (doc.path.clone(), doc)).collect();
        for id in documents {
            if !self.0.contains_key(&id) && let Some(editor) = open(model, id, &mut closed, window, cx) {
                self.0.insert(id, editor);
            }
            self.take_changes(model, id, window, cx);
        }
    }

    /// Apply what others changed in document `id`: its text (the engine, or another
    /// window), or how much an output has, its caret, whether its language server goes to definitions (it
    /// may have been renamed), and how it shows a file that can be shown rendered.
    fn take_changes(&mut self, model: &WorkspaceHandle, id: DocumentId, window: &mut Window, cx: &mut Context<WorkspaceView>) {
        let Some(view) = self.0.get_mut(&id) else {
            return;
        };
        let own = model.frontend().map(TextSource::Frontend);
        let (path, text, cursor, goes_to_definitions) = {
            let workspace = model.read();
            let Some(doc) = workspace.document(id) else {
                return;
            };
            let version = doc.changes().version();
            let text = (version != view.text_revision).then(|| (version, Some(doc.changes().source()) != own, Shown::of(doc.content())));
            // The count starts again when the workspace attaches again, which moves no caret.
            let cursor = (doc.cursor_revision() > view.cursor_revision).then(|| doc.cursor());
            view.cursor_revision = doc.cursor_revision();
            view.preview.sync(&doc.path, doc.file_view(), doc.text().unwrap_or_default(), version, cx);
            (doc.path.clone(), text, cursor, workspace.goes_to_definitions(id))
        };
        view.path.clone_from(&path);
        let printed = model.read().document(id).and_then(|doc| doc.test_output().cloned());
        if let (DocView::TestOutput(output), Some(printed)) = (&mut view.view, printed) {
            output.read_more(model, id, &printed, window, cx);
        }
        if let Some((revision, theirs, shown)) = text {
            view.text_revision = revision;
            match (&view.view, shown) {
                (DocView::Editor(editor), Shown::Text(text)) if theirs => replace_text(editor, text, window, cx),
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
        if let (Some(position), Some(editor)) = (cursor, view.editor().cloned()) {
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

/// What a document shows, copied out of the engine; a view and a test are read where they are drawn, and an output in parts.
enum Shown {
    Text(String),
    Diff(Option<String>),
    View,
    Image,
    Test,
    TestOutput,
}

impl Shown {
    fn of(content: &Content) -> Self {
        match content {
            Content::Text { text, .. } => Shown::Text(text.clone()),
            Content::Diff { patch, .. } => Shown::Diff(patch.clone()),
            Content::View(_) => Shown::View,
            Content::Image => Shown::Image,
            Content::Test(_) => Shown::Test,
            Content::TestOutput(_) => Shown::TestOutput,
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

/// Where the caret of `state` is and what it selects, as the workspace takes them.
fn caret_of(state: &EditorState) -> (Position, Option<lsp_types::Range>) {
    let selected = state.selected_range();
    let selection = (!selected.is_empty())
        .then(|| lsp_types::Range::new(state.text().offset_to_position(selected.start), state.text().offset_to_position(selected.end)));
    (state.cursor_position(), selection)
}

/// The view of document `id`, just opened; `None` when the workspace has no such document.
/// A file that was open until now, as `closed` says, is shown in the editor it had.
fn open(
    model: &WorkspaceHandle,
    id: DocumentId,
    closed: &mut HashMap<PathBuf, DocEditor>,
    window: &mut Window,
    cx: &mut Context<WorkspaceView>,
) -> Option<DocEditor> {
    let (path, shown, text_revision, runs) = {
        let workspace = model.read();
        let doc = workspace.document(id)?;
        let runs = doc.is_scratch() && workspace.text_runner().is_some();
        (doc.path.clone(), Shown::of(doc.content()), doc.changes().version(), runs)
    };
    let editor = match shown {
        Shown::Text(text) => {
            let (editor, find_bar) = match closed.remove(&path).and_then(|doc| doc.release(cx)) {
                Some((editor, find_bar)) => {
                    replace_text(&editor, text, window, cx);
                    (editor, find_bar)
                }
                None => new_editor(&path, text, window, cx),
            };
            let editor = follow_editor(model, id, path, editor, find_bar, text_revision, cx);
            if let (true, Some(state)) = (runs, editor.editor()) {
                set_completions(state, model.downgrade(), id, cx);
            }
            editor
        }
        Shown::View => DocEditor::new(path, DocView::View(ViewTarget::Document(id)), None, text_revision, None, Vec::new()),
        Shown::Test => DocEditor::new(path, DocView::Test, None, text_revision, None, Vec::new()),
        Shown::TestOutput => {
            let output = OutputView::new(window, cx);
            let find_bar = cx.new(|cx| FindBar::for_editor(output.editor().clone(), window, cx));
            DocEditor::new(path, DocView::TestOutput(output), Some(find_bar), text_revision, None, Vec::new())
        }
        Shown::Image => {
            image_tab::load(model, id, &path, text_revision, cx);
            DocEditor::new(path, DocView::Image(Picture::Loading), None, text_revision, None, Vec::new())
        }
        Shown::Diff(patch) => {
            let files = patch.as_deref().and_then(|patch| DiffFile::parse(patch).ok()).unwrap_or_default();
            let state = cx.new(|cx| DiffState::new(files, cx));
            let find_bar = cx.new(|cx| FindBar::for_diff(state.clone(), window, cx));
            DocEditor::new(path, DocView::Diff(state), Some(find_bar), text_revision, None, Vec::new())
        }
    };
    Some(editor)
}

/// An editor of the file at `path`, holding `text`, and its find bar.
fn new_editor(path: &Path, text: String, window: &mut Window, cx: &mut Context<WorkspaceView>) -> (Entity<EditorState>, Entity<FindBar>) {
    let editor = cx.new(|cx| source_editor(document::language_for(path), text, window, cx));
    let find_bar = cx.new(|cx| FindBar::for_editor(editor.clone(), window, cx));
    (editor, find_bar)
}

/// The view of the text document `id` in `editor`, whose edits and caret the workspace
/// follows from now on.
fn follow_editor(
    model: &WorkspaceHandle,
    id: DocumentId,
    path: PathBuf,
    editor: Entity<EditorState>,
    find_bar: Entity<FindBar>,
    text_revision: u64,
    cx: &mut Context<WorkspaceView>,
) -> DocEditor {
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
        let (position, selection) = caret_of(editor.read(cx));
        if sent_caret.replace(Some((position, selection))) != Some((position, selection)) {
            drop(this.model.send(Command::SetCursor { id, position, selection }));
        }
    });
    DocEditor::new(path, DocView::Editor(editor), Some(find_bar), text_revision, Some(marks), vec![changes, edits, caret])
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
    pub(in crate::workspace) fn caret_symbol(&self, cx: &App) -> Option<(PathBuf, Position)> {
        let (id, path) = self.model.read().docs().active().map(|doc| (doc.id(), doc.path.clone()))?;
        if !self.model.read().goes_to_definitions(id) {
            return None;
        }
        let state = self.editors.editor(id)?.read(cx);
        Some((path, protocol_position(state.text(), state.cursor())))
    }

    /// Open the file `uri` names with the caret at `position`, a protocol position (UTF-16 columns).
    fn show_definition(&mut self, uri: Uri, position: Position, window: &mut Window, cx: &mut Context<Self>) {
        self.send(Command::OpenUri { uri, position }, window, cx);
    }

    /// Select `len` bytes from the active editor's caret (a search match it was put on).
    pub(in crate::workspace) fn select_from_cursor(&mut self, len: usize, cx: &mut Context<Self>) {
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
    pub(in crate::workspace) fn click_gutter(&mut self, id: DocumentId, position: Point<Pixels>, window: &mut Window, cx: &mut Context<Self>) -> bool {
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

/// Byte `offset` of `text` as language servers say a position: a line, and a column in
/// UTF-16 units.
fn protocol_position(text: &Rope, offset: usize) -> Position {
    let point = text.offset_to_point(offset);
    let line = text.slice_line(point.row).to_string();
    Position::new(point.row as u32, utf16_column(&line, point.column))
}

/// Go to Definition for one editor with code intelligence.
struct Definitions {
    workspace: WeakWorkspaceHandle,
    id: DocumentId,
}

impl DefinitionProvider for Definitions {
    fn definitions(&self, text: &Rope, offset: usize, _: &mut Window, cx: &mut App) -> Task<anyhow::Result<Vec<LocationLink>>> {
        let position = protocol_position(text, offset);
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
