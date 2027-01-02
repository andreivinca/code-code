//! An open document: its text, its caret and how its tab shows it.

use std::path::{Path, PathBuf};

use lsp_types::{Position, Range};
use serde::{Deserialize, Serialize};

use crate::document::{self, DiskVersion, TextFormat};
use crate::events::{DocumentId, FrontendId};
use crate::git::Change;
use crate::paths::{self, same_path};
use crate::plugin::view::View;
use crate::workspace::{TestOutput, TestReport};
use crate::workspace::tab_list::TabList;

/// What the tab with the output of the tests is called.
const TEST_OUTPUT_TITLE: &str = "Test Output";

/// An open document. Frontends of another process get it without the text of a
/// file document, which travels on its own as the changes made to it.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Document {
    pub(super) id: DocumentId,
    pub path: PathBuf,
    pub title: String,
    pub(super) content: Content,
    pub(super) dirty: bool,
    /// Where the caret is: zero-based line and character column.
    pub(super) cursor: Position,
    /// The text selected in a window's editor, in lines and character columns; `None` when none is.
    pub(super) selection: Option<Range>,
    /// Who changed the text, and how many times.
    pub(super) changes: TextChanges,
    /// Grows when the engine moves the caret.
    pub(super) cursor_revision: u64,
    /// A text that is never saved (a query); it has no file and never has unsaved changes.
    #[serde(default)]
    pub(super) scratch: bool,
    /// Where its text runs, for a project whose plugin runs text (the database of a query).
    #[serde(default)]
    pub(super) context: Option<String>,
    /// What the plugin's actions that open a scratch text know it by (the first rows of a
    /// table); `None` for others.
    #[serde(default)]
    pub(super) scratch_key: Option<String>,
    /// How the tab shows a file that can be shown rendered (Markdown, SVG); `None` for
    /// other files and for diffs.
    pub(super) file_view: Option<FileView>,
    /// The results of its last run (a query's), shown under its text: a view per result
    /// and its messages; empty before it runs.
    #[serde(default)]
    pub(super) results: TabList<ResultView>,
    /// The file as the text was last read from or written to it, so that saving does
    /// not replace what something else wrote meanwhile; `None` for a diff, and in a
    /// copy of a workspace.
    #[serde(skip)]
    pub(super) disk: Option<DiskVersion>,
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
    /// An image file, shown as a picture; frontends read its bytes ([`Workspace::image_bytes`](crate::workspace::Workspace::image_bytes)).
    Image,
    /// A test, with how it ended last and what it printed.
    Test(TestReport),
    /// What the command of a test run or of a search for the tests printed; frontends read its
    /// text in parts ([`Workspace::test_output_part`](crate::workspace::Workspace::test_output_part)).
    TestOutput(TestOutput),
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

    pub(super) fn record(&mut self, source: TextSource) {
        if source != self.last.1 {
            self.previous_other = Some(self.last);
        }
        self.last = (self.last.0 + 1, source);
    }
}

#[derive(Clone, Copy)]
pub(in crate::workspace) struct Presentation {
    pub id: DocumentId,
    pub(in crate::workspace) cursor: Position,
    pub(in crate::workspace) selection: Option<Range>,
    revision: u64,
    view: Option<FileView>,
}

impl Document {
    pub(in crate::workspace) fn presentation(&self) -> Presentation {
        Presentation { id: self.id, cursor: self.cursor, selection: self.selection, revision: self.cursor_revision, view: self.file_view }
    }

    pub(in crate::workspace) fn present(&mut self, state: &Presentation) {
        self.cursor = state.cursor;
        self.selection = state.selection;
        self.cursor_revision = state.revision;
        self.file_view = file_view_for(&self.path, &self.content, state.view);
    }

    pub(in crate::workspace) fn reset_presentation(&mut self) {
        self.present(&Presentation { id: self.id, cursor: Position::default(), selection: None, revision: 0, view: None });
    }

    pub(super) fn new(path: PathBuf, content: Content) -> Self {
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
    pub(in crate::workspace) fn scratch(path: PathBuf, title: String, key: Option<String>, text: String, context: Option<String>) -> Self {
        let mut doc = Self::new(path, Content::Text { text, format: TextFormat::default() });
        doc.title = title;
        doc.scratch = true;
        doc.scratch_key = key;
        doc.context = context;
        doc
    }

    /// A tab showing the plugin's `view`.
    pub(in crate::workspace) fn of_view(path: PathBuf, view: View) -> Self {
        let mut doc = Self::new(path, Content::View(view));
        if let Content::View(view) = &doc.content {
            doc.title = view.title.clone();
        }
        doc
    }

    /// A tab showing the details of a test of the checkout in `dir`.
    pub(in crate::workspace) fn of_test(dir: PathBuf, report: TestReport) -> Self {
        let title = report.test.name.clone();
        let mut doc = Self::new(dir.join(&title), Content::Test(report));
        doc.title = title;
        doc
    }

    /// The test the tab shows the details of, when it shows one.
    pub fn test(&self) -> Option<&TestReport> {
        match &self.content {
            Content::Test(report) => Some(report),
            Content::Text { .. } | Content::Diff { .. } | Content::View(_) | Content::Image | Content::TestOutput(_) => None,
        }
    }

    /// The tab showing `output`, of the checkout in `dir`.
    pub(in crate::workspace) fn of_test_output(dir: PathBuf, output: TestOutput) -> Self {
        Self::new(dir.join(TEST_OUTPUT_TITLE), Content::TestOutput(output))
    }

    /// The output of tests the tab shows, when it shows one.
    pub fn test_output(&self) -> Option<&TestOutput> {
        match &self.content {
            Content::TestOutput(output) => Some(output),
            Content::Text { .. } | Content::Diff { .. } | Content::View(_) | Content::Image | Content::Test(_) => None,
        }
    }

    pub(in crate::workspace) fn content_mut(&mut self) -> &mut Content {
        &mut self.content
    }

    pub(in crate::workspace) fn set_context(&mut self, context: Option<String>) {
        self.context = context;
    }

    /// The document now shows the file at `path`, which it moved or was renamed to.
    pub(in crate::workspace) fn move_to(&mut self, path: PathBuf) {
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
            Content::Diff { .. } | Content::View(_) | Content::Image | Content::Test(_) | Content::TestOutput(_) => None,
        }
    }

    /// The text of a text document, to change it in a copy of a workspace.
    pub fn text_mut(&mut self) -> Option<&mut String> {
        match &mut self.content {
            Content::Text { text, .. } => Some(text),
            Content::Diff { .. } | Content::View(_) | Content::Image | Content::Test(_) | Content::TestOutput(_) => None,
        }
    }

    pub fn is_diff(&self) -> bool {
        matches!(self.content, Content::Diff { .. })
    }

    /// The plugin's view the tab shows, when it shows one.
    pub fn view(&self) -> Option<&View> {
        match &self.content {
            Content::View(view) => Some(view),
            Content::Text { .. } | Content::Diff { .. } | Content::Image | Content::Test(_) | Content::TestOutput(_) => None,
        }
    }

    pub(in crate::workspace) fn view_mut(&mut self) -> Option<&mut View> {
        match &mut self.content {
            Content::View(view) => Some(view),
            Content::Text { .. } | Content::Diff { .. } | Content::Image | Content::Test(_) | Content::TestOutput(_) => None,
        }
    }

    /// The results of its last run, shown under its text.
    pub fn results(&self) -> &TabList<ResultView> {
        &self.results
    }

    pub(in crate::workspace) fn results_mut(&mut self) -> &mut TabList<ResultView> {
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
            Content::Diff { .. } | Content::View(_) | Content::Test(_) | Content::TestOutput(_) => false,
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
    pub(super) fn move_cursor(&mut self, position: Position) {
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

    pub(in crate::workspace) fn position_of(&self, id: DocumentId) -> Option<usize> {
        self.position(|doc| doc.id() == id)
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
pub(super) fn clamp(text: &str, position: Position) -> Position {
    let lines: Vec<&str> = text.split('\n').collect();
    let line = (position.line as usize).min(lines.len().saturating_sub(1));
    let characters = lines.get(line).map_or(0, |l| l.trim_end_matches('\r').chars().count());
    Position::new(line as u32, position.character.min(characters as u32))
}
