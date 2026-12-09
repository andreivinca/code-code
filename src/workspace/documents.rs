//! The documents of a workspace: files open in editors and read-only diff tabs.
//! Opening, saving, closing and reloading them; `editor_area` draws them.

use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::rc::Rc;

use gpui_kit::component::diff::{DiffFile, DiffState};
use gpui_kit::component::input::{EditorState, InputEditsEvent, InputEvent, LineDecorationCollection, TabSize};
use gpui_kit::*;

use super::Workspace;
use super::csharp::is_csharp;
use super::tab_list::TabList;
use crate::document::{self, TextFormat};
use crate::paths::{self, same_path};
use crate::ui::prompts::{self, SaveChoice};

pub(super) struct Doc {
    pub(super) path: PathBuf,
    pub(super) title: SharedString,
    pub(super) view: DocView,
    pub(super) format: TextFormat,
    pub(super) dirty: bool,
    /// The breakpoints and current statement its editor draws; none in a diff.
    pub(super) debug_marks: Option<LineDecorationCollection>,
    /// Set while we change the text programmatically (reload), so it does not count as an edit.
    loading: Rc<std::cell::Cell<bool>>,
    _subscriptions: Vec<Subscription>,
}

/// What a document tab shows: a file to edit, or a file's git changes (read-only).
pub(super) enum DocView {
    Editor(Entity<EditorState>),
    Diff { state: Entity<DiffState>, change: crate::git::Change, root: PathBuf },
}

impl Doc {
    /// Identifies the document for as long as it is open. Its tab may move and
    /// other tabs may close meanwhile; the id stays.
    pub(super) fn id(&self) -> EntityId {
        match &self.view {
            DocView::Editor(editor) => editor.entity_id(),
            DocView::Diff { state, .. } => state.entity_id(),
        }
    }

    pub(super) fn editor(&self) -> Option<&Entity<EditorState>> {
        match &self.view {
            DocView::Editor(editor) => Some(editor),
            DocView::Diff { .. } => None,
        }
    }

    pub(super) fn is_diff(&self) -> bool {
        matches!(self.view, DocView::Diff { .. })
    }
}

impl TabList<Doc> {
    /// The editor of the document shown, unless that is a diff.
    pub(super) fn active_editor(&self) -> Option<&Entity<EditorState>> {
        self.active().and_then(Doc::editor)
    }

    pub(super) fn position_of(&self, id: EntityId) -> Option<usize> {
        self.position(|doc| doc.id() == id)
    }
}

impl Workspace {
    pub fn dirty_count(&self) -> usize {
        self.docs.iter().filter(|d| d.dirty).count()
    }

    pub(super) fn open_file(&mut self, path: &Path, focus: bool, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(ix) = self.docs.position(|d| !d.is_diff() && same_path(&d.path, path)) {
            self.activate(ix, focus, window, cx);
            return;
        }
        let (text, format) = match document::load(path) {
            Ok(r) => r,
            Err(e) => {
                self.status = format!("Cannot open {}: {e}", path.display()).into();
                cx.notify();
                return;
            }
        };
        let language = document::language_for(path);
        let editor = cx.new(|cx| {
            EditorState::new(window, cx)
                .language(language)
                .line_number(true)
                .tab_size(TabSize { tab_size: 4, hard_tabs: false })
                // Ctrl+F: the editor's own find and replace panel.
                .searchable(true)
                .default_value(text)
        });
        let debug_marks = self.show_debug_marks(&editor, path, cx);
        let loading = Rc::new(std::cell::Cell::new(false));
        let changes = cx.subscribe(&editor, {
            let loading = loading.clone();
            move |this, editor, event: &InputEvent, cx| {
                if matches!(event, InputEvent::Change) {
                    this.csharp_text_changed(&editor, cx);
                }
                if matches!(event, InputEvent::Change) && !loading.get() {
                    if let Some(doc) = this.docs.iter_mut().find(|d| d.id() == editor.entity_id()) {
                        if !doc.dirty {
                            doc.dirty = true;
                            cx.notify();
                        }
                    }
                }
            }
        });
        // By the editor, not the path: the file may be renamed while it is open.
        let edits = cx.subscribe(&editor, |this, editor, event: &InputEditsEvent, _| {
            if let Some(path) = this.docs.iter().find(|d| d.id() == editor.entity_id()).map(|d| d.path.clone()) {
                this.follow_edits(&path, event);
            }
        });
        if is_csharp(path) {
            self.attach_csharp(&editor, path, cx);
        }
        let ix = self.docs.push(Doc {
            path: path.to_path_buf(),
            title: paths::file_name(path).into(),
            view: DocView::Editor(editor),
            format,
            dirty: false,
            debug_marks: Some(debug_marks),
            loading,
            _subscriptions: vec![changes, edits],
        });
        self.activate(ix, focus, window, cx);
        self.persist();
    }

    pub fn open_at(&mut self, path: &Path, line: usize, column: usize, window: &mut Window, cx: &mut Context<Self>) {
        let position = gpui_kit::component::input::Position::new(line.saturating_sub(1) as u32, column.saturating_sub(1) as u32);
        self.open_position(path, position, false, window, cx);
    }

    /// Select `len` bytes from the active editor's caret (a search match it was put on).
    pub(super) fn select_from_cursor(&mut self, len: usize, cx: &mut Context<Self>) {
        if let Some(editor) = self.docs.active_editor() {
            editor.update(cx, |state, cx| {
                let start = state.cursor();
                let end = (start + len).min(state.value().len());
                state.set_selected_range(start..end, cx);
            });
        }
    }

    pub(super) fn activate(&mut self, ix: usize, focus: bool, window: &mut Window, cx: &mut Context<Self>) {
        if self.docs.active_index() != Some(ix) {
            self.remember_location(cx);
        }
        self.docs.activate(ix);
        self.doc_tabs_scroll.scroll_to_item(ix);
        if focus {
            match &self.docs[ix].view {
                DocView::Editor(editor) => editor.clone().update(cx, |e, cx| e.focus(window, cx)),
                DocView::Diff { state, .. } => state.read(cx).focus_handle(cx).focus(window, cx),
            }
        }
        cx.notify();
    }

    pub(super) fn save_doc(&mut self, ix: usize, cx: &mut Context<Self>) -> bool {
        let Some(doc) = self.docs.get_mut(ix) else { return false };
        let Some(text) = doc.editor().map(|e| e.read(cx).value().to_string()) else { return false };
        match document::save(&doc.path, &text, doc.format) {
            Ok(()) => {
                doc.dirty = false;
                cx.notify();
                true
            }
            Err(e) => {
                self.status = format!("Save failed: {e}").into();
                cx.notify();
                false
            }
        }
    }

    pub fn save_all(&mut self, cx: &mut Context<Self>) {
        for ix in 0..self.docs.len() {
            if self.docs[ix].dirty {
                self.save_doc(ix, cx);
            }
        }
    }

    pub(super) fn close_doc(&mut self, ix: usize, window: &mut Window, cx: &mut Context<Self>) {
        let Some(doc) = self.docs.get(ix) else {
            return;
        };
        if !doc.dirty {
            self.remove_doc(ix, window, cx);
            return;
        }
        let id = doc.id();
        let answer = prompts::ask_to_save(&format!("Save changes to {}?", doc.title), "Save", window, cx);
        cx.spawn_in(window, async move |this, cx| {
            let choice = answer.await;
            let _ = this.update_in(cx, |this, window, cx| {
                // Tabs may have closed or moved while the question was open.
                let Some(ix) = this.docs.position_of(id) else {
                    return;
                };
                match choice {
                    SaveChoice::Save => {
                        if this.save_doc(ix, cx) {
                            this.remove_doc(ix, window, cx);
                        }
                    }
                    SaveChoice::Discard => this.remove_doc(ix, window, cx),
                    SaveChoice::Cancel => {}
                }
            });
        })
        .detach();
    }

    pub(super) fn remove_doc(&mut self, ix: usize, window: &mut Window, cx: &mut Context<Self>) {
        if self.docs.active_index() == Some(ix) {
            self.remember_location(cx);
        }
        let Some(doc) = self.docs.remove(ix) else {
            return;
        };
        self.csharp_doc_closed(&doc.path);
        if let Some(a) = self.docs.active_index() {
            self.activate(a, true, window, cx);
        }
        self.persist();
        cx.notify();
    }

    /// Close every tab but the one at `keep`; tabs with unsaved changes stay too.
    pub(super) fn close_others(&mut self, keep: usize, window: &mut Window, cx: &mut Context<Self>) {
        let Some(keep) = self.docs.get(keep).map(Doc::id) else {
            return;
        };
        let clean: Vec<usize> = (0..self.docs.len()).rev().filter(|&i| self.docs[i].id() != keep && !self.docs[i].dirty).collect();
        for ix in clean {
            if let Some(doc) = self.docs.remove(ix) {
                self.csharp_doc_closed(&doc.path);
            }
        }
        if let Some(ix) = self.docs.position_of(keep) {
            self.activate(ix, true, window, cx);
        }
        self.persist();
    }

    /// Show `change`'s diff in a read-only tab (reusing that file's diff tab if open).
    pub(super) fn open_diff(&mut self, change: crate::git::Change, root: PathBuf, window: &mut Window, cx: &mut Context<Self>) {
        let existing = self.docs.position(|d| d.is_diff() && d.path == change.path);
        let ix = match existing {
            Some(ix) => {
                if let DocView::Diff { change: c, root: r, .. } = &mut self.docs[ix].view {
                    *c = change;
                    *r = root;
                }
                ix
            }
            None => {
                let state = cx.new(|cx| DiffState::new(Vec::new(), cx));
                self.docs.push(Doc {
                    path: change.path.clone(),
                    title: paths::file_name(&change.path).into(),
                    view: DocView::Diff { state, change, root },
                    format: TextFormat::default(),
                    dirty: false,
                    debug_marks: None,
                    loading: Rc::new(std::cell::Cell::new(false)),
                    _subscriptions: Vec::new(),
                })
            }
        };
        self.reload_diff(ix, cx);
        self.activate(ix, true, window, cx);
    }

    /// Read the diff of a diff tab again, in the background.
    fn reload_diff(&mut self, ix: usize, cx: &mut Context<Self>) {
        let Some(DocView::Diff { state, change, root }) = self.docs.get(ix).map(|d| &d.view) else { return };
        let (state, change, root) = (state.clone(), change.clone(), root.clone());
        let task = cx.background_spawn(async move { crate::git::diff(&root, &change) });
        cx.spawn(async move |_, cx| {
            let patch = task.await;
            let files = DiffFile::parse(&patch).unwrap_or_default();
            let _ = state.update(cx, |state, cx| state.set_files(files, cx));
        })
        .detach();
    }

    /// Bring the tabs in line with the disk after other tools changed files: diffs are
    /// read again, and so are the editors without unsaved changes. `structure` says
    /// files were created, removed or renamed, which can concern any document.
    pub(super) fn reload_changed_docs(&mut self, structure: bool, modified: &HashSet<PathBuf>, window: &mut Window, cx: &mut Context<Self>) {
        for ix in 0..self.docs.len() {
            let doc = &self.docs[ix];
            if doc.is_diff() && (structure || modified.iter().any(|p| same_path(p, &doc.path))) {
                self.reload_diff(ix, cx);
            }
        }
        for ix in 0..self.docs.len() {
            let doc = &self.docs[ix];
            if doc.dirty || !(structure || modified.iter().any(|p| same_path(p, &doc.path))) {
                continue;
            }
            let Some(editor) = doc.editor().cloned() else { continue };
            let Ok((text, format)) = document::load(&doc.path) else { continue };
            if editor.read(cx).value().as_ref() == text {
                continue;
            }
            self.docs[ix].format = format;
            let loading = self.docs[ix].loading.clone();
            editor.update(cx, |state, cx| {
                // Keep the caret where it was, clamped to the new text.
                let cursor = state.cursor().min(text.len());
                loading.set(true);
                state.set_value(text.clone(), window, cx);
                loading.set(false);
                let cursor = (0..=cursor).rev().find(|c| text.is_char_boundary(*c)).unwrap_or(0);
                state.set_selected_range(cursor..cursor, cx);
            });
        }
    }
}
