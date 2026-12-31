//! What a plugin shows besides files ([`crate::plugin::view`]), as the workspace keeps it:
//! the tree in place of the explorer, its items' actions, the views of the editor's tabs
//! and the results shown under a document that ran, scratch texts that run in a context
//! (queries in a database), editing a grid's rows and applying them. The plugin answers with [`Effect`]s; this
//! applies them, so that every frontend reads the same state.

use serde::{Deserialize, Serialize};

use super::documents::{Document, ResultView};
use super::{Content, Workspace, WorkspaceState as _};
use crate::events::DocumentId;
use crate::plugin::DataModel;
use crate::plugin::view::{Completion, Effect, Grid, PluginFuture, PluginTree, TreeItem, TreeNode, View};
use crate::runtime;

/// The grid a command acts on: a view of the editor's tabs, or a result of a document's
/// run, by its [`ResultView::id`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum ViewTarget {
    Document(DocumentId),
    Result(u64),
}

/// The stable name callers use for the document `id`: two documents may have one title (a
/// table's rows in two databases).
pub fn document_name(id: DocumentId) -> String {
    format!("doc:{}", id.as_u64())
}

/// The stable name callers use for the result `id` of a document's run.
pub fn result_view_id(id: u64) -> String {
    format!("view:{id}")
}

/// A text that runs now, and the document it came from.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Running {
    pub source: Option<DocumentId>,
    /// What runs, as the status bar says it.
    pub what: String,
}

/// The plugin's work the workspace waits for (reading a tree item, running an action,
/// applying a grid's changes), so agents can wait for it and hear how it ended.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct PluginWork {
    /// How many of its tasks still run.
    pub pending: usize,
    /// Why the last task that ended failed; cleared when the next one starts.
    pub error: Option<String>,
    /// The document the last item's action opened, or showed again; a task started since,
    /// other than the run of the text it opened, clears it. An older code-code does not say it.
    #[serde(default)]
    pub shown: Option<DocumentId>,
}

/// How a change of an edited grid is asked for.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum GridEdit {
    /// Set a cell; `None` is no value.
    SetCell { row: usize, column: usize, value: Option<String> },
    AddRow,
    DeleteRows { rows: Vec<usize> },
    Revert,
}

impl GridEdit {
    /// Change the rows of `grid` so.
    pub fn apply(self, grid: &mut Grid) -> anyhow::Result<()> {
        match self {
            GridEdit::SetCell { row, column, value } => grid.set_cell(row, column, value)?,
            GridEdit::AddRow => {
                grid.add_row()?;
            }
            GridEdit::DeleteRows { rows } => grid.delete_rows(&rows)?,
            GridEdit::Revert => grid.revert(),
        }
        Ok(())
    }

    /// Change the rows of `grid` as `edits` say, one after the other; a failure leaves them
    /// as they were.
    pub fn apply_all(edits: Vec<GridEdit>, grid: &mut Grid) -> anyhow::Result<()> {
        let mut edited = grid.clone();
        for edit in edits {
            edit.apply(&mut edited)?;
        }
        *grid = edited;
        Ok(())
    }
}

impl Workspace {
    /// The data of the project, for one that is a server.
    fn data(&self) -> anyhow::Result<&dyn DataModel> {
        let project = self.project.as_ref().ok_or_else(|| anyhow::anyhow!("No project is open"))?;
        project.model().data().ok_or_else(|| anyhow::anyhow!("{} shows no tree and does not run text", project.name()))
    }

    /// Start the plugin's tree, for a project whose plugin shows one.
    pub(super) fn start_plugin_tree(&mut self) {
        let Ok(data) = self.data() else {
            return;
        };
        self.plugin_tree = Some(PluginTree { title: data.tree_title().to_string(), ..PluginTree::default() });
        self.refresh_tree_item(None);
    }

    /// Read the children of `item` again (the top items for `None`), expanding it.
    pub fn refresh_tree_item(&mut self, item: Option<&str>) {
        let Ok(data) = self.data() else {
            return;
        };
        let children = data.tree_children(item);
        let Some(tree) = &mut self.plugin_tree else {
            return;
        };
        match item {
            None => {
                tree.loading = true;
                tree.error = None;
            }
            Some(id) => {
                let Some(node) = tree.roots.as_deref_mut().and_then(|roots| TreeNode::find_mut(roots, id)) else {
                    return;
                };
                node.loading = true;
                node.error = None;
            }
        }
        let item = item.map(str::to_string);
        let this = self.this.clone();
        runtime::spawn(async move {
            let result = children.await;
            let _ = this.update(|this| this.tree_children_read(item.as_deref(), result));
        })
        .detach();
        self.changed();
    }

    /// Expand `item`: read its children unless they have been.
    pub fn expand_tree_item(&mut self, item: &str) -> anyhow::Result<()> {
        let node = self.tree_node(item)?;
        if node.children.is_none() && !node.loading && node.item.expandable {
            self.refresh_tree_item(Some(item));
        }
        Ok(())
    }

    fn tree_node(&self, item: &str) -> anyhow::Result<&TreeNode> {
        let roots = self.plugin_tree.as_ref().and_then(|tree| tree.roots.as_deref()).ok_or_else(|| anyhow::anyhow!("This project shows no tree"))?;
        TreeNode::find(roots, item).ok_or_else(|| anyhow::anyhow!("No item {item} in the tree; expand its parent first"))
    }

    fn tree_children_read(&mut self, item: Option<&str>, result: anyhow::Result<Vec<TreeItem>>) {
        let Ok(data) = self.data() else {
            return;
        };
        let (children, error) = match result {
            Ok(items) => {
                let node = |item: TreeItem| {
                    let actions = data.item_actions(&item);
                    TreeNode::new(item, actions)
                };
                (Some(items.into_iter().map(node).collect()), None)
            }
            Err(error) => (None, Some(format!("{error:#}"))),
        };
        let Some(tree) = &mut self.plugin_tree else {
            return;
        };
        match item {
            None => {
                tree.loading = false;
                tree.error = error;
                if children.is_some() {
                    tree.roots = children;
                }
            }
            Some(id) => {
                let Some(node) = tree.roots.as_deref_mut().and_then(|roots| TreeNode::find_mut(roots, id)) else {
                    return;
                };
                node.loading = false;
                node.error = error;
                node.children = children.or(Some(Vec::new()));
            }
        }
        self.changed();
    }

    /// Do action `action` of tree item `item`.
    pub fn run_item_action(&mut self, item: &str, action: &str) -> anyhow::Result<()> {
        let node = self.tree_node(item)?;
        let (tree_item, actions) = (node.item.clone(), node.actions.clone());
        let entry = actions.iter().find(|entry| entry.id == action || entry.label.eq_ignore_ascii_case(action));
        let entry = entry.ok_or_else(|| anyhow::anyhow!("{} has no action {action}; it has: {}", tree_item.label, labels(&actions)))?;
        if let Some(ix) = entry.opens.as_deref().and_then(|key| self.docs.tabs.position(|doc| doc.plugin_key() == Some(key))) {
            self.activate_document(ix, true);
            self.plugin_work.error = None;
            self.plugin_work.shown = Some(self.docs[ix].id());
            self.changed();
            return Ok(());
        }
        let work = self.data()?.run_item_action(&tree_item, &entry.id);
        self.set_status(format!("{}: {}...", entry.label, tree_item.label));
        self.spawn_effects(work, None);
        Ok(())
    }

    /// Open a new scratch text (a query) in `context`, or the project's default one,
    /// holding `text`; run it at once when `run` is set.
    pub fn new_text(&mut self, text: String, context: Option<String>, run: bool) -> anyhow::Result<DocumentId> {
        self.open_scratch(None, None, text, context, run)
    }

    /// Open a scratch text titled `title`, else numbered, and known by `key`, as
    /// [`Self::new_text`] does.
    pub fn open_scratch(&mut self, title: Option<String>, key: Option<String>, text: String, context: Option<String>, run: bool) -> anyhow::Result<DocumentId> {
        let data = self.data()?;
        let context = context.or_else(|| data.default_context());
        let title = title.unwrap_or_else(|| self.next_scratch_title(&data.text_runner().extension));
        let path = self.base_dir().join(&title);
        let id = self.push_scratch(path, title, key, text, context);
        if run {
            self.run_document(id, None)?;
        }
        Ok(id)
    }

    fn next_scratch_title(&self, extension: &str) -> String {
        (1..).map(|number| format!("Query {number}.{extension}")).find(|title| !self.docs.iter().any(|doc| &doc.title == title)).expect("some number is free")
    }

    fn push_scratch(&mut self, path: std::path::PathBuf, title: String, key: Option<String>, text: String, context: Option<String>) -> DocumentId {
        let doc = Document::scratch(path, title, key, text, context);
        let id = doc.id();
        let ix = self.docs.tabs.push(doc);
        self.activate_document(ix, true);
        id
    }

    /// Run where document `id`'s text runs in, from now on.
    pub fn set_document_context(&mut self, id: DocumentId, context: Option<String>) -> anyhow::Result<()> {
        let doc = self.docs.iter_mut().find(|doc| doc.id() == id).ok_or_else(|| anyhow::anyhow!("No document {id:?}"))?;
        doc.set_context(context);
        self.changed();
        Ok(())
    }

    /// Run document `id`'s text, or `only` (a selection of it) when given, in its context.
    pub fn run_document(&mut self, id: DocumentId, only: Option<String>) -> anyhow::Result<()> {
        let doc = self.docs.iter().find(|doc| doc.id() == id).ok_or_else(|| anyhow::anyhow!("No document {id:?}"))?;
        let text = match only {
            Some(text) => text,
            None => doc.text().ok_or_else(|| anyhow::anyhow!("{} has no text to run", doc.title))?.to_string(),
        };
        anyhow::ensure!(!text.trim().is_empty(), "There is nothing to run");
        anyhow::ensure!(self.running.is_none(), "{} is still running; cancel it first", self.running.as_ref().map_or("A query", |running| running.what.as_str()));
        let work = self.data()?.run_text(&text, doc.context(), &doc.title);
        let title = doc.title.clone();
        self.running = Some(Running { source: Some(id), what: title.clone() });
        self.set_status(format!("Running {title}..."));
        self.spawn_effects(work, Some(id));
        Ok(())
    }

    /// Stop the text that runs.
    pub fn cancel_run(&mut self) -> anyhow::Result<()> {
        anyhow::ensure!(self.running.is_some(), "Nothing is running");
        let cancel = self.data()?.cancel_run();
        let this = self.this.clone();
        runtime::spawn(async move {
            if let Err(error) = cancel.await {
                let _ = this.update(|this| this.report_error(format!("Could not cancel: {error:#}")));
            }
        })
        .detach();
        Ok(())
    }

    /// The contexts a document's text can run in (the server's databases).
    pub fn contexts(&self) -> PluginFuture<Vec<String>> {
        match self.data() {
            Ok(data) => data.contexts(),
            Err(_) => Box::pin(async { Ok(Vec::new()) }),
        }
    }

    /// What may be typed at byte `offset` of document `id`.
    pub fn completions(&self, id: DocumentId, offset: usize) -> PluginFuture<Vec<Completion>> {
        let (Ok(data), Some(doc)) = (self.data(), self.docs.iter().find(|doc| doc.id() == id)) else {
            return Box::pin(async { Ok(Vec::new()) });
        };
        let text = doc.text().unwrap_or_default();
        data.completions(text, offset.min(text.len()), doc.context())
    }

    /// The view `target` names.
    pub fn view(&self, target: ViewTarget) -> anyhow::Result<&View> {
        self.view_at(target).ok_or_else(|| anyhow::anyhow!("No such view; it was closed"))
    }

    fn view_mut(&mut self, target: ViewTarget) -> anyhow::Result<&mut View> {
        match target {
            ViewTarget::Document(id) => self.docs.iter_mut().find(|doc| doc.id() == id).and_then(Document::view_mut),
            ViewTarget::Result(id) => self.docs.iter_mut().flat_map(|doc| doc.results_mut().iter_mut()).find(|result| result.id == id).map(|result| &mut result.view),
        }
        .ok_or_else(|| anyhow::anyhow!("No such view; it was closed"))
    }

    fn grid_mut(&mut self, target: ViewTarget) -> anyhow::Result<&mut Grid> {
        self.view_mut(target)?.grid_mut().ok_or_else(|| anyhow::anyhow!("The view holds no rows"))
    }

    /// Change the rows of an edited grid as `edits` say, one after the other: all or none.
    /// Nothing reaches the plugin until applied.
    pub fn edit_grid(&mut self, target: ViewTarget, edits: Vec<GridEdit>) -> anyhow::Result<()> {
        GridEdit::apply_all(edits, self.grid_mut(target)?)?;
        self.changed();
        Ok(())
    }

    /// What applying the changes of a grid would do, as the plugin says it.
    pub fn describe_changes(&self, target: ViewTarget) -> anyhow::Result<String> {
        let view = self.view(target)?;
        let grid = view.grid().ok_or_else(|| anyhow::anyhow!("The view holds no rows"))?;
        anyhow::ensure!(grid.has_changes(), "Nothing was changed");
        self.data()?.describe_changes(&view.key, grid)
    }

    /// Apply the changes of a grid through the plugin, which shows it again once done.
    pub fn apply_changes(&mut self, target: ViewTarget) -> anyhow::Result<()> {
        let view = self.view(target)?;
        let grid = view.grid().ok_or_else(|| anyhow::anyhow!("The view holds no rows"))?;
        anyhow::ensure!(grid.has_changes(), "Nothing was changed");
        let work = self.data()?.apply_changes(&view.key, grid);
        self.set_status(format!("Applying the changes of {}...", view.title));
        self.spawn_effects(work, None);
        Ok(())
    }

    /// Read a view again, dropping changes not applied.
    pub fn refresh_view(&mut self, target: ViewTarget) -> anyhow::Result<()> {
        let view = self.view(target)?;
        let work = self.data()?.refresh_view(&view.key);
        self.spawn_effects(work, None);
        Ok(())
    }

    /// Show the result at `ix` of document `id`'s run.
    pub fn select_result(&mut self, id: DocumentId, ix: usize) -> anyhow::Result<()> {
        let results = self.results_of(id)?;
        anyhow::ensure!(ix < results.len(), "The run has no result {ix}");
        results.activate(ix);
        self.changed();
        Ok(())
    }

    /// Close the results of document `id`'s run, and the half of its tab they took.
    pub fn close_results(&mut self, id: DocumentId) -> anyhow::Result<()> {
        *self.results_of(id)? = Default::default();
        self.changed();
        Ok(())
    }

    fn results_of(&mut self, id: DocumentId) -> anyhow::Result<&mut super::TabList<ResultView>> {
        let doc = self.docs.iter_mut().find(|doc| doc.id() == id).ok_or_else(|| anyhow::anyhow!("The document was closed"))?;
        Ok(doc.results_mut())
    }

    /// Wait for the plugin's `work`, then apply its effects; `source` is the document a run
    /// came from, whose earlier results its new ones replace.
    fn spawn_effects(&mut self, work: PluginFuture<Vec<Effect>>, source: Option<DocumentId>) {
        let this = self.this.clone();
        let client = self.frontends.serving();
        self.plugin_work.pending += 1;
        self.plugin_work.error = None;
        self.plugin_work.shown = None;
        runtime::spawn(async move {
            let result = work.await;
            let _ = this.update(|this| {
                if this.running.as_ref().is_some_and(|running| running.source == source) {
                    this.running = None;
                }
                this.plugin_work.pending -= 1;
                match result {
                    Ok(effects) if client.is_none_or(|id| this.frontends.client(id).is_some()) => {
                        this.with_editors(client, |w| w.apply_effects(effects, source));
                    }
                    Ok(_) => {} // The requesting editor disconnected.
                    Err(error) => {
                        this.plugin_work.error = Some(format!("{error:#}"));
                        this.report_error(format!("{error:#}"));
                    }
                }
                this.changed();
            });
        })
        .detach();
        self.changed();
    }

    fn apply_effects(&mut self, effects: Vec<Effect>, source: Option<DocumentId>) {
        let (mut status, mut shown) = (None, None);
        for effect in effects {
            match effect {
                Effect::OpenView(view) => shown = Some(self.open_view(view)),
                Effect::OpenText { title, key, text, context, run } => match self.open_scratch(title, key, text, context, run) {
                    Ok(id) => shown = Some(id),
                    Err(error) => self.report_error(format!("{error:#}")),
                },
                Effect::Results(views) => self.show_results(views, source),
                Effect::RefreshItem(item) => self.refresh_tree_item(item.as_deref()),
                Effect::Status(text) => status = Some(text),
            }
        }
        if shown.is_some() {
            self.plugin_work.shown = shown;
        }
        self.set_status(status.unwrap_or_default());
    }

    /// Show `view` in an editor tab: the open one with its key, else a new one. Its document.
    fn open_view(&mut self, view: View) -> DocumentId {
        if let Some(ix) = self.docs.tabs.position(|doc| doc.view().is_some_and(|open| open.key == view.key)) {
            if let Content::View(open) = self.docs[ix].content_mut() {
                *open = view;
            }
            self.activate_document(ix, true);
            return self.docs[ix].id();
        }
        let path = self.project.as_ref().map(|project| project.dir().join(&view.key)).unwrap_or_default();
        let doc = Document::of_view(path, view);
        let id = doc.id();
        let ix = self.docs.tabs.push(doc);
        self.activate_document(ix, true);
        id
    }

    /// Show the results of a run under the document `source` it ran, in place of its
    /// earlier ones, the first of them shown. A run of no document, or of one closed
    /// meanwhile, has nowhere to show them.
    fn show_results(&mut self, views: Vec<View>, source: Option<DocumentId>) {
        let Some(doc) = source.and_then(|id| self.docs.iter_mut().find(|doc| doc.id() == id)) else {
            return;
        };
        let results = doc.results_mut();
        *results = Default::default();
        for view in views {
            self.next_result_view += 1;
            results.push(ResultView { id: self.next_result_view, view });
        }
        if !results.is_empty() {
            results.activate(0);
        }
    }
}

fn labels(actions: &[crate::plugin::view::ItemAction]) -> String {
    actions.iter().map(|action| action.label.as_str()).collect::<Vec<_>>().join(", ")
}

#[cfg(test)]
mod tests {
    use super::{GridEdit, ViewTarget};
    use crate::plugin::view::{Cell, Effect, Grid, GridColumn, GridRow, View, ViewBody};
    use crate::workspace::WorkspaceState as _;
    use crate::workspace::test_support::workspace;

    fn messages(text: &str) -> View {
        View { key: "messages".into(), title: "Messages".into(), body: ViewBody::Text(text.into()), status: String::new(), error: None }
    }

    #[test]
    fn edits_that_fail_part_way_change_nothing() {
        let name = GridColumn { editable: true, ..GridColumn::new("Name", "text") };
        let mut grid = Grid { columns: vec![name], rows: vec![GridRow::new(vec![Cell::text("Ada")])], truncated: false, editable: true };
        let set = |row: usize| GridEdit::SetCell { row, column: 0, value: Some("Grace".into()) };
        assert!(GridEdit::apply_all(vec![set(0), set(1)], &mut grid).is_err());
        assert!(!grid.has_changes());
        GridEdit::apply_all(vec![set(0), GridEdit::AddRow, set(1)], &mut grid).unwrap();
        assert_eq!(grid.change_count(), 2);
    }

    #[test]
    fn a_run_shows_its_results_under_its_document_in_place_of_the_earlier_ones() {
        let workspace = workspace();
        let (query, other) = workspace.update(|w| {
            let query = w.push_scratch("Query 1.sql".into(), "Query 1.sql".into(), None, "select 1".into(), None);
            let other = w.push_scratch("Query 2.sql".into(), "Query 2.sql".into(), None, "select 2".into(), None);
            w.apply_effects(vec![Effect::Results(vec![messages("first"), messages("second")])], Some(query));
            w.apply_effects(vec![Effect::Results(vec![messages("third")])], Some(query));
            (query, other)
        });
        let w = workspace.read();
        let results = w.document(query).unwrap().results();
        assert_eq!(results.len(), 1);
        assert_eq!(results.active().map(|result| &result.view.body), Some(&ViewBody::Text("third".into())));
        assert!(w.view_at(ViewTarget::Result(results[0].id)).is_some());
        assert!(w.document(other).unwrap().results().is_empty());
    }

    #[test]
    fn closing_the_results_leaves_the_document_open_and_a_run_of_no_document_shows_none() {
        let workspace = workspace();
        let query = workspace.update(|w| {
            let query = w.push_scratch("Query 1.sql".into(), "Query 1.sql".into(), None, "select 1".into(), None);
            w.apply_effects(vec![Effect::Results(vec![messages("done")])], Some(query));
            w.close_results(query).unwrap();
            w.apply_effects(vec![Effect::Results(vec![messages("lost")])], None);
            query
        });
        let w = workspace.read();
        assert!(w.document(query).unwrap().results().is_empty());
        assert!(w.has_terminals());
    }
}
