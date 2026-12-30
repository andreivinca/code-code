//! The tabs showing a file's git changes.

use std::path::{Path, PathBuf};

use super::{Content, Document, TextSource};
use crate::document;
use crate::git::{Change, ChangeKind};
use crate::paths::same_path;
use crate::runtime;
use crate::workspace::Workspace;

impl Workspace {
    /// Show `change`'s diff in a read-only tab (reusing that file's diff tab if open).
    /// An image's diff has no lines to show, so a changed image still on the disk
    /// opens as its picture instead.
    pub fn open_diff(&mut self, change: Change, root: PathBuf) {
        if change.range.is_none() && document::is_image(&change.path) && change.kind != ChangeKind::Deleted {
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
    pub(in crate::workspace) fn close_settled_diffs(&mut self, root: &Path, changes: &[Change]) {
        for ix in (0..self.docs.len()).rev() {
            let settled = match &self.docs[ix].content {
                Content::Diff { change, root: diff_root, .. } => change.range.is_none() && same_path(diff_root, root) && !changes.iter().any(|c| same_path(&c.path, &change.path)),
                _ => false,
            };
            if settled {
                self.remove_document(ix, false);
            }
        }
    }

    /// Read the diff of a diff tab again, in the background.
    pub(super) fn reload_diff(&mut self, ix: usize) {
        let doc = &self.docs[ix];
        let Content::Diff { change, root, .. } = &doc.content else {
            return;
        };
        let (id, change, root) = (doc.id, change.clone(), root.clone());
        let range = change.range.clone();
        let this = self.this.clone();
        runtime::spawn(async move {
            let patch = runtime::background(move || crate::git::diff(&root, &change)).await;
            let _ = this.update(|this| {
                let Some(doc) = this.document_mut(id) else {
                    return;
                };
                if let Content::Diff { patch: shown, change, .. } = &mut doc.content && change.range == range {
                    *shown = Some(patch);
                    doc.changes.record(TextSource::Engine);
                    this.changed();
                }
            });
        })
        .detach();
    }
}
