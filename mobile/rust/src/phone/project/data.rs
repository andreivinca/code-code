//! The pages of a project that is a server of data (a SQL server), in place of those of a
//! project of files: its tree, and the queries and rows open there. They act on the tabs
//! of the workspace shown, so what an agent of the thread opened or ran shows too.

mod documents;
mod pane;
mod query;
mod tree;

use gpui_kit::{AppContext as _, Context, Entity, Window};

use self::documents::DocumentsView;
use self::tree::{ShowDocument, TreeView};
use super::{Page, ProjectScreen, made};
use crate::tools::Target;

/// The data pages, each once it showed.
#[derive(Default)]
pub(super) struct DataPages {
    pub(super) tree: Option<Entity<TreeView>>,
    pub(super) documents: Option<Entity<DocumentsView>>,
}

impl ProjectScreen {
    pub(super) fn tree_page(&mut self, target: Target, window: &mut Window, cx: &mut Context<Self>) -> Entity<TreeView> {
        if let Some(tree) = &self.tools.data.tree {
            return tree.clone();
        }
        let machine = self.machine.clone();
        let tree = made(&mut self.tools.data.tree, |cx| cx.new(|cx| TreeView::new(machine, target, window, cx)), cx);
        cx.subscribe_in(&tree, window, |screen, _, ShowDocument(id), window, cx| screen.show_document(id.clone(), window, cx)).detach();
        tree
    }

    pub(super) fn documents_page(&mut self, target: Target, cx: &mut Context<Self>) -> Entity<DocumentsView> {
        let machine = self.machine.clone();
        made(&mut self.tools.data.documents, |cx| cx.new(|cx| DocumentsView::new(machine, target, cx)), cx)
    }

    /// Show the document `id` on the page of the documents.
    fn show_document(&mut self, id: String, window: &mut Window, cx: &mut Context<Self>) {
        let Some(target) = self.target() else {
            return;
        };
        self.documents_page(target, cx).update(cx, |documents, _| documents.turn_to(id));
        self.show(Page::Query, window, cx);
    }
}
