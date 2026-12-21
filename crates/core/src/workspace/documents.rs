//! The documents of a workspace: files open in editors and read-only diff tabs.
//! Opening, saving, closing and reloading them; frontends draw them.
//!
//! The engine holds each document's text. A frontend's editor reports its edits
//! ([`Workspace::set_document_text`]) and caret ([`Workspace::set_cursor`]). Every
//! change of the text grows its version and says who made it, so each frontend
//! takes the changes others made (the engine reading the disk again, another
//! window); when the engine moves the caret, the cursor revision grows.

use std::collections::HashSet;
use std::path::{Path, PathBuf};

use lsp_types::{Position, Range};
use serde::{Deserialize, Serialize};

use super::Workspace;
use super::tab_list::TabList;
use super::Focus;
use crate::document::{self, DiskVersion, TextFormat};
use crate::events::{DocumentId, FrontendId};
use crate::git::{Change, ChangeKind};
use crate::paths::{self, same_path};
use crate::plugin::view::View;
use crate::runtime;

/// An open document. Frontends of another process get it without the text of a
/// file document, which travels on its own as the changes made to it.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Document {
    id: DocumentId,
    pub path: PathBuf,
    pub title: String,
    content: Content,
    dirty: bool,
    /// Where the caret is: zero-based line and character column.
    cursor: Position,
    /// The text selected in a window's editor, in lines and character columns; `None` when none is.
    selection: Option<Range>,
    /// Who changed the text, and how many times.
    changes: TextChanges,
    /// Grows when the engine moves the caret.
    cursor_revision: u64,
    /// A text that is never saved (a query); it has no file and never has unsaved changes.
    #[serde(default)]
    scratch: bool,
    /// Where its text runs, for a project whose plugin runs text (the database of a query).
    #[serde(default)]
    context: Option<String>,
    /// What the plugin's actions that open a scratch text know it by (the first rows of a
    /// table); `None` for others.
    #[serde(default)]
    scratch_key: Option<String>,
    /// How the tab shows a file that can be shown rendered (Markdown, SVG); `None` for
    /// other files and for diffs.
    file_view: Option<FileView>,
    /// The results of its last run (a query's), shown under its text: a view per result
    /// and its messages; empty before it runs.
    #[serde(default)]
    results: TabList<ResultView>,
    /// The file as the text was last read from or written to it, so that saving does
    /// not replace what something else wrote meanwhile; `None` for a diff, and in a
    /// copy of a workspace.
    #[serde(skip)]
    disk: Option<DiskVersion>,
}

/// A result of a document's run (a query's): a grid of rows, or its messages.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ResultView {
    /// Identifies the result while it is shown, among every document's.
    pub id: u64,
    pub view: View,
}

/// How the tab of a file that can be shown rendered (Markdown, SVG) shows it: its
/// source in the editor, or rendered.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum FileView {
    Source,
    Preview,
}

impl FileView {
    /// Text documents with a renderer open in preview on every frontend.
    pub fn initial(path: &Path) -> Option<Self> {
        document::preview_kind(path).map(|_| Self::Preview)
    }

    /// The other side of the Source / Preview switch.
    pub fn toggled(self) -> Self {
        match self {
            Self::Source => Self::Preview,
            Self::Preview => Self::Source,
        }
    }
}

/// What a document tab shows: a file to edit, an image, or a file's git changes (read-only).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum Content {
    Text {
        #[serde(skip)]
        text: String,
        format: TextFormat,
    },
    /// The change, the repository it is in, and its patch once `git diff` has answered.
    Diff { change: Change, root: PathBuf, patch: Option<String> },
    /// A grid or text of the project's plugin (a table's rows to edit, its design).
    View(View),
    /// An image file, shown as a picture; frontends read its bytes ([`Workspace::image_bytes`]).
    Image,
}

/// What closing a document does with its unsaved changes.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Unsaved {
    /// Keep them: a document with unsaved changes stays open.
    Keep,
    /// Throw away the text of version `version` as it was shown, with what the closing
    /// frontend typed since; when anyone else changed the text since, it stays open.
    Discard { version: u64 },
}

/// Why a document was not saved.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum SaveError {
    /// Something else wrote the file since the document read or wrote it: saving would
    /// replace that. Reload the document, or save again over it.
    ChangedOnDisk,
    /// The document cannot be saved, or writing it failed: why.
    Failed(String),
}

impl std::fmt::Display for SaveError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            SaveError::ChangedOnDisk => f.write_str("the file changed on disk since it was opened: reload it, or save over it"),
            SaveError::Failed(why) => f.write_str(why),
        }
    }
}

impl std::error::Error for SaveError {}

/// A document Save All did not save, and why.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SaveFailure {
    pub path: PathBuf,
    pub error: SaveError,
}

impl std::fmt::Display for SaveFailure {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}: {}", self.path.display(), self.error)
    }
}

/// Who changed a document's text.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum TextSource {
    /// The engine: it read the file again, or a diff's patch arrived.
    Engine,
    /// A frontend's editor.
    Frontend(FrontendId),
}

/// The versions of a document's text: how many changes it had, who made the last
/// one, and the last one someone else made before that.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct TextChanges {
    last: (u64, TextSource),
    previous_other: Option<(u64, TextSource)>,
}

impl Default for TextChanges {
    fn default() -> Self {
        Self { last: (0, TextSource::Engine), previous_other: None }
    }
}

impl TextChanges {
    /// The version of the text: it grows with every change.
    pub fn version(&self) -> u64 {
        self.last.0
    }

    /// Who made the last change.
    pub fn source(&self) -> TextSource {
        self.last.1
    }

    /// Whether anyone but `source` changed the text after `version`.
    pub fn changed_by_others_since(&self, version: u64, source: TextSource) -> bool {
        let others = if self.last.1 != source {
            Some(self.last)
        } else {
            self.previous_other
        };
        others.is_some_and(|(changed, _)| changed > version)
    }

    fn record(&mut self, source: TextSource) {
        if source != self.last.1 {
            self.previous_other = Some(self.last);
        }
        self.last = (self.last.0 + 1, source);
    }
}

#[derive(Clone, Copy)]
pub(super) struct Presentation {
    pub id: DocumentId,
    pub(super) cursor: Position,
    pub(super) selection: Option<Range>,
    revision: u64,
    view: Option<FileView>,
}

impl Document {
    pub(super) fn presentation(&self) -> Presentation {
        Presentation { id: self.id, cursor: self.cursor, selection: self.selection, revision: self.cursor_revision, view: self.file_view }
    }

    pub(super) fn present(&mut self, state: &Presentation) {
        self.cursor = state.cursor;
        self.selection = state.selection;
        self.cursor_revision = state.revision;
        self.file_view = file_view_for(&self.path, &self.content, state.view);
    }

    pub(super) fn reset_presentation(&mut self) {
        self.present(&Presentation { id: self.id, cursor: Position::default(), selection: None, revision: 0, view: None });
    }

    fn new(path: PathBuf, content: Content) -> Self {
        let title = paths::file_name(&path);
        let file_view = file_view_for(&path, &content, None);
        Self {
            id: DocumentId::next(),
            path,
            title,
            content,
            dirty: false,
            cursor: Position::default(),
            selection: None,
            changes: TextChanges::default(),
            cursor_revision: 0,
            scratch: false,
            context: None,
            scratch_key: None,
            file_view,
            results: TabList::default(),
            disk: None,
        }
    }

    /// A text that is never saved (a query), running in `context`, known by `key`.
    pub(super) fn scratch(path: PathBuf, title: String, key: Option<String>, text: String, context: Option<String>) -> Self {
        let mut doc = Self::new(path, Content::Text { text, format: TextFormat::default() });
        doc.title = title;
        doc.scratch = true;
        doc.scratch_key = key;
        doc.context = context;
        doc
    }

    /// A tab showing the plugin's `view`.
    pub(super) fn of_view(path: PathBuf, view: View) -> Self {
        let mut doc = Self::new(path, Content::View(view));
        if let Content::View(view) = &doc.content {
            doc.title = view.title.clone();
        }
        doc
    }

    pub(super) fn content_mut(&mut self) -> &mut Content {
        &mut self.content
    }

    pub(super) fn set_context(&mut self, context: Option<String>) {
        self.context = context;
    }

    /// The document now shows the file at `path`, which it moved or was renamed to.
    pub(super) fn move_to(&mut self, path: PathBuf) {
        self.title = paths::file_name(&path);
        self.file_view = file_view_for(&path, &self.content, self.file_view);
        self.path = path;
    }

    /// Identifies the document for as long as it is open. Its tab may move and
    /// other tabs may close meanwhile; the id stays.
    pub fn id(&self) -> DocumentId {
        self.id
    }

    pub fn content(&self) -> &Content {
        &self.content
    }

    /// The text of a text document; `None` for a diff or a view.
    pub fn text(&self) -> Option<&str> {
        match &self.content {
            Content::Text { text, .. } => Some(text),
            Content::Diff { .. } | Content::View(_) | Content::Image => None,
        }
    }

    /// The text of a text document, to change it in a copy of a workspace.
    pub fn text_mut(&mut self) -> Option<&mut String> {
        match &mut self.content {
            Content::Text { text, .. } => Some(text),
            Content::Diff { .. } | Content::View(_) | Content::Image => None,
        }
    }

    pub fn is_diff(&self) -> bool {
        matches!(self.content, Content::Diff { .. })
    }

    /// The plugin's view the tab shows, when it shows one.
    pub fn view(&self) -> Option<&View> {
        match &self.content {
            Content::View(view) => Some(view),
            Content::Text { .. } | Content::Diff { .. } | Content::Image => None,
        }
    }

    pub(super) fn view_mut(&mut self) -> Option<&mut View> {
        match &mut self.content {
            Content::View(view) => Some(view),
            Content::Text { .. } | Content::Diff { .. } | Content::Image => None,
        }
    }

    /// The results of its last run, shown under its text.
    pub fn results(&self) -> &TabList<ResultView> {
        &self.results
    }

    pub(super) fn results_mut(&mut self) -> &mut TabList<ResultView> {
        &mut self.results
    }

    /// Whether it is a text that is never saved (a query).
    pub fn is_scratch(&self) -> bool {
        self.scratch
    }

    /// Whether it shows a file on disk, as text or as an image: not a diff, a view or a scratch text.
    pub fn is_on_disk(&self) -> bool {
        match self.content {
            Content::Text { .. } => !self.scratch,
            Content::Image => true,
            Content::Diff { .. } | Content::View(_) => false,
        }
    }

    /// Where its text runs (the database of a query).
    pub fn context(&self) -> Option<&str> {
        self.context.as_deref()
    }

    /// What the plugin knows the tab by: its view's key, or its scratch text's.
    pub fn plugin_key(&self) -> Option<&str> {
        match self.view() {
            Some(view) => Some(&view.key),
            None => self.scratch_key.as_deref(),
        }
    }

    /// Whether this is the tab of the file `path`; a diff tab of that file is not.
    pub fn is_file(&self, path: &Path) -> bool {
        self.is_on_disk() && same_path(&self.path, path)
    }

    /// Check the version the user confirmed, including when a remote client
    /// projects a close while the host is still processing earlier edits.
    pub fn check_close(&self, unsaved: Unsaved, origin: FrontendId) -> anyhow::Result<()> {
        if self.dirty {
            match unsaved {
                Unsaved::Keep => anyhow::bail!("{} has unsaved changes, so it stays open", self.title),
                Unsaved::Discard { version } => anyhow::ensure!(
                    !self.changes.changed_by_others_since(version, TextSource::Frontend(origin)),
                    "{} changed after it was asked to close, so it stays open",
                    self.title
                ),
            }
        }
        Ok(())
    }

    /// Whether it has changes not saved yet.
    pub fn is_dirty(&self) -> bool {
        self.dirty
    }

    /// In a copy of a workspace: an editor of the copy changed the text, which the
    /// workspace has not taken yet, so the copy shows it unsaved meanwhile.
    pub fn mark_edited(&mut self) {
        self.dirty = true;
    }

    pub fn cursor(&self) -> Position {
        self.cursor
    }

    /// The text selected in a window's editor, in lines and character columns.
    pub fn selection(&self) -> Option<Range> {
        self.selection
    }

    /// The text of [`Self::selection`].
    pub fn selected_text(&self) -> Option<String> {
        let (range, text) = (self.selection?, self.text()?);
        let (start, end) = (byte_offset(text, range.start), byte_offset(text, range.end));
        text.get(start.min(end)..start.max(end)).map(str::to_string)
    }

    /// Who changed the text, and how many times.
    pub fn changes(&self) -> TextChanges {
        self.changes
    }

    pub fn cursor_revision(&self) -> u64 {
        self.cursor_revision
    }

    /// How the tab shows the file, when it can be shown rendered (Markdown, SVG).
    pub fn file_view(&self) -> Option<FileView> {
        self.file_view
    }

    /// Put the caret at `position`, as the engine moving it.
    fn move_cursor(&mut self, position: Position) {
        self.cursor = position;
        self.cursor_revision += 1;
    }
}

/// How a document of `content` showing the file `path` shows it: as it did
/// (`current`) or rendered while it can be shown rendered, and `None` otherwise.
fn file_view_for(path: &Path, content: &Content, current: Option<FileView>) -> Option<FileView> {
    match content {
        Content::Text { .. } => FileView::initial(path).map(|initial| current.unwrap_or(initial)),
        _ => None,
    }
}

impl TabList<Document> {
    /// Add the tab of an image, whose bytes are requested separately by id.
    pub fn add_image(&mut self, path: PathBuf) -> usize {
        self.push(Document::new(path, Content::Image))
    }

    pub(super) fn position_of(&self, id: DocumentId) -> Option<usize> {
        self.position(|doc| doc.id() == id)
    }
}

impl Workspace {
    fn persist_tabs(&mut self) {
        if self.local_editors.is_none() {
            self.persist();
        }
    }

    /// The tab of the file `path`, when it is open (diff tabs aside).
    pub fn file_document(&self, path: &Path) -> Option<usize> {
        self.docs.tabs.position(|d| d.is_file(path))
    }

    pub(super) fn file_buffer(&self, path: &Path) -> Option<usize> {
        self.docs.position(|d| d.is_file(path))
    }

    fn document_mut(&mut self, id: DocumentId) -> Option<&mut Document> {
        self.docs.iter_mut().find(|d| d.id == id)
    }

    /// The tab of document `id`; an error when it was closed.
    fn document_index(&self, id: DocumentId) -> anyhow::Result<usize> {
        self.docs.tabs.position_of(id).ok_or_else(|| anyhow::anyhow!("The document was closed"))
    }

    /// Open `path` in a tab, or show its tab when it is open already.
    pub fn open_file(&mut self, path: &Path, focus: bool) {
        if let Some(ix) = self.file_buffer(path) {
            let already_visible = ix < self.docs.tabs.len();
            let ix = self.docs.show(ix);
            self.activate_document(ix, focus);
            if !already_visible {
                self.persist_tabs();
            }
            return;
        }
        if document::is_image(path) {
            let ix = self.docs.tabs.add_image(path.to_path_buf());
            self.activate_document(ix, focus);
            self.persist_tabs();
            return;
        }
        let loaded = match document::read(path) {
            Ok(loaded) => loaded,
            Err(e) => {
                self.report_error(format!("Cannot open {}: {e}", path.display()));
                return;
            }
        };
        let mut doc = Document::new(path.to_path_buf(), Content::Text { text: loaded.text, format: loaded.format });
        doc.disk = Some(loaded.version);
        let ix = self.docs.tabs.push(doc);
        self.server_doc_opened(path);
        self.activate_document(ix, focus);
        self.persist_tabs();
    }

    /// Open `path` with the caret on one-based `line` and `column` (in characters).
    pub fn open_at(&mut self, path: &Path, line: usize, column: usize) {
        let position = Position::new(line.saturating_sub(1) as u32, column.saturating_sub(1) as u32);
        self.open_position(path, position, false);
    }

    /// Show the tab at `ix`, giving it the keyboard when `focus` is set.
    pub fn activate_document(&mut self, ix: usize, focus: bool) {
        if self.docs.tabs.active_index() != Some(ix) {
            self.remember_location();
        }
        self.docs.tabs.activate(ix);
        if focus && let Some(doc) = self.docs.tabs.get(ix) {
            self.request_focus(Focus::Document(doc.id));
        }
        self.changed();
    }

    /// Save document `id`. It is not saved over a file something else wrote since the
    /// document read it, unless `overwrite` says to: [`SaveError::ChangedOnDisk`].
    pub fn save_document(&mut self, id: DocumentId, overwrite: bool) -> Result<(), SaveError> {
        let Some(doc) = self.docs.iter().find(|d| d.id == id) else {
            return Err(SaveError::Failed("The document was closed".into()));
        };
        if doc.scratch {
            return Err(SaveError::Failed(format!("{} is never saved", doc.title)));
        }
        let Content::Text { text, format } = &doc.content else {
            return Err(SaveError::Failed(format!("{} is not a file, which is saved", doc.title)));
        };
        let on_disk = document::disk_version(&doc.path).map_err(|e| SaveError::Failed(format!("Save failed: {e}")));
        let written = on_disk.and_then(|on_disk| match overwrite || doc.disk.is_none() || on_disk == doc.disk {
            true => document::save(&doc.path, text, *format).map_err(|e| SaveError::Failed(format!("Save failed: {e}"))),
            false => Err(SaveError::ChangedOnDisk),
        });
        match written {
            Ok(version) => {
                let path = doc.path.clone();
                if let Some(doc) = self.document_mut(id) {
                    doc.dirty = false;
                    doc.disk = Some(version);
                }
                self.server_doc_saved(&path);
                self.changed();
                Ok(())
            }
            Err(error) => Err(error),
        }
    }

    /// Save every document with unsaved changes; the error lists those not saved, and why.
    pub fn save_all(&mut self) -> Result<(), Vec<SaveFailure>> {
        let dirty: Vec<(DocumentId, PathBuf)> = self.docs.iter().filter(|d| d.dirty).map(|d| (d.id, d.path.clone())).collect();
        let failures: Vec<SaveFailure> = dirty.into_iter().filter_map(|(id, path)| self.save_document(id, false).err().map(|error| SaveFailure { path, error })).collect();
        match failures.is_empty() {
            true => Ok(()),
            false => Err(failures),
        }
    }

    /// Close document `id`; what happens to its unsaved changes is what `unsaved` says.
    /// `origin` is the frontend closing it. Fails, and the document stays open, when
    /// it has unsaved changes it is not to throw away.
    pub fn close_document(&mut self, id: DocumentId, unsaved: Unsaved, origin: FrontendId) -> anyhow::Result<()> {
        let ix = self.document_index(id)?;
        self.docs[ix].check_close(unsaved, origin)?;
        if self.docs.tabs.active_index() == Some(ix) {
            self.remember_location();
        }
        self.release_tab(ix);
        if let Some(a) = self.docs.tabs.active_index() {
            self.activate_document(a, true);
        }
        self.persist_tabs();
        self.changed();
        Ok(())
    }

    /// Read document `id`'s file again, throwing its unsaved changes away.
    pub fn reload_document(&mut self, id: DocumentId) -> anyhow::Result<()> {
        let ix = self.document_index(id)?;
        let path = self.docs[ix].path.clone();
        anyhow::ensure!(!self.docs[ix].is_diff(), "{} is a diff, which is read from git", self.docs[ix].title);
        if matches!(self.docs[ix].content, Content::Image) {
            self.image_changed(ix);
            return Ok(());
        }
        let loaded = document::read(&path).map_err(|e| anyhow::anyhow!("Cannot read {}: {e}", path.display()))?;
        self.take_from_disk(ix, loaded);
        Ok(())
    }

    /// Close the tab at `ix`, saved or not; the tab shown next takes the keyboard when
    /// `focus` says so.
    pub(super) fn remove_document(&mut self, ix: usize, focus: bool) {
        if self.docs.tabs.active_index() == Some(ix) {
            self.remember_location();
        }
        let visible = ix < self.docs.tabs.len();
        self.drop_buffer(ix);
        if !visible {
            self.changed();
            return;
        }
        if let Some(a) = self.docs.tabs.active_index() {
            self.activate_document(a, focus);
        }
        self.persist_tabs();
        self.changed();
    }

    /// Move the document tab at `from` to `to`; the open files are remembered in that order.
    pub fn move_document(&mut self, from: usize, to: usize) {
        self.docs.tabs.move_item(from, to);
        self.persist_tabs();
        self.changed();
    }

    /// Close every tab but document `keep`'s; tabs with unsaved changes stay too.
    pub fn close_others(&mut self, keep: DocumentId) {
        if self.docs.tabs.position_of(keep).is_none() {
            return;
        }
        let clean: Vec<usize> = (0..self.docs.tabs.len()).rev().filter(|&i| self.docs[i].id != keep && !self.docs[i].dirty).collect();
        for ix in clean {
            self.release_tab(ix);
        }
        if let Some(ix) = self.docs.tabs.position_of(keep) {
            self.activate_document(ix, true);
        }
        self.persist_tabs();
    }

    /// The editor of frontend `editor` changed the text: the document has unsaved
    /// changes, the language server hears about them, and so do the other frontends.
    pub fn set_document_text(&mut self, id: DocumentId, new_text: String, editor: FrontendId) {
        let Some(doc) = self.document_mut(id) else {
            return;
        };
        let Content::Text { text, .. } = &mut doc.content else {
            return;
        };
        *text = new_text;
        doc.changes.record(TextSource::Frontend(editor));
        doc.dirty = !doc.scratch;
        let path = doc.path.clone();
        if self.clients.contains_key(&editor) {
            self.remember_editor(Some(editor));
        }
        self.server_text_changed(&path);
        self.changed();
    }

    /// Show document `id`, a file that can be shown rendered, as its source or rendered.
    pub fn set_file_view(&mut self, id: DocumentId, view: FileView) -> anyhow::Result<()> {
        let doc = self.document_mut(id).ok_or_else(|| anyhow::anyhow!("The document was closed"))?;
        anyhow::ensure!(doc.file_view.is_some(), "{} is not a Markdown or SVG file", doc.title);
        doc.file_view = Some(view);
        self.changed();
        Ok(())
    }

    /// An editor's caret moved, or what it selects changed (`None`: nothing is selected).
    pub fn set_cursor(&mut self, id: DocumentId, position: Position, selection: Option<Range>) {
        if let Some(doc) = self.document_mut(id) {
            doc.cursor = position;
            doc.selection = selection;
        }
    }

    /// The text of the file `path` and whether it has unsaved changes: its tab's
    /// text when it is open, unsaved changes included, else the file's on disk.
    pub fn file_text(&self, path: &Path) -> anyhow::Result<(String, bool)> {
        if let Some(doc) = self.file_buffer(path).map(|ix| &self.docs[ix]) {
            return Ok((doc.text().unwrap_or_default().to_string(), doc.dirty));
        }
        let (text, _) = document::load(path).map_err(|e| anyhow::anyhow!("Cannot read {}: {e}", path.display()))?;
        Ok((text, false))
    }

    /// Give the file `path` the text `text`, as the editor of frontend `editor` typing
    /// it, and save it when `save` is set. An open file changes in its tab, where every
    /// window sees the change; a file not open changes on disk, or, unsaved, in a tab
    /// opened for it. A file that does not exist is created first, as Add File does.
    /// Returns whether it was created.
    pub fn write_file(&mut self, path: &Path, text: String, save: bool, editor: FrontendId) -> anyhow::Result<bool> {
        let created = !path.exists();
        if created {
            let dir = path.parent().ok_or_else(|| anyhow::anyhow!("{} has no folder", path.display()))?;
            self.create_path(dir, &paths::file_name(path), false)?;
        }
        let ix = match self.file_buffer(path) {
            Some(ix) => ix,
            None if save => {
                let (_, format) = document::load(path).map_err(|e| anyhow::anyhow!("Cannot read {}: {e}", path.display()))?;
                document::save(path, &text, format).map_err(|e| anyhow::anyhow!("Cannot write {}: {e}", path.display()))?;
                self.server_file_written(path, &text);
                return Ok(created);
            }
            None => {
                self.open_file(path, false);
                self.file_buffer(path).ok_or_else(|| anyhow::anyhow!("Cannot open {}", path.display()))?
            }
        };
        let id = self.docs[ix].id;
        self.set_document_text(id, text, editor);
        if save {
            self.save_document(id, false).map_err(|error| anyhow::anyhow!("Could not save {}: {error}", path.display()))?;
        }
        Ok(created)
    }

    /// Show `change`'s diff in a read-only tab (reusing that file's diff tab if open).
    /// An image's diff has no lines to show, so a changed image still on the disk
    /// opens as its picture instead.
    pub fn open_diff(&mut self, change: Change, root: PathBuf) {
        if document::is_image(&change.path) && change.kind != ChangeKind::Deleted {
            self.open_file(&change.path, true);
            return;
        }
        let existing = self.docs.tabs.position(|d| d.is_diff() && d.path == change.path);
        let ix = match existing {
            Some(ix) => {
                if let Content::Diff { change: c, root: r, .. } = &mut self.docs[ix].content {
                    *c = change;
                    *r = root;
                }
                ix
            }
            None => self.docs.tabs.push(Document::new(change.path.clone(), Content::Diff { change, root, patch: None })),
        };
        self.reload_diff(ix);
        self.activate_document(ix, true);
    }

    /// Close the diff tabs of files of the repository at `root` that are no longer
    /// among its `changes`: committed, or their changes undone.
    pub(super) fn close_settled_diffs(&mut self, root: &Path, changes: &[Change]) {
        for ix in (0..self.docs.len()).rev() {
            let settled = match &self.docs[ix].content {
                Content::Diff { change, root: diff_root, .. } => same_path(diff_root, root) && !changes.iter().any(|c| same_path(&c.path, &change.path)),
                _ => false,
            };
            if settled {
                self.remove_document(ix, false);
            }
        }
    }

    /// Read the diff of a diff tab again, in the background.
    fn reload_diff(&mut self, ix: usize) {
        let doc = &self.docs[ix];
        let Content::Diff { change, root, .. } = &doc.content else {
            return;
        };
        let (id, change, root) = (doc.id, change.clone(), root.clone());
        let this = self.this.clone();
        runtime::spawn(async move {
            let patch = runtime::background(move || crate::git::diff(&root, &change)).await;
            let _ = this.update(|this| {
                let Some(doc) = this.document_mut(id) else {
                    return;
                };
                if let Content::Diff { patch: shown, .. } = &mut doc.content {
                    *shown = Some(patch);
                    doc.changes.record(TextSource::Engine);
                    this.changed();
                }
            });
        })
        .detach();
    }

    /// Bring the tabs in line with the disk after other tools changed files: diffs are
    /// read again, and so are the documents without unsaved changes. `structure` says
    /// files were created, removed or renamed, which can concern any document. A
    /// document with unsaved changes keeps the version of the file it read, so saving
    /// it does not replace what was written meanwhile.
    pub(super) fn reload_changed_docs(&mut self, structure: bool, modified: &HashSet<PathBuf>) {
        let concerns = |doc: &Document| structure || modified.iter().any(|p| same_path(p, &doc.path));
        for ix in 0..self.docs.len() {
            let doc = &self.docs[ix];
            if !concerns(doc) {
                continue;
            }
            match doc.content {
                Content::Diff { .. } => self.reload_diff(ix),
                Content::Image => self.image_changed(ix),
                Content::Text { .. } | Content::View(_) => {}
            }
        }
        for ix in 0..self.docs.len() {
            let doc = &self.docs[ix];
            if doc.dirty || doc.text().is_none() || !doc.is_on_disk() || !concerns(doc) {
                continue;
            }
            if let Ok(loaded) = document::read(&doc.path) {
                self.take_from_disk(ix, loaded);
            }
        }
    }

    /// The image file of the document at `ix` may have changed: its version grows, so
    /// that frontends read its bytes again.
    fn image_changed(&mut self, ix: usize) {
        self.docs[ix].changes.record(TextSource::Engine);
        self.changed();
    }

    /// The bytes of image document `id`'s file, read in the background.
    pub fn image_bytes(&self, id: DocumentId) -> impl Future<Output = anyhow::Result<Vec<u8>>> + use<> {
        let path = self.docs.iter().find(|d| d.id == id && matches!(d.content, Content::Image)).map(|d| d.path.clone());
        async move {
            let path = path.ok_or_else(|| anyhow::anyhow!("The image was closed"))?;
            let read = path.clone();
            runtime::background(move || std::fs::read(read)).await.map_err(|e| anyhow::anyhow!("Cannot read {}: {e}", path.display()))
        }
    }

    /// The document at `ix` shows the file as `loaded` read it, without unsaved changes.
    /// Its text changes only when it differs, but the format and version always follow
    /// the file (a BOM or line ends changed alone).
    fn take_from_disk(&mut self, ix: usize, loaded: document::Loaded) {
        let doc = &mut self.docs[ix];
        let was_dirty = std::mem::replace(&mut doc.dirty, false);
        doc.disk = Some(loaded.version);
        let Content::Text { text, format } = &mut doc.content else {
            return;
        };
        *format = loaded.format;
        if *text == loaded.text {
            if was_dirty {
                self.changed();
            }
            return;
        }
        *text = loaded.text;
        doc.changes.record(TextSource::Engine);
        // Keep the caret where it was, clamped to the new text.
        doc.cursor = clamp(text, doc.cursor);
        let path = doc.path.clone();
        self.server_text_changed(&path);
        self.server_doc_saved(&path);
        self.changed();
    }

    /// Put the caret of the document at `ix` on `position` (characters, or UTF-16
    /// code units when `utf16` is set, as language servers count).
    pub(super) fn move_cursor(&mut self, ix: usize, position: Position, utf16: bool) {
        let Some(doc) = self.docs.tabs.get_mut(ix) else {
            return;
        };
        let Some(text) = doc.text() else {
            return;
        };
        let position = if utf16 {
            let line = text.split('\n').nth(position.line as usize).unwrap_or_default();
            Position::new(position.line, crate::language_server::char_column(line, position.character))
        } else {
            position
        };
        let position = clamp(text, position);
        doc.move_cursor(position);
        self.changed();
    }
}

/// What Save All did not save, for the user: how many files, and each with why.
pub(super) fn describe_failures(failures: &[SaveFailure]) -> String {
    let each: Vec<String> = failures.iter().map(SaveFailure::to_string).collect();
    format!("{} file(s) could not be saved: {}", failures.len(), each.join("; "))
}

/// Where `position` (a line and a character column) is in `text`, in bytes; the end
/// of its line, or of the text, when it is past them.
fn byte_offset(text: &str, position: Position) -> usize {
    let mut line_start = 0;
    for _ in 0..position.line {
        match text[line_start..].find('\n') {
            Some(end) => line_start += end + 1,
            None => return text.len(),
        }
    }
    let line = text[line_start..].split('\n').next().unwrap_or_default();
    line_start + line.char_indices().nth(position.character as usize).map_or(line.len(), |(ix, _)| ix)
}

/// `position` moved inside `text`: on its last line at most, and on the line's last character at most.
fn clamp(text: &str, position: Position) -> Position {
    let lines: Vec<&str> = text.split('\n').collect();
    let line = (position.line as usize).min(lines.len().saturating_sub(1));
    let characters = lines.get(line).map_or(0, |l| l.trim_end_matches('\r').chars().count());
    Position::new(line as u32, position.character.min(characters as u32))
}

#[cfg(test)]
mod tests {
    use lsp_types::Position;

    use lsp_types::Range;

    use std::collections::HashSet;
    use std::fs;

    use super::{Content, Document, FileView, SaveError, Unsaved, clamp};
    use crate::document::TextFormat;
    use crate::events::FrontendId;
    use crate::git::{Change, ChangeKind};
    use crate::workspace::WorkspaceState as _;
    use crate::workspace::test_support::{scratch_dir, workspace};

    #[test]
    fn positions_stay_inside_the_text() {
        assert_eq!(clamp("ab\ncdé\r\n", Position::new(1, 9)), Position::new(1, 3));
        assert_eq!(clamp("ab\ncd", Position::new(7, 1)), Position::new(1, 1));
        assert_eq!(clamp("", Position::new(3, 3)), Position::new(0, 0));
    }

    #[test]
    fn the_selected_text_is_read_by_lines_and_characters() {
        let content = Content::Text { text: "héllo\nwörld\n".into(), format: TextFormat::default() };
        let mut doc = Document::new("a.txt".into(), content);
        assert_eq!(doc.selected_text(), None);
        doc.selection = Some(Range::new(Position::new(0, 1), Position::new(1, 2)));
        assert_eq!(doc.selected_text().as_deref(), Some("éllo\nwö"));
        doc.selection = Some(Range::new(Position::new(1, 3), Position::new(9, 0)));
        assert_eq!(doc.selected_text().as_deref(), Some("ld\n"));
    }

    #[test]
    fn a_markdown_file_opens_rendered_and_keeps_its_view_while_it_stays_markdown() {
        let text = || Content::Text { text: "# Title\n".into(), format: TextFormat::default() };
        assert_eq!(Document::new("notes.txt".into(), text()).file_view(), None);
        let mut doc = Document::new("README.md".into(), text());
        assert_eq!(doc.file_view(), Some(FileView::Preview));
        doc.file_view = Some(FileView::Source);
        doc.move_to("docs/README.markdown".into());
        assert_eq!(doc.file_view(), Some(FileView::Source));
        doc.move_to("docs/README.txt".into());
        assert_eq!(doc.file_view(), None);
        doc.move_to("docs/README.md".into());
        assert_eq!(doc.file_view(), Some(FileView::Preview));
    }

    #[test]
    fn an_svg_file_opens_rendered() {
        let svg = Content::Text { text: "<svg/>".into(), format: TextFormat::default() };
        assert_eq!(Document::new("logo.svg".into(), svg).file_view(), Some(FileView::Preview));
    }

    #[test]
    fn a_markdown_file_s_changes_are_not_rendered() {
        let change = Change { path: "README.md".into(), rel: "README.md".into(), kind: ChangeKind::Modified, original: None };
        let doc = Document::new("README.md".into(), Content::Diff { change, root: ".".into(), patch: None });
        assert_eq!(doc.file_view(), None);
    }

    #[test]
    fn an_image_s_changes_open_as_its_picture_unless_it_was_deleted() {
        let dir = scratch_dir("image-changes");
        let change = |kind| Change { path: dir.join("icon.png"), rel: "icon.png".into(), kind, original: None };
        workspace().update(|w| {
            w.open_diff(change(ChangeKind::Untracked), dir.clone());
            assert!(matches!(w.docs()[0].content, Content::Image));
            w.open_diff(change(ChangeKind::Deleted), dir.clone());
            assert_eq!(w.docs().len(), 2);
            assert!(w.docs()[1].is_diff());
        });
    }

    #[test]
    fn a_close_asked_before_the_tabs_moved_closes_the_document_it_was_asked_for() {
        let dir = scratch_dir("stale-close");
        let (a, b) = (dir.join("a.txt"), dir.join("b.txt"));
        fs::write(&a, "a\n").unwrap();
        fs::write(&b, "original\n").unwrap();
        workspace().update(|w| {
            w.open_file(&a, false);
            w.open_file(&b, false);
            let close_a = w.docs()[0].id();
            w.write_file(&b, "unsaved".into(), false, FrontendId::next()).unwrap();
            w.move_document(1, 0);
            w.close_document(close_a, Unsaved::Keep, FrontendId::next()).unwrap();
            assert_eq!(w.docs().len(), 1);
            assert_eq!(w.file_text(&b).unwrap(), ("unsaved".to_string(), true));
            let b_id = w.docs()[0].id();
            assert!(w.close_document(b_id, Unsaved::Keep, FrontendId::next()).is_err(), "unsaved changes were closed without being discarded");
        });
    }

    #[test]
    fn a_discard_does_not_throw_away_what_someone_else_typed_since() {
        let dir = scratch_dir("stale-discard");
        let path = dir.join("a.txt");
        fs::write(&path, "original\n").unwrap();
        let (user, agent) = (FrontendId::next(), FrontendId::next());
        workspace().update(|w| {
            w.write_file(&path, "typed".into(), false, user).unwrap();
            let id = w.docs()[0].id();
            let seen = w.docs()[0].changes().version();
            w.write_file(&path, "typed, then the agent".into(), false, agent).unwrap();
            assert!(w.close_document(id, Unsaved::Discard { version: seen }, user).is_err());
            w.write_file(&path, "typed again".into(), false, user).unwrap();
            let seen = w.docs()[0].changes().version();
            w.write_file(&path, "and more".into(), false, user).unwrap();
            w.close_document(id, Unsaved::Discard { version: seen }, user).unwrap();
            assert!(w.docs().is_empty());
        });
    }

    #[test]
    fn saving_does_not_replace_what_another_program_wrote_unless_told_to() {
        let dir = scratch_dir("external-change");
        let path = dir.join("a.txt");
        fs::write(&path, "original\n").unwrap();
        workspace().update(|w| {
            w.write_file(&path, "local".into(), false, FrontendId::next()).unwrap();
            let id = w.docs()[0].id();
            w.save_document(id, false).unwrap();
            w.write_file(&path, "local again".into(), false, FrontendId::next()).unwrap();
            fs::write(&path, "external").unwrap();
            w.reload_changed_docs(false, &HashSet::from([path.clone()]));
            assert_eq!(w.file_text(&path).unwrap(), ("local again".to_string(), true));
            assert_eq!(w.save_document(id, false), Err(SaveError::ChangedOnDisk));
            assert_eq!(fs::read_to_string(&path).unwrap(), "external");
            w.save_document(id, true).unwrap();
            assert_eq!(fs::read_to_string(&path).unwrap(), "local again");
        });
    }

    #[test]
    fn reloading_takes_the_disk_s_text_and_drops_the_unsaved_changes() {
        let dir = scratch_dir("reload");
        let path = dir.join("a.txt");
        fs::write(&path, "original\n").unwrap();
        workspace().update(|w| {
            w.write_file(&path, "local".into(), false, FrontendId::next()).unwrap();
            fs::write(&path, "external\n").unwrap();
            let id = w.docs()[0].id();
            w.reload_document(id).unwrap();
            assert_eq!(w.file_text(&path).unwrap(), ("external\n".to_string(), false));
            w.write_file(&path, "mine\n".into(), true, FrontendId::next()).unwrap();
            assert_eq!(fs::read_to_string(&path).unwrap(), "mine\n");
        });
    }

    #[test]
    fn a_change_of_the_file_s_format_alone_is_kept() {
        let dir = scratch_dir("format-only");
        let path = dir.join("a.txt");
        fs::write(&path, "original\n").unwrap();
        workspace().update(|w| {
            w.open_file(&path, false);
            fs::write(&path, "\u{FEFF}original\r\n").unwrap();
            w.reload_changed_docs(false, &HashSet::from([path.clone()]));
            w.write_file(&path, "modified\n".into(), true, FrontendId::next()).unwrap();
            assert_eq!(fs::read_to_string(&path).unwrap(), "\u{FEFF}modified\r\n");
        });
    }

    #[test]
    fn an_image_opens_as_a_picture_whose_bytes_are_read_again_when_it_changes() {
        let dir = scratch_dir("image");
        let path = dir.join("dusk.png");
        fs::write(&path, b"\x89PNG\r\n\x1a\n\0\0").unwrap();
        workspace().update(|w| {
            w.open_file(&path, false);
            let doc = &w.docs()[0];
            assert_eq!(doc.content(), &Content::Image);
            assert!(doc.is_file(&path));
            let (id, version) = (doc.id(), doc.changes().version());
            assert_eq!(smol::block_on(w.image_bytes(id)).unwrap(), b"\x89PNG\r\n\x1a\n\0\0");
            w.reload_changed_docs(false, &HashSet::from([path.clone()]));
            assert!(w.docs()[0].changes().version() > version);
        });
    }

    #[test]
    fn save_all_says_which_files_it_did_not_save() {
        let dir = scratch_dir("save-all");
        let (kept, gone) = (dir.join("kept.txt"), dir.join("folder").join("gone.txt"));
        fs::create_dir_all(gone.parent().unwrap()).unwrap();
        fs::write(&kept, "original\n").unwrap();
        fs::write(&gone, "original\n").unwrap();
        workspace().update(|w| {
            w.write_file(&kept, "kept".into(), false, FrontendId::next()).unwrap();
            w.write_file(&gone, "gone".into(), false, FrontendId::next()).unwrap();
            fs::rename(gone.parent().unwrap(), dir.join("renamed")).unwrap();
            let failures = w.save_all().unwrap_err();
            assert_eq!(failures.len(), 1);
            assert_eq!(failures[0].path, gone);
            assert_eq!(fs::read_to_string(&kept).unwrap(), "kept");
            assert_eq!(w.dirty_count(), 1);
        });
    }
}
