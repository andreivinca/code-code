//! Breakpoints and the line where the debugger stopped: toggling them, and keeping
//! them on their lines while the text above changes. Frontends draw them.

use std::path::{Path, PathBuf};

use crate::debugger::{Breakpoints, LineEdit};
use crate::events::DocumentId;
use crate::workspace::{Workspace, WorkspaceState as _};

/// What the editors draw for debugging.
#[derive(Default)]
pub(in crate::workspace) struct DebugMarks {
    pub(in crate::workspace) breakpoints: Breakpoints,
    /// The file and zero-based row of the statement the debugger stopped at.
    pub(in crate::workspace) current: Option<(PathBuf, usize)>,
    /// Grows whenever the marks change, so editors draw them again.
    pub(in crate::workspace) revision: u64,
}

impl Workspace {
    /// F9: toggle the breakpoint on the caret's line.
    pub fn toggle_breakpoint_at_caret(&mut self) {
        let Some(doc) = self.docs.tabs.active().filter(|doc| !doc.is_diff()) else {
            return;
        };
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
        let Some(path) = self.document(id).map(|doc| doc.path.clone()) else {
            return;
        };
        let mut moved = false;
        for edit in edits {
            moved |= self.marks.breakpoints.apply_edit(&path, *edit);
        }
        if moved {
            self.persist();
        }
    }

    /// Make the editors draw the marks again after they changed.
    pub(in crate::workspace) fn refresh_debug_marks(&mut self) {
        self.marks.revision += 1;
        self.changed();
    }
}
