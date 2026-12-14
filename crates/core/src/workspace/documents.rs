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
use crate::document::{self, TextFormat};
use crate::events::{DocumentId, FrontendId};
use crate::git::Change;
use crate::paths::{self, same_path};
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
    /// How the tab shows a Markdown file; `None` for other files and for diffs.
    markdown_view: Option<MarkdownView>,
}

/// How the tab of a Markdown file shows it: its source in the editor, or rendered.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum MarkdownView {
    Source,
    Preview,
}

/// What a document tab shows: a file to edit, or a file's git changes (read-only).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum Content {
    Text {
        #[serde(skip)]
        text: String,
        format: TextFormat,
    },
    /// The change, the repository it is in, and its patch once `git diff` has answered.
    Diff { change: Change, root: PathBuf, patch: Option<String> },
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

impl Document {
    fn new(path: PathBuf, content: Content) -> Self {
        let title = paths::file_name(&path);
        let markdown_view = markdown_view_for(&path, &content, None);
        Self { id: DocumentId::next(), path, title, content, dirty: false, cursor: Position::default(), selection: None, changes: TextChanges::default(), cursor_revision: 0, markdown_view }
    }

    /// The document now shows the file at `path`, which it moved or was renamed to.
    pub(super) fn move_to(&mut self, path: PathBuf) {
        self.title = paths::file_name(&path);
        self.markdown_view = markdown_view_for(&path, &self.content, self.markdown_view);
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

    /// The text of a file document; `None` for a diff.
    pub fn text(&self) -> Option<&str> {
        match &self.content {
            Content::Text { text, .. } => Some(text),
            Content::Diff { .. } => None,
        }
    }

    /// The text of a file document, to change it in a copy of a workspace.
    pub fn text_mut(&mut self) -> Option<&mut String> {
        match &mut self.content {
            Content::Text { text, .. } => Some(text),
            Content::Diff { .. } => None,
        }
    }

    pub fn is_diff(&self) -> bool {
        matches!(self.content, Content::Diff { .. })
    }

    /// Whether this is the tab of the file `path`; a diff tab of that file is not.
    pub fn is_file(&self, path: &Path) -> bool {
        !self.is_diff() && same_path(&self.path, path)
    }

    /// Whether it has changes not saved yet.
    pub fn is_dirty(&self) -> bool {
        self.dirty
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

    /// How the tab shows the file, when it is a Markdown file.
    pub fn markdown_view(&self) -> Option<MarkdownView> {
        self.markdown_view
    }

    /// Put the caret at `position`, as the engine moving it.
    fn move_cursor(&mut self, position: Position) {
        self.cursor = position;
        self.cursor_revision += 1;
    }
}

/// How a document of `content` showing the file `path` shows it: as it did
/// (`current`) or rendered while it is a Markdown file, and `None` otherwise.
fn markdown_view_for(path: &Path, content: &Content, current: Option<MarkdownView>) -> Option<MarkdownView> {
    let markdown = matches!(content, Content::Text { .. }) && document::is_markdown(path);
    markdown.then(|| current.unwrap_or(MarkdownView::Preview))
}

impl TabList<Document> {
    pub(super) fn position_of(&self, id: DocumentId) -> Option<usize> {
        self.position(|doc| doc.id() == id)
    }
}

impl Workspace {
    /// The tab of the file `path`, when it is open (diff tabs aside).
    pub fn file_document(&self, path: &Path) -> Option<usize> {
        self.docs.position(|d| d.is_file(path))
    }

    fn document_mut(&mut self, id: DocumentId) -> Option<&mut Document> {
        self.docs.iter_mut().find(|d| d.id == id)
    }

    /// Open `path` in a tab, or show its tab when it is open already.
    pub fn open_file(&mut self, path: &Path, focus: bool) {
        if let Some(ix) = self.file_document(path) {
            self.activate_document(ix, focus);
            return;
        }
        let (text, format) = match document::load(path) {
            Ok(r) => r,
            Err(e) => {
                self.report_error(format!("Cannot open {}: {e}", path.display()));
                return;
            }
        };
        let ix = self.docs.push(Document::new(path.to_path_buf(), Content::Text { text, format }));
        self.server_doc_opened(path);
        self.activate_document(ix, focus);
        self.persist();
    }

    /// Open `path` with the caret on one-based `line` and `column` (in characters).
    pub fn open_at(&mut self, path: &Path, line: usize, column: usize) {
        let position = Position::new(line.saturating_sub(1) as u32, column.saturating_sub(1) as u32);
        self.open_position(path, position, false);
    }

    /// Show the tab at `ix`, giving it the keyboard when `focus` is set.
    pub fn activate_document(&mut self, ix: usize, focus: bool) {
        if self.docs.active_index() != Some(ix) {
            self.remember_location();
        }
        self.docs.activate(ix);
        if focus && let Some(doc) = self.docs.get(ix) {
            self.request_focus(Focus::Document(doc.id));
        }
        self.changed();
    }

    /// Save the document at `ix`; the error says why it was not saved, as the user is told.
    pub fn save_document(&mut self, ix: usize) -> Result<(), String> {
        let Some(doc) = self.docs.get_mut(ix) else {
            return Err(format!("No document tab {ix}"));
        };
        let Content::Text { text, format } = &doc.content else {
            return Err(format!("{} is a diff, which is not saved", doc.title));
        };
        match document::save(&doc.path, text, *format) {
            Ok(()) => {
                doc.dirty = false;
                let path = doc.path.clone();
                self.server_doc_saved(&path);
                self.changed();
                Ok(())
            }
            Err(e) => {
                let message = format!("Save failed: {e}");
                self.report_error(message.clone());
                Err(message)
            }
        }
    }

    pub fn save_all(&mut self) {
        for ix in 0..self.docs.len() {
            if self.docs[ix].dirty {
                let _ = self.save_document(ix);
            }
        }
    }

    /// Close the tab at `ix`, saved or not; frontends ask about unsaved changes first.
    pub fn close_document(&mut self, ix: usize) {
        self.remove_document(ix, true);
    }

    /// Close the tab at `ix`; the tab shown next takes the keyboard when `focus` says so.
    fn remove_document(&mut self, ix: usize, focus: bool) {
        if self.docs.active_index() == Some(ix) {
            self.remember_location();
        }
        let Some(doc) = self.docs.remove(ix) else {
            return;
        };
        self.server_doc_closed(&doc.path);
        if let Some(a) = self.docs.active_index() {
            self.activate_document(a, focus);
        }
        self.persist();
        self.changed();
    }

    /// Move the document tab at `from` to `to`; the open files are remembered in that order.
    pub fn move_document(&mut self, from: usize, to: usize) {
        self.docs.move_item(from, to);
        self.persist();
        self.changed();
    }

    /// Close every tab but the one at `keep`; tabs with unsaved changes stay too.
    pub fn close_others(&mut self, keep: usize) {
        let Some(keep) = self.docs.get(keep).map(Document::id) else {
            return;
        };
        let clean: Vec<usize> = (0..self.docs.len()).rev().filter(|&i| self.docs[i].id != keep && !self.docs[i].dirty).collect();
        for ix in clean {
            if let Some(doc) = self.docs.remove(ix) {
                self.server_doc_closed(&doc.path);
            }
        }
        if let Some(ix) = self.docs.position_of(keep) {
            self.activate_document(ix, true);
        }
        self.persist();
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
        doc.dirty = true;
        let path = doc.path.clone();
        self.server_text_changed(&path);
        self.changed();
    }

    /// Show the Markdown document `id` as its source or rendered.
    pub fn set_markdown_view(&mut self, id: DocumentId, view: MarkdownView) -> anyhow::Result<()> {
        let doc = self.document_mut(id).ok_or_else(|| anyhow::anyhow!("The document was closed"))?;
        anyhow::ensure!(doc.markdown_view.is_some(), "{} is not a Markdown file", doc.title);
        doc.markdown_view = Some(view);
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
        if let Some(doc) = self.file_document(path).map(|ix| &self.docs[ix]) {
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
        let ix = match self.file_document(path) {
            Some(ix) => ix,
            None if save => {
                let (_, format) = document::load(path).map_err(|e| anyhow::anyhow!("Cannot read {}: {e}", path.display()))?;
                document::save(path, &text, format).map_err(|e| anyhow::anyhow!("Cannot write {}: {e}", path.display()))?;
                self.server_file_written(path, &text);
                return Ok(created);
            }
            None => {
                self.open_file(path, false);
                self.file_document(path).ok_or_else(|| anyhow::anyhow!("Cannot open {}", path.display()))?
            }
        };
        let id = self.docs[ix].id;
        self.set_document_text(id, text, editor);
        anyhow::ensure!(!save || self.save_document(ix).is_ok(), "Could not save {}", path.display());
        Ok(created)
    }

    /// Show `change`'s diff in a read-only tab (reusing that file's diff tab if open).
    pub fn open_diff(&mut self, change: Change, root: PathBuf) {
        let existing = self.docs.position(|d| d.is_diff() && d.path == change.path);
        let ix = match existing {
            Some(ix) => {
                if let Content::Diff { change: c, root: r, .. } = &mut self.docs[ix].content {
                    *c = change;
                    *r = root;
                }
                ix
            }
            None => self.docs.push(Document::new(change.path.clone(), Content::Diff { change, root, patch: None })),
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
        let Some(doc) = self.docs.get(ix) else {
            return;
        };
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
    /// files were created, removed or renamed, which can concern any document.
    pub(super) fn reload_changed_docs(&mut self, structure: bool, modified: &HashSet<PathBuf>) {
        let concerns = |doc: &Document| structure || modified.iter().any(|p| same_path(p, &doc.path));
        for ix in 0..self.docs.len() {
            let doc = &self.docs[ix];
            if doc.is_diff() && concerns(doc) {
                self.reload_diff(ix);
            }
        }
        for ix in 0..self.docs.len() {
            let doc = &self.docs[ix];
            if doc.dirty || doc.is_diff() || !concerns(doc) {
                continue;
            }
            let Ok((loaded, loaded_format)) = document::load(&doc.path) else {
                continue;
            };
            let doc = &mut self.docs[ix];
            let Content::Text { text, format } = &mut doc.content else {
                continue;
            };
            if *text == loaded {
                continue;
            }
            *text = loaded;
            *format = loaded_format;
            doc.changes.record(TextSource::Engine);
            // Keep the caret where it was, clamped to the new text.
            doc.cursor = clamp(text, doc.cursor);
            let path = doc.path.clone();
            self.server_text_changed(&path);
            self.server_doc_saved(&path);
            self.changed();
        }
    }

    /// Put the caret of the document at `ix` on `position` (characters, or UTF-16
    /// code units when `utf16` is set, as language servers count).
    pub(super) fn move_cursor(&mut self, ix: usize, position: Position, utf16: bool) {
        let Some(doc) = self.docs.get_mut(ix) else {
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

    use super::{Content, Document, MarkdownView, clamp};
    use crate::document::TextFormat;
    use crate::git::{Change, ChangeKind};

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
        assert_eq!(Document::new("notes.txt".into(), text()).markdown_view(), None);
        let mut doc = Document::new("README.md".into(), text());
        assert_eq!(doc.markdown_view(), Some(MarkdownView::Preview));
        doc.markdown_view = Some(MarkdownView::Source);
        doc.move_to("docs/README.markdown".into());
        assert_eq!(doc.markdown_view(), Some(MarkdownView::Source));
        doc.move_to("docs/README.txt".into());
        assert_eq!(doc.markdown_view(), None);
        doc.move_to("docs/README.md".into());
        assert_eq!(doc.markdown_view(), Some(MarkdownView::Preview));
    }

    #[test]
    fn a_markdown_file_s_changes_are_not_rendered() {
        let change = Change { path: "README.md".into(), rel: "README.md".into(), kind: ChangeKind::Modified };
        let doc = Document::new("README.md".into(), Content::Diff { change, root: ".".into(), patch: None });
        assert_eq!(doc.markdown_view(), None);
    }
}
