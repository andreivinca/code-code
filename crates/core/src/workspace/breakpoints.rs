//! Breakpoints and the line where the debugger stopped: toggling them, and keeping
//! them on their lines while the text above changes. Frontends draw them.

use std::path::{Path, PathBuf};

use super::Workspace;
use crate::debugger::{Breakpoints, LineEdit};
use crate::events::DocumentId;

/// What the editors draw for debugging.
#[derive(Default)]
pub(super) struct DebugMarks {
    pub(super) breakpoints: Breakpoints,
    /// The file and zero-based row of the statement the debugger stopped at.
    pub(super) current: Option<(PathBuf, usize)>,
    /// Grows whenever the marks change, so editors draw them again.
    revision: u64,
}

impl Workspace {
    pub fn breakpoints(&self) -> &Breakpoints {
        &self.marks.breakpoints
    }

    /// The file and zero-based row of the statement the debugger stopped at.
    pub fn current_statement(&self) -> Option<(&Path, usize)> {
        self.marks.current.as_ref().map(|(path, row)| (path.as_path(), *row))
    }

    /// Grows whenever the breakpoints or the current statement change.
    pub fn marks_revision(&self) -> u64 {
        self.marks.revision
    }

    /// F9: toggle the breakpoint on the caret's line.
    pub fn toggle_breakpoint_at_caret(&mut self) {
        let Some(doc) = self.docs.active().filter(|doc| !doc.is_diff()) else { return };
        let (path, row) = (doc.path.clone(), doc.cursor().line as usize);
        self.toggle_breakpoint(&path, row);
    }

    /// Toggle the breakpoint on zero-based `row` of `path`.
    pub fn toggle_breakpoint(&mut self, path: &Path, row: usize) {
        self.marks.breakpoints.toggle(path, row);
        self.breakpoints_changed(path);
    }

    /// Replace `path`'s breakpoints with ones on `lines` (one-based), for agents.
    pub fn set_breakpoints(&mut self, path: &Path, lines: &[usize]) -> anyhow::Result<()> {
        anyhow::ensure!(path.is_file(), "No such file: {}", path.display());
        anyhow::ensure!(lines.iter().all(|&line| line > 0), "Lines start at 1");
        self.marks.breakpoints.set(path, lines.iter().map(|line| line - 1).collect());
        self.breakpoints_changed(path);
        Ok(())
    }

    /// Save `path`'s breakpoints, and show them to the debugger and the editors.
    fn breakpoints_changed(&mut self, path: &Path) {
        self.persist();
        self.send_breakpoints(path);
        self.refresh_debug_marks();
    }

    /// Move the breakpoints of document `id` along with the text its edits moved. The
    /// debugger keeps the old lines: they match the program it runs, which was built
    /// before the edit.
    pub fn follow_edits(&mut self, id: DocumentId, edits: &[LineEdit]) {
        let Some(path) = self.document(id).map(|doc| doc.path.clone()) else { return };
        let mut moved = false;
        for edit in edits {
            moved |= self.marks.breakpoints.apply_edit(&path, *edit);
        }
        if moved {
            self.persist();
        }
    }

    /// Make the editors draw the marks again after they changed.
    pub(super) fn refresh_debug_marks(&mut self) {
        self.marks.revision += 1;
        self.changed();
    }
}
