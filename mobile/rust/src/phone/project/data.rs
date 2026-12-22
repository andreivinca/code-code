//! The pages of a project that is a server of data (a SQL server), in place of those of a
//! project of files: its tree, its queries and what they returned. They act on the tabs
//! of the workspace shown, so what an agent of the thread opened or ran shows too.

mod grid;
mod query;
mod results;
mod tree;

use gpui_kit::{AppContext as _, Context, Entity, EventEmitter, Window};

use self::query::QueryView;
use self::results::ResultsView;
use self::tree::TreeView;
use super::{Page, ProjectScreen, made};
use crate::phone::Ask;
use crate::tools::Target;
use crate::tools::data::{Shown, ShownKind};

/// What one of the data pages asks another to show.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum DataAsk {
    /// The text of the query of this title.
    Query(String),
    /// What the document of this title shows: a query's results, or its own rows.
    Results(String),
}

impl DataAsk {
    /// Where to look at `shown`: a query that left no results is there to be written.
    fn of(shown: Shown) -> Self {
        match shown.kind {
            ShownKind::Query if shown.results == 0 => DataAsk::Query(shown.document),
            ShownKind::Query | ShownKind::View => DataAsk::Results(shown.document),
        }
    }
}

/// The data pages, each once it showed.
#[derive(Default)]
pub(super) struct DataPages {
    pub(super) tree: Option<Entity<TreeView>>,
    pub(super) query: Option<Entity<QueryView>>,
    pub(super) results: Option<Entity<ResultsView>>,
}

impl ProjectScreen {
    pub(super) fn tree_page(&mut self, target: Target, window: &mut Window, cx: &mut Context<Self>) -> Entity<TreeView> {
        let machine = self.machine.clone();
        made_data(&mut self.tools.data.tree, |window, cx| cx.new(|cx| TreeView::new(machine, target, window, cx)), window, cx)
    }

    pub(super) fn query_page(&mut self, target: Target, window: &mut Window, cx: &mut Context<Self>) -> Entity<QueryView> {
        let machine = self.machine.clone();
        made_data(&mut self.tools.data.query, |_, cx| cx.new(|_| QueryView::new(machine, target)), window, cx)
    }

    pub(super) fn results_page(&mut self, target: Target, window: &mut Window, cx: &mut Context<Self>) -> Entity<ResultsView> {
        let machine = self.machine.clone();
        made_data(&mut self.tools.data.results, |_, cx| cx.new(|_| ResultsView::new(machine, target)), window, cx)
    }

    /// Show what a data page asks for on the page that has it.
    fn follow_data<V>(&mut self, _: &Entity<V>, ask: &DataAsk, window: &mut Window, cx: &mut Context<Self>) {
        let Some(target) = self.target() else {
            return;
        };
        let page = match ask {
            DataAsk::Query(document) => {
                self.query_page(target, window, cx).update(cx, |query, _| query.turn_to(document.clone()));
                Page::Query
            }
            DataAsk::Results(document) => {
                self.results_page(target, window, cx).update(cx, |results, _| results.turn_to(document.clone()));
                Page::Results
            }
        };
        self.show(page, window, cx);
    }
}

/// The data page in `slot`, made with `make` the first time, what it asks passed on to
/// the phone and to the other data pages.
fn made_data<V: EventEmitter<Ask> + EventEmitter<DataAsk>>(
    slot: &mut Option<Entity<V>>,
    make: impl FnOnce(&mut Window, &mut Context<ProjectScreen>) -> Entity<V>,
    window: &mut Window,
    cx: &mut Context<ProjectScreen>,
) -> Entity<V> {
    if let Some(view) = slot {
        return view.clone();
    }
    let view = made(slot, |cx| make(window, cx), cx);
    cx.subscribe_in(&view, window, ProjectScreen::follow_data).detach();
    view
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_action_leads_to_what_it_left_to_look_at() {
        let shown = |kind, results| Shown { document: "Orders".into(), kind, results };
        assert_eq!(DataAsk::of(shown(ShownKind::Query, 2)), DataAsk::Results("Orders".into()));
        assert_eq!(DataAsk::of(shown(ShownKind::Query, 0)), DataAsk::Query("Orders".into()));
        assert_eq!(DataAsk::of(shown(ShownKind::View, 0)), DataAsk::Results("Orders".into()));
    }
}
