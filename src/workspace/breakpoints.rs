//! Breakpoints in the editors: the dots in the gutter and the band on the line
//! where the debugger stopped, toggling them with a click or F9, and keeping
//! them on their lines while the text above changes.

use std::cell::RefCell;
use std::ops::Range;
use std::path::{Path, PathBuf};
use std::rc::Rc;

use gpui_kit::component::input::{
    EditorState, GutterColumn, InputEditsEvent, InputHit, InputHitArea, LineDecoration, LineDecorationCollection, LineDecorationProvider,
};
use gpui_kit::*;

use super::Workspace;
use crate::debugger::{Breakpoints, LineEdit};
use crate::paths::same_path;
use crate::theme;
use crate::ui::icons;

/// What the editors draw for debugging. Every editor of a workspace reads the same one.
#[derive(Default)]
pub(super) struct DebugMarks {
    pub(super) breakpoints: Breakpoints,
    /// The file and zero-based row of the statement the debugger stopped at.
    pub(super) current: Option<(PathBuf, usize)>,
}

pub(super) type SharedMarks = Rc<RefCell<DebugMarks>>;

/// One editor's share of the marks.
struct EditorMarks {
    path: PathBuf,
    marks: SharedMarks,
}

impl LineDecorationProvider for EditorMarks {
    fn line_decorations(&self, rows: Range<usize>, _: &App) -> Vec<LineDecoration> {
        let marks = self.marks.borrow();
        let breakpoint: Hsla = rgb(theme::BREAKPOINT).into();
        let mut decorations: Vec<LineDecoration> = marks
            .breakpoints
            .rows(&self.path)
            .into_iter()
            .flat_map(|set| set.range(rows.clone()))
            .map(|&row| LineDecoration::new(row).with_gutter_icon(icons::BREAKPOINT, breakpoint))
            .collect();
        if let Some((path, row)) = &marks.current {
            if same_path(path, &self.path) && rows.contains(row) {
                let color: Hsla = rgb(theme::CURRENT_STATEMENT).into();
                decorations.push(LineDecoration::new(*row).with_background(color.opacity(0.18)).with_gutter_icon(icons::CURRENT_STATEMENT, color));
            }
        }
        decorations
    }

    /// The column is always there, as in Visual Studio, so there is room to click.
    fn has_gutter_icons(&self) -> bool {
        true
    }
}

impl Workspace {
    /// Let `editor`, showing `path`, draw the breakpoints and the current statement.
    pub(super) fn show_debug_marks(&self, editor: &Entity<EditorState>, path: &Path, cx: &mut Context<Self>) -> LineDecorationCollection {
        let provider = self.editor_marks(path);
        editor.update(cx, |state, cx| state.create_line_decorations_collection(provider, cx))
    }

    /// Draw the marks of `path` in an editor whose file moved there.
    pub(super) fn move_debug_marks(&self, collection: &LineDecorationCollection, path: &Path, cx: &mut Context<Self>) {
        collection.set_provider(self.editor_marks(path), cx);
    }

    fn editor_marks(&self, path: &Path) -> Rc<EditorMarks> {
        Rc::new(EditorMarks { path: path.to_path_buf(), marks: self.marks.clone() })
    }

    /// A press in an editor's breakpoint column toggles the breakpoint of its row.
    /// Returns whether it did, so the press does not also move the caret.
    pub(super) fn click_gutter(&mut self, editor: &Entity<EditorState>, position: Point<Pixels>, cx: &mut Context<Self>) -> bool {
        let Some(InputHit { area: InputHitArea::Gutter { column: Some(GutterColumn::Icons), .. }, row: Some(row), .. }) = editor.read(cx).hit_test(position) else {
            return false;
        };
        let Some(path) = self.docs.iter().find(|d| d.editor() == Some(editor)).map(|d| d.path.clone()) else { return false };
        self.toggle_breakpoint(&path, row, cx);
        true
    }

    /// F9: toggle the breakpoint on the caret's line.
    pub(super) fn toggle_breakpoint_at_caret(&mut self, cx: &mut Context<Self>) {
        let Some(doc) = self.docs.active() else { return };
        let Some(editor) = doc.editor() else { return };
        let row = editor.read(cx).cursor_position().line as usize;
        let path = doc.path.clone();
        self.toggle_breakpoint(&path, row, cx);
    }

    fn toggle_breakpoint(&mut self, path: &Path, row: usize, cx: &mut Context<Self>) {
        self.marks.borrow_mut().breakpoints.toggle(path, row);
        self.breakpoints_changed(path, cx);
    }

    /// Replace `path`'s breakpoints with ones on `lines` (one-based), for agents.
    pub fn set_breakpoints(&mut self, path: &Path, lines: &[usize], cx: &mut Context<Self>) -> anyhow::Result<()> {
        anyhow::ensure!(path.is_file(), "No such file: {}", path.display());
        anyhow::ensure!(lines.iter().all(|&line| line > 0), "Lines start at 1");
        self.marks.borrow_mut().breakpoints.set(path, lines.iter().map(|line| line - 1).collect());
        self.breakpoints_changed(path, cx);
        Ok(())
    }

    /// Save `path`'s breakpoints, and show them to the debugger and the editors.
    fn breakpoints_changed(&mut self, path: &Path, cx: &mut Context<Self>) {
        self.persist();
        self.send_breakpoints(path, cx);
        self.refresh_debug_marks(cx);
    }

    /// Move `path`'s breakpoints along with the text an edit moved. The debugger keeps
    /// the old lines: they match the program it runs, which was built before the edit.
    pub(super) fn follow_edits(&mut self, path: &Path, event: &InputEditsEvent) {
        let mut moved = false;
        {
            let mut marks = self.marks.borrow_mut();
            for (edit, _) in event.edits() {
                let edit = LineEdit {
                    start_row: edit.start_position.row,
                    start_column: edit.start_position.column,
                    old_end_row: edit.old_end_position.row,
                    old_end_column: edit.old_end_position.column,
                    new_end_row: edit.new_end_position.row,
                };
                moved |= marks.breakpoints.apply_edit(path, edit);
            }
        }
        if moved {
            self.persist();
        }
    }

    /// Make the editors draw the marks again after they changed.
    pub(super) fn refresh_debug_marks(&self, cx: &mut Context<Self>) {
        for editor in self.docs.iter().filter_map(|d| d.editor()) {
            editor.update(cx, |_, cx| cx.notify());
        }
    }
}
