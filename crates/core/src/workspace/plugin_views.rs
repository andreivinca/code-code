//! What a plugin shows besides files ([`crate::plugin::view`]), as the workspace keeps it:
//! the tree in place of the explorer, its items' actions, the views of the editor's tabs
//! and of the bottom panel, scratch texts that run in a context (queries in a database),
//! editing a grid's rows and applying them. The plugin answers with [`Effect`]s; this
//! applies them, so that every frontend reads the same state.

use serde::{Deserialize, Serialize};

use super::documents::Document;
use super::{Content, Focus, Workspace, WorkspaceState as _};
use crate::events::DocumentId;
use crate::plugin::view::{Completion, Effect, Grid, PluginTree, TreeItem, TreeNode, View};
use crate::runtime;

/// A view of the bottom panel (a query's results), and the document whose run made it.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct PanelView {
    /// Identifies the tab while it is open.
    pub id: u64,
    pub source: Option<DocumentId>,
    pub view: View,
}

/// The grid a command acts on: a view of the editor's tabs, or of the bottom panel.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum ViewTarget {
    Document(DocumentId),
    Panel(u64),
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
}

/// How a change of an edited grid is asked for.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub enum GridEdit {
    /// Set a cell; `None` is no value.
    SetCell { row: usize, column: usize, value: Option<String> },
    AddRow,
    DeleteRows { rows: Vec<usize> },
    Revert,
}

impl Workspace {
    /// Start the plugin's tree, for a project whose plugin shows one.
    pub(super) fn start_plugin_tree(&mut self) {
        let Some(title) = self.project.as_ref().and_then(|project| project.model().tree_title()) else {
            return;
        };
        self.plugin_tree = Some(PluginTree { title: title.to_string(), ..PluginTree::default() });
        self.refresh_tree_item(None);
    }

    /// Read the children of `item` again (the top items for `None`), expanding it.
    pub fn refresh_tree_item(&mut self, item: Option<&str>) {
        let Some(project) = &self.project else {
            return;
        };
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
        let children = project.model().tree_children(item);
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
        let Some(project) = &self.project else {
            return;
        };
        let (children, error) = match result {
            Ok(items) => {
                let node = |item: TreeItem| {
                    let actions = project.model().item_actions(&item);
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
        let project = self.project.as_ref().ok_or_else(|| anyhow::anyhow!("No project is open"))?;
        let entry = actions.iter().find(|entry| entry.id == action || entry.label.eq_ignore_ascii_case(action));
        let entry = entry.ok_or_else(|| anyhow::anyhow!("{} has no action {action}; it has: {}", tree_item.label, labels(&actions)))?;
        let work = project.model().run_item_action(&tree_item, &entry.id);
        self.set_status(format!("{}: {}...", entry.label, tree_item.label));
        self.spawn_effects(work, None);
        Ok(())
    }

    /// Open a new scratch text (a query) in `context`, or the project's default one,
    /// holding `text`; run it at once when `run` is set.
    pub fn new_text(&mut self, text: String, context: Option<String>, run: bool) -> anyhow::Result<DocumentId> {
        self.open_scratch(None, text, context, run)
    }

    /// Open a scratch text titled `title`, else numbered, as [`Self::new_text`] does.
    fn open_scratch(&mut self, title: Option<String>, text: String, context: Option<String>, run: bool) -> anyhow::Result<DocumentId> {
        let project = self.project.as_ref().ok_or_else(|| anyhow::anyhow!("No project is open"))?;
        let runner = project.model().text_runner().ok_or_else(|| anyhow::anyhow!("{} does not run text", project.name()))?;
        let context = context.or_else(|| project.model().default_context());
        let title = title.unwrap_or_else(|| self.next_scratch_title(&runner.extension));
        let path = project.dir().join(&title);
        let id = self.push_scratch(path, title, text, context);
        if run {
            self.run_document(id, None)?;
        }
        Ok(id)
    }

    fn next_scratch_title(&self, extension: &str) -> String {
        (1..).map(|number| format!("Query {number}.{extension}")).find(|title| !self.docs.iter().any(|doc| &doc.title == title)).expect("some number is free")
    }

    fn push_scratch(&mut self, path: std::path::PathBuf, title: String, text: String, context: Option<String>) -> DocumentId {
        let doc = Document::scratch(path, title, text, context);
        let id = doc.id();
        let ix = self.docs.push(doc);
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
        let (title, context) = (doc.title.clone(), doc.context().map(str::to_string));
        self.run_text(&text, context.as_deref(), &title, Some(id))
    }

    /// Run `text` in `context`; its results replace those of the same `source` document.
    pub fn run_text(&mut self, text: &str, context: Option<&str>, title: &str, source: Option<DocumentId>) -> anyhow::Result<()> {
        anyhow::ensure!(self.running.is_none(), "{} is still running; cancel it first", self.running.as_ref().map_or("A query", |running| running.what.as_str()));
        let project = self.project.as_ref().ok_or_else(|| anyhow::anyhow!("No project is open"))?;
        let work = project.model().run_text(text, context, title);
        self.running = Some(Running { source, what: title.to_string() });
        self.set_status(format!("Running {title}..."));
        self.spawn_effects(work, source);
        Ok(())
    }

    /// Stop the text that runs.
    pub fn cancel_run(&mut self) -> anyhow::Result<()> {
        anyhow::ensure!(self.running.is_some(), "Nothing is running");
        let project = self.project.as_ref().ok_or_else(|| anyhow::anyhow!("No project is open"))?;
        let cancel = project.model().cancel_run();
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
    pub fn contexts(&self) -> crate::plugin::view::PluginFuture<Vec<String>> {
        match &self.project {
            Some(project) => project.model().contexts(),
            None => Box::pin(async { Ok(Vec::new()) }),
        }
    }

    /// What may be typed at byte `offset` of document `id`.
    pub fn completions(&self, id: DocumentId, offset: usize) -> crate::plugin::view::PluginFuture<Vec<Completion>> {
        let (Some(project), Some(doc)) = (&self.project, self.docs.iter().find(|doc| doc.id() == id)) else {
            return Box::pin(async { Ok(Vec::new()) });
        };
        let text = doc.text().unwrap_or_default();
        project.model().completions(text, offset.min(text.len()), doc.context())
    }

    /// The view `target` names.
    pub fn view(&self, target: ViewTarget) -> anyhow::Result<&View> {
        self.view_at(target).ok_or_else(|| anyhow::anyhow!("No such view; it was closed"))
    }

    fn view_mut(&mut self, target: ViewTarget) -> anyhow::Result<&mut View> {
        match target {
            ViewTarget::Document(id) => self.docs.iter_mut().find(|doc| doc.id() == id).and_then(Document::view_mut),
            ViewTarget::Panel(id) => self.panel_views.iter_mut().find(|panel| panel.id == id).map(|panel| &mut panel.view),
        }
        .ok_or_else(|| anyhow::anyhow!("No such view; it was closed"))
    }

    fn grid_mut(&mut self, target: ViewTarget) -> anyhow::Result<&mut Grid> {
        self.view_mut(target)?.grid_mut().ok_or_else(|| anyhow::anyhow!("The view holds no rows"))
    }

    /// Change the rows of an edited grid; nothing reaches the plugin until applied.
    pub fn edit_grid(&mut self, target: ViewTarget, edit: GridEdit) -> anyhow::Result<()> {
        let grid = self.grid_mut(target)?;
        match edit {
            GridEdit::SetCell { row, column, value } => grid.set_cell(row, column, value)?,
            GridEdit::AddRow => {
                grid.add_row()?;
            }
            GridEdit::DeleteRows { rows } => grid.delete_rows(&rows)?,
            GridEdit::Revert => grid.revert(),
        }
        self.changed();
        Ok(())
    }

    /// What applying the changes of a grid would do, as the plugin says it.
    pub fn describe_changes(&self, target: ViewTarget) -> anyhow::Result<String> {
        let view = self.view(target)?;
        let grid = view.grid().ok_or_else(|| anyhow::anyhow!("The view holds no rows"))?;
        anyhow::ensure!(grid.has_changes(), "Nothing was changed");
        let project = self.project.as_ref().ok_or_else(|| anyhow::anyhow!("No project is open"))?;
        project.model().describe_changes(&view.key, grid)
    }

    /// Apply the changes of a grid through the plugin, which shows it again once done.
    pub fn apply_changes(&mut self, target: ViewTarget) -> anyhow::Result<()> {
        let view = self.view(target)?;
        let grid = view.grid().ok_or_else(|| anyhow::anyhow!("The view holds no rows"))?;
        anyhow::ensure!(grid.has_changes(), "Nothing was changed");
        let project = self.project.as_ref().ok_or_else(|| anyhow::anyhow!("No project is open"))?;
        let work = project.model().apply_changes(&view.key, grid);
        self.set_status(format!("Applying the changes of {}...", view.title));
        self.spawn_effects(work, None);
        Ok(())
    }

    /// Read a view again, dropping changes not applied.
    pub fn refresh_view(&mut self, target: ViewTarget) -> anyhow::Result<()> {
        let view = self.view(target)?;
        let project = self.project.as_ref().ok_or_else(|| anyhow::anyhow!("No project is open"))?;
        let work = project.model().refresh_view(&view.key);
        self.spawn_effects(work, None);
        Ok(())
    }

    /// Show the view tab at `ix` of the bottom panel.
    pub fn select_panel_view(&mut self, ix: usize) {
        self.panel_views.activate(ix);
        self.view_tab_active = true;
        self.debug_tab_active = false;
        self.bottom_panel_visible = true;
        self.request_focus(Focus::Workspace);
        self.changed();
    }

    pub fn close_panel_view(&mut self, ix: usize) {
        self.panel_views.remove(ix);
        if self.panel_views.is_empty() {
            self.view_tab_active = false;
        }
        self.changed();
    }

    /// Wait for the plugin's `work`, then apply its effects; `source` is the document a run
    /// came from, whose earlier results its new ones replace.
    fn spawn_effects(&mut self, work: crate::plugin::view::PluginFuture<Vec<Effect>>, source: Option<DocumentId>) {
        let this = self.this.clone();
        self.plugin_work.pending += 1;
        self.plugin_work.error = None;
        runtime::spawn(async move {
            let result = work.await;
            let _ = this.update(|this| {
                if this.running.as_ref().is_some_and(|running| running.source == source) {
                    this.running = None;
                }
                this.plugin_work.pending -= 1;
                match result {
                    Ok(effects) => this.apply_effects(effects, source),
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
        let mut status = None;
        for effect in effects {
            match effect {
                Effect::OpenView(view) => self.open_view(view),
                Effect::OpenText { title, text, context, run } => {
                    if let Err(error) = self.open_scratch(title, text, context, run) {
                        self.report_error(format!("{error:#}"));
                    }
                }
                Effect::Results(views) => self.show_results(views, source),
                Effect::RefreshItem(item) => self.refresh_tree_item(item.as_deref()),
                Effect::Status(text) => status = Some(text),
            }
        }
        self.set_status(status.unwrap_or_default());
    }

    /// Show `view` in an editor tab: the open one with its key, else a new one.
    fn open_view(&mut self, view: View) {
        if let Some(ix) = self.docs.position(|doc| doc.view().is_some_and(|open| open.key == view.key)) {
            if let Content::View(open) = self.docs[ix].content_mut() {
                *open = view;
            }
            self.activate_document(ix, true);
            return;
        }
        let path = self.project.as_ref().map(|project| project.dir().join(&view.key)).unwrap_or_default();
        let ix = self.docs.push(Document::of_view(path, view));
        self.activate_document(ix, true);
    }

    /// Show the results of a run in the bottom panel, in place of the earlier results of
    /// the same document, the first of them shown.
    fn show_results(&mut self, views: Vec<View>, source: Option<DocumentId>) {
        let mut ix = 0;
        while ix < self.panel_views.len() {
            if self.panel_views[ix].source == source {
                self.panel_views.remove(ix);
            } else {
                ix += 1;
            }
        }
        let mut first = None;
        for view in views {
            self.next_panel_view += 1;
            let index = self.panel_views.push(PanelView { id: self.next_panel_view, source, view });
            first.get_or_insert(index);
        }
        if let Some(first) = first {
            self.panel_views.activate(first);
            self.view_tab_active = true;
            self.debug_tab_active = false;
            self.bottom_panel_visible = true;
        }
    }
}

fn labels(actions: &[crate::plugin::view::ItemAction]) -> String {
    actions.iter().map(|action| action.label.as_str()).collect::<Vec<_>>().join(", ")
}
